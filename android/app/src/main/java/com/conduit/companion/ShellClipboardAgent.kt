package com.conduit.companion

import android.annotation.SuppressLint
import android.app.Application
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.os.Build
import android.os.Looper
import java.io.FileDescriptor
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.MessageDigest

/*
 * Phone -> Mac clipboard watcher. The Mac starts it with
 *   adb exec-out env CLASSPATH=<base.apk> app_process /system/bin com.conduit.companion.ShellClipboardAgent
 * so it runs as the ADB shell user (UID 2000) inside this APK and needs neither the app in the
 * foreground, an IME, an AccessibilityService nor an overlay window.
 *
 * stdout is a binary frame stream and nothing else; stderr is merged into it by `adb exec-out`,
 * so this process never prints. Clipboard text and image bytes live only in memory.
 */

/** Little-endian `0x434C` frames: `magic u16 | kind u8 | len u32 | payload`. Pure JVM. */
object ShellClipFrames {
    const val MAGIC = 0x434C
    /** Empty liveness frame: lets the agent notice a dead pipe. Carries no content. */
    const val KIND_KEEPALIVE = 0
    const val KIND_TEXT = 1
    const val KIND_IMAGE = 2
    const val HEADER_LEN = 7
    const val MAX_MIME_LEN = 64

    /** `ClipDescription.EXTRA_IS_SENSITIVE` (API 33+); duplicated so JVM tests need no framework. */
    const val EXTRA_IS_SENSITIVE = "android.content.extra.IS_SENSITIVE"

    sealed class Frame {
        object Keepalive : Frame()

        class Text(val text: String) : Frame() {
            override fun toString() = "Text(len=${text.length})"
        }

        class Image(val mime: String, val bytes: ByteArray) : Frame() {
            override fun toString() = "Image(mime=$mime, len=${bytes.size})"
        }
    }

    private fun header(kind: Int, len: Int): ByteBuffer =
        ByteBuffer.allocate(HEADER_LEN + len).order(ByteOrder.LITTLE_ENDIAN)
            .putShort(MAGIC.toShort()).put(kind.toByte()).putInt(len)

    fun keepalive(): ByteArray = header(KIND_KEEPALIVE, 0).array()

    /** A text frame, or null for empty or over-256 KiB text. */
    fun encodeText(text: String): ByteArray? {
        val raw = text.toByteArray(Charsets.UTF_8)
        if (raw.isEmpty() || raw.size > DeviceCodec.MAX_CLIP_TEXT_BYTES) return null
        return header(KIND_TEXT, raw.size).put(raw).array()
    }

    /** An image frame, or null unless [bytes] is a PNG / JPEG / WebP of at most 8 MiB matching [mime]. */
    fun encodeImage(mime: String, bytes: ByteArray): ByteArray? {
        try {
            ClipboardValidation.validateImage(mime, bytes)
        } catch (_: DeviceException) {
            return null
        }
        val m = mime.toByteArray(Charsets.UTF_8)
        if (m.size > MAX_MIME_LEN) return null
        return header(KIND_IMAGE, 2 + m.size + bytes.size).putShort(m.size.toShort()).put(m).put(bytes).array()
    }

    /** Decodes one whole frame; throws [IllegalArgumentException] when malformed. Used by tests. */
    fun decode(frame: ByteArray): Frame {
        require(frame.size >= HEADER_LEN) { "truncated header" }
        val b = ByteBuffer.wrap(frame).order(ByteOrder.LITTLE_ENDIAN)
        require((b.short.toInt() and 0xFFFF) == MAGIC) { "bad magic" }
        val kind = b.get().toInt() and 0xFF
        val len = b.int
        require(len >= 0 && len == b.remaining()) { "length mismatch" }
        return when (kind) {
            KIND_TEXT -> {
                require(len in 1..DeviceCodec.MAX_CLIP_TEXT_BYTES) { "text size" }
                val raw = ByteArray(len).also { b.get(it) }
                Frame.Text(
                    try {
                        Charsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(raw)).toString()
                    } catch (_: java.nio.charset.CharacterCodingException) {
                        throw IllegalArgumentException("invalid utf-8")
                    },
                )
            }
            KIND_IMAGE -> {
                require(len >= 2) { "truncated image" }
                val mimeLen = b.short.toInt() and 0xFFFF
                require(mimeLen <= MAX_MIME_LEN && mimeLen <= b.remaining()) { "mime" }
                val mime = ByteArray(mimeLen).also { b.get(it) }.toString(Charsets.UTF_8)
                val bytes = ByteArray(b.remaining()).also { b.get(it) }
                try {
                    ClipboardValidation.validateImage(mime, bytes)
                } catch (e: DeviceException) {
                    throw IllegalArgumentException(e.message)
                }
                Frame.Image(mime, bytes)
            }
            KIND_KEEPALIVE -> {
                require(len == 0) { "keepalive payload" }
                Frame.Keepalive
            }
            else -> throw IllegalArgumentException("unknown kind")
        }
    }

    /**
     * The frame to emit for a clip, or null to stay silent. Sensitive clips are never sent. Text
     * wins over images; [readImage] returns the image bytes for [imageMime] and may throw
     * [SecurityException] (unreadable third-party `content://` URI) or [IOException].
     */
    fun frameFor(sensitive: Boolean, text: String?, imageMime: String?, readImage: () -> ByteArray?): ByteArray? {
        if (sensitive) return null
        if (!text.isNullOrEmpty()) return encodeText(text)
        if (imageMime == null) return null
        val bytes = try {
            readImage()
        } catch (_: SecurityException) {
            null
        } catch (_: IOException) {
            null
        } ?: return null
        return encodeImage(imageMime, bytes)
    }

    fun isSensitive(extraLookup: (String) -> Boolean): Boolean = extraLookup(EXTRA_IS_SENSITIVE)
}

/** Runs [onEnd] when [input] reaches EOF or fails; the only way this process learns the Mac left. */
internal fun startStdinWatchdog(input: InputStream, onEnd: () -> Unit): Thread =
    Thread({
        try {
            val buf = ByteArray(64)
            while (input.read(buf) >= 0) { /* discard */ }
        } catch (_: IOException) {
            // treated like EOF
        }
        onEnd()
    }, "conduit-stdin-watchdog").apply {
        isDaemon = true
        start()
    }

object ShellClipboardAgent {
    private const val EXIT_NO_CONTEXT = 2
    private const val EXIT_NO_CLIPBOARD = 3
    private const val DUPLICATE_WINDOW_MS = 300L
    private const val KEEPALIVE_MS = 1_000L
    private val IMAGE_MIMES = listOf(ClipboardValidation.MIME_PNG, ClipboardValidation.MIME_JPEG, ClipboardValidation.MIME_WEBP)

    private val out = FileOutputStream(FileDescriptor.out)
    private var lastDigest: ByteArray? = null
    private var lastAt = 0L

    @JvmStatic
    fun main(args: Array<String>) {
        // Disconnecting closes our stdin: never leave a zombie app_process behind.
        startStdinWatchdog(System.`in`) { System.exit(0) }

        // `adb exec-out` does not forward stdin EOF, so also probe stdout: a failed write means the
        // Mac side is gone. The keepalive is an empty kind-0 frame the Mac ignores.
        startKeepalive(out)

        val ctx = try {
            obtainShellContext()
        } catch (_: Throwable) {
            null
        } ?: System.exit(EXIT_NO_CONTEXT).let { return }
        val cm = ctx.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
            ?: System.exit(EXIT_NO_CLIPBOARD).let { return }

        try {
            cm.addPrimaryClipChangedListener { onClipChanged(cm, ctx, out) }
        } catch (_: Throwable) {
            System.exit(EXIT_NO_CLIPBOARD)
            return
        }
        Looper.loop()
    }

    private fun onClipChanged(cm: ClipboardManager, ctx: Context, sink: OutputStream) {
        val clip: ClipData = try {
            cm.primaryClip
        } catch (_: RuntimeException) {
            // SecurityException or a ROM-specific failure: skip this change, keep watching.
            null
        } ?: return
        if (clip.itemCount == 0) return
        val desc = clip.description
        val sensitive = Build.VERSION.SDK_INT >= 33 &&
            ShellClipFrames.isSensitive { key -> desc.extras?.getBoolean(key, false) == true }
        val item = clip.getItemAt(0)
        val text = if (desc.hasMimeType("text/*")) item.text?.toString() else null
        val imageMime = IMAGE_MIMES.firstOrNull { desc.hasMimeType(it) }
        val frame = ShellClipFrames.frameFor(sensitive, text, imageMime) {
            val uri = item.uri ?: return@frameFor null
            ctx.contentResolver.openInputStream(uri)?.use { readBounded(it, DeviceCodec.MAX_CLIP_IMAGE_BYTES) }
        } ?: return
        if (isDuplicate(frame)) return
        try {
            synchronized(sink) {
                sink.write(frame)
                sink.flush()
            }
        } catch (_: IOException) {
            System.exit(0)
        }
    }

    private fun startKeepalive(sink: OutputStream) {
        val frame = ShellClipFrames.keepalive()
        Thread({
            try {
                while (true) {
                    synchronized(sink) {
                        sink.write(frame)
                        sink.flush()
                    }
                    Thread.sleep(KEEPALIVE_MS)
                }
            } catch (_: Throwable) {
                // stdout closed (EPIPE) or interrupted
            }
            System.exit(0)
        }, "conduit-keepalive").apply {
            isDaemon = true
            start()
        }
    }

    /** Android sometimes reports one copy twice; drop the repeat within a short window. */
    private fun isDuplicate(frame: ByteArray): Boolean {
        val digest = MessageDigest.getInstance("SHA-256").digest(frame)
        val now = System.nanoTime() / 1_000_000
        val dup = lastDigest?.contentEquals(digest) == true && now - lastAt < DUPLICATE_WINDOW_MS
        lastDigest = digest
        lastAt = now
        return dup
    }

    /** Reads at most [max] bytes; null when the stream holds more (oversize images are dropped). */
    internal fun readBounded(input: InputStream, max: Int): ByteArray? {
        val buf = java.io.ByteArrayOutputStream()
        val chunk = ByteArray(16 * 1024)
        while (true) {
            val n = input.read(chunk)
            if (n < 0) break
            if (buf.size() + n > max) return null
            buf.write(chunk, 0, n)
        }
        return buf.toByteArray()
    }

    /**
     * A `com.android.shell` Context the way scrcpy builds one: a bare `ActivityThread` marked as the
     * system thread, its system context wrapped in [ShellContext], and the clipboard manager's
     * `mContext` pointed at the wrapper. Returns null when the platform rejects any step.
     */
    // Runs under `app_process` as the shell user, never inside the app, so the app's hidden-API
    // restrictions (and lint's BlockedPrivateApi check) don't apply to this code path.
    @SuppressLint("BlockedPrivateApi")
    @Suppress("DEPRECATION") // app_process needs a main looper before it can create the shell context
    private fun obtainShellContext(): Context? {
        if (Looper.myLooper() == null) Looper.prepareMainLooper()
        val atClass = Class.forName("android.app.ActivityThread")
        val thread = atClass.getDeclaredConstructor().apply { isAccessible = true }.newInstance()
        atClass.getDeclaredField("sCurrentActivityThread").apply { isAccessible = true }.set(null, thread)
        atClass.getDeclaredField("mSystemThread").apply { isAccessible = true }.setBoolean(thread, true)
        if (Build.VERSION.SDK_INT >= 31) {
            // Some ROMs read the configuration through it while creating contexts.
            runCatching {
                val cc = Class.forName("android.app.ConfigurationController")
                val ctor = cc.getDeclaredConstructor(Class.forName("android.app.ActivityThreadInternal")).apply { isAccessible = true }
                atClass.getDeclaredField("mConfigurationController").apply { isAccessible = true }.set(thread, ctor.newInstance(thread))
            }
        }
        runCatching {
            val bindClass = Class.forName("android.app.ActivityThread\$AppBindData")
            val bind = bindClass.getDeclaredConstructor().apply { isAccessible = true }.newInstance()
            val info = android.content.pm.ApplicationInfo().apply { packageName = ShellContext.SHELL_PACKAGE }
            bindClass.getDeclaredField("appInfo").apply { isAccessible = true }.set(bind, info)
            atClass.getDeclaredField("mBoundApplication").apply { isAccessible = true }.set(thread, bind)
        }
        val system = atClass.getDeclaredMethod("getSystemContext").apply { isAccessible = true }.invoke(thread) as? Context
            ?: return null
        val ctx = ShellContext(system)
        runCatching {
            val app = android.app.Instrumentation.newApplication(Application::class.java, ctx)
            atClass.getDeclaredField("mInitialApplication").apply { isAccessible = true }.set(thread, app)
        }
        return ctx
    }
}

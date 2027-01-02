package com.conduit.companion

import android.app.Activity
import android.app.Application
import android.content.ClipData
import android.content.ClipboardManager
import android.content.ContentProvider
import android.content.ContentValues
import android.content.Context
import android.database.Cursor
import android.database.MatrixCursor
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import android.provider.OpenableColumns
import java.io.FileNotFoundException
import java.io.IOException

/*
 * Super Clipboard on the phone. Text and images only ever live in memory: no logging, and no
 * file or MediaStore copy (images are served to paste targets from RAM through a pipe).
 */

/** Size and magic-byte checks shared by the RPC decoder and the bridge. */
object ClipboardValidation {
    const val MIME_PNG = "image/png"
    const val MIME_JPEG = "image/jpeg"
    const val MIME_WEBP = "image/webp"

    private val PNG = byteArrayOf(0x89.toByte(), 'P'.code.toByte(), 'N'.code.toByte(), 'G'.code.toByte(), 0x0D, 0x0A, 0x1A, 0x0A)

    /** MIME type implied by the leading magic bytes, or null when not PNG / JPEG / WebP. */
    fun sniffMime(b: ByteArray): String? = when {
        b.startsWith(PNG) -> MIME_PNG
        b.size >= 3 && b[0] == 0xFF.toByte() && b[1] == 0xD8.toByte() && b[2] == 0xFF.toByte() -> MIME_JPEG
        b.size >= 12 && b.ascii(0, "RIFF") && b.ascii(8, "WEBP") -> MIME_WEBP
        else -> null
    }

    /** Throws [DeviceException] 400 (bad type / mismatch) or 413 (too large). */
    fun validateImage(mime: String, bytes: ByteArray) {
        if (bytes.isEmpty()) throw DeviceException(Rpc.STATUS_BAD_REQUEST, "empty image")
        if (bytes.size > DeviceCodec.MAX_CLIP_IMAGE_BYTES) throw DeviceException(Rpc.STATUS_PAYLOAD_TOO_LARGE, "image too large")
        val sniffed = sniffMime(bytes) ?: throw DeviceException(Rpc.STATUS_BAD_REQUEST, "unsupported image format")
        if (sniffed != mime) throw DeviceException(Rpc.STATUS_BAD_REQUEST, "image mime does not match content")
    }

    private fun ByteArray.startsWith(p: ByteArray) = size >= p.size && p.indices.all { this[it] == p[it] }
    private fun ByteArray.ascii(at: Int, s: String) = s.indices.all { this[at + it] == s[it].code.toByte() }
}

/** The part of the clipboard the bridge needs; faked in JVM tests. */
interface ClipboardPlatform {
    /** The Conduit app has input focus, the only state in which Android 10+ lets it read the clipboard. */
    val appInForeground: Boolean
    fun writeText(text: String)

    /** Clipboard text, or null when empty, not text, or Android withheld it. */
    fun readText(): String?
    fun writeImage(img: ClipImage)

    /** Clipboard image (at most [maxBytes]), or null when empty, not an image, or withheld. */
    fun readImage(maxBytes: Int): ClipImage?
}

/** [onReceived] hears that the computer put something here (true: a picture), never what. */
class ClipboardBridge(private val platform: ClipboardPlatform, private val onReceived: (image: Boolean) -> Unit = {}) {
    fun setText(text: String) {
        if (text.toByteArray(Charsets.UTF_8).size > DeviceCodec.MAX_CLIP_TEXT_BYTES) {
            throw DeviceException(Rpc.STATUS_PAYLOAD_TOO_LARGE, "text too large")
        }
        platform.writeText(text)
        onReceived(false)
    }

    fun getText(): String {
        val text = platform.readText() ?: throw emptyOrBlocked()
        if (text.toByteArray(Charsets.UTF_8).size > DeviceCodec.MAX_CLIP_TEXT_BYTES) {
            throw DeviceException(Rpc.STATUS_PAYLOAD_TOO_LARGE, "text too large")
        }
        return text
    }

    fun setImage(mime: String, bytes: ByteArray) {
        ClipboardValidation.validateImage(mime, bytes)
        platform.writeImage(ClipImage(mime, bytes))
        onReceived(true)
    }

    fun getImage(): ClipImage {
        val img = platform.readImage(DeviceCodec.MAX_CLIP_IMAGE_BYTES) ?: throw emptyOrBlocked()
        ClipboardValidation.validateImage(img.mime, img.bytes)
        return img
    }

    /** A null read is only reported as "empty" while focused; in the background it is `403 focus_required`. */
    private fun emptyOrBlocked(): DeviceException =
        if (platform.appInForeground) {
            DeviceException(Rpc.STATUS_NOT_FOUND, "clipboard empty")
        } else {
            DeviceException(Rpc.STATUS_FORBIDDEN, DeviceCodec.FOCUS_REQUIRED, DeviceCodec.FOCUS_REQUIRED.toByteArray())
        }
}

/** Tracks whether any Conduit activity is resumed (needed for clipboard reads on Android 10+). */
object AppForeground {
    @Volatile
    var isForeground = false
        private set
    private var resumed = 0

    fun register(app: Application) {
        app.registerActivityLifecycleCallbacks(object : Application.ActivityLifecycleCallbacks {
            override fun onActivityResumed(activity: Activity) {
                synchronized(this@AppForeground) { resumed++; isForeground = true }
            }

            override fun onActivityPaused(activity: Activity) {
                synchronized(this@AppForeground) { resumed = (resumed - 1).coerceAtLeast(0); isForeground = resumed > 0 }
            }

            override fun onActivityCreated(activity: Activity, savedInstanceState: Bundle?) = Unit
            override fun onActivityStarted(activity: Activity) = Unit
            override fun onActivityStopped(activity: Activity) = Unit
            override fun onActivitySaveInstanceState(activity: Activity, outState: Bundle) = Unit
            override fun onActivityDestroyed(activity: Activity) = Unit
        })
    }
}

class AndroidClipboardPlatform(context: Context) : ClipboardPlatform {
    private val app = context.applicationContext
    private val clipboard = app.getSystemService(ClipboardManager::class.java)

    /** Android 9 lets any app read the clipboard at any time. */
    override val appInForeground: Boolean
        get() = AppForeground.isForeground || Build.VERSION.SDK_INT < Build.VERSION_CODES.Q

    override fun writeText(text: String) {
        ClipImageProvider.clear()
        clipboard.setPrimaryClip(ClipData.newPlainText("Conduit", text))
    }

    override fun readText(): String? {
        val clip = try {
            clipboard.primaryClip
        } catch (_: SecurityException) {
            null
        } ?: return null
        if (clip.itemCount == 0) return null
        // An image clip would otherwise coerce to its content:// URI text.
        if (!clip.description.hasMimeType("text/*")) return null
        // F-52: never coerceToText: for a URI item it reads the whole stream on this (main)
        // thread with no bound. Plain and HTML items carry their text; a URI-only item is skipped.
        // The size cap (413) is applied by the caller on the text already in memory.
        return clip.getItemAt(0).text?.toString()?.takeIf { it.isNotEmpty() }
    }

    override fun writeImage(img: ClipImage) {
        val uri = ClipImageProvider.publish(app, img)
        val clip = ClipData.newUri(app.contentResolver, "Conduit image", uri)
        clipboard.setPrimaryClip(clip)
    }

    override fun readImage(maxBytes: Int): ClipImage? {
        val clip = try {
            clipboard.primaryClip
        } catch (_: SecurityException) {
            null
        } ?: return null
        if (clip.itemCount == 0) return null
        val uri = clip.getItemAt(0).uri ?: return null
        ClipImageProvider.current(uri)?.let { return it }
        return try {
            val mime = app.contentResolver.getType(uri) ?: return null
            if (!mime.startsWith("image/")) return null
            val bytes = app.contentResolver.openInputStream(uri)?.use { BoundedRead.readAtMost(it, maxBytes) } ?: return null
            ClipImage(mime, bytes)
        } catch (_: IOException) {
            null
        } catch (_: SecurityException) {
            null
        }
    }


}

/**
 * Serves the clipboard image from RAM so paste targets can read it without any file or MediaStore
 * row being created. Not exported; Android grants read access only to the app that pastes.
 */
class ClipImageProvider : ContentProvider() {
    override fun onCreate() = true

    override fun getType(uri: Uri): String? = current(uri)?.mime

    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
        if (mode != "r") throw FileNotFoundException("read-only")
        val img = current(uri) ?: throw FileNotFoundException("gone")
        callingPackage?.let { HandOver.read(it, SystemClock.elapsedRealtime()) }
        // F-55: openPipeHelper writes on the platform's shared pool, not a new thread per open.
        return openPipeHelper(uri, img.mime, null, img) { output, _, _, _, data ->
            ParcelFileDescriptor.AutoCloseOutputStream(output).use { out ->
                try {
                    data?.let { out.write(it.bytes) }
                } catch (_: IOException) {
                    // reader went away
                }
            }
        }
    }

    override fun query(uri: Uri, projection: Array<out String>?, selection: String?, selectionArgs: Array<out String>?, sortOrder: String?): Cursor? {
        val img = current(uri) ?: return null
        val cols = projection ?: arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE)
        val row = cols.map { c ->
            when (c) {
                OpenableColumns.DISPLAY_NAME -> "clipboard." + img.mime.substringAfter('/')
                OpenableColumns.SIZE -> img.bytes.size.toLong()
                else -> null
            }
        }
        return MatrixCursor(cols).apply { addRow(row) }
    }

    override fun insert(uri: Uri, values: ContentValues?): Uri? = null
    override fun delete(uri: Uri, selection: String?, selectionArgs: Array<out String>?) = 0
    override fun update(uri: Uri, values: ContentValues?, selection: String?, selectionArgs: Array<out String>?) = 0

    companion object {
        @Volatile
        private var image: ClipImage? = null

        @Volatile
        private var serial = 0L

        private fun authority(context: Context) = context.packageName + ".clip"

        fun publish(context: Context, img: ClipImage): Uri {
            image = img
            ++serial
            return uri(context)
        }

        private fun uri(context: Context): Uri =
            Uri.Builder().scheme("content").authority(authority(context)).appendPath("image").appendPath(serial.toString()).build()

        /** The picture last put on the clipboard, and its type. */
        fun currentUri(context: Context): Pair<Uri, String>? = image?.let { uri(context) to it.mime }

        fun clear() {
            image = null
        }

        /** The published image when [uri] is ours and current. */
        fun current(uri: Uri): ClipImage? {
            val img = image ?: return null
            val last = uri.lastPathSegment?.toLongOrNull() ?: return null
            return if (last == serial) img else null
        }
    }
}

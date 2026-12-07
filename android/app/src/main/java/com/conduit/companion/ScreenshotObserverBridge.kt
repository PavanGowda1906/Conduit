package com.conduit.companion

import android.content.ContentResolver
import android.content.Context
import android.database.ContentObserver
import android.database.Cursor
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.MediaStore
import java.io.ByteArrayOutputStream
import java.io.Closeable
import java.io.File
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.RejectedExecutionException

/** Supplies MediaStore access so [ScreenshotObserverBridge] itself stays pure JVM-testable. */
interface ScreenshotWatchPlatform {
    /** Starts change notifications; closing the handle unregisters the observer immediately. */
    fun register(onChange: () -> Unit): AutoCloseable

    /** Max existing `_ID` plus the wall clock instant at which watching started. */
    fun captureBaseline(): ScreenshotBaseline

    /** Finalized images indexed after the baseline id, ordered by `_ID`. */
    fun newCandidates(baseline: ScreenshotBaseline): List<ScreenshotCandidate>

    /** Scaled JPEG preview (long edge <= [HandoffCodec.PREVIEW_MAX_EDGE], <= 64 KiB). */
    fun preview(candidate: ScreenshotCandidate): ByteArray?
}

/** What `CompanionSession` needs for `handoff.set_screenshot_watch`. */
interface ScreenshotHandoffBackend {
    fun setScreenshotWatch(owner: Any, enabled: Boolean)
    fun sessionClosed(owner: Any)

    object Unavailable : ScreenshotHandoffBackend {
        override fun setScreenshotWatch(owner: Any, enabled: Boolean) {
            throw DeviceException(Rpc.STATUS_UNAVAILABLE, "screenshot handoff unavailable")
        }

        override fun sessionClosed(owner: Any) = Unit
    }
}

/**
 * Owns the screenshot `ContentObserver` lifecycle. Registration happens only after an explicit
 * `handoff.set_screenshot_watch(true)` from one authenticated session; it is dropped immediately
 * on `false`, session close or service destroy. Scans and pushes run on one daemon executor so a
 * burst of `onChange` callbacks cannot reorder or duplicate an event.
 */
class ScreenshotObserverBridge(
    private val platform: ScreenshotWatchPlatform,
    private val jail: PathJail,
    private val emit: (ScreenshotEvent) -> Boolean,
) : ScreenshotHandoffBackend, Closeable {
    private val lock = Any()
    private val executor: ExecutorService = Executors.newSingleThreadExecutor { runnable ->
        Thread(runnable, "conduit-handoff").apply { isDaemon = true }
    }
    private val deduplicator = ScreenshotDeduplicator()

    private var registration: AutoCloseable? = null
    private var owner: Any? = null
    private var baseline: ScreenshotBaseline? = null
    private var scanQueued = false

    @Volatile
    private var closed = false

    /**
     * R-57: the MediaStore baseline query and the observer (un)registration are Binder calls, so
     * they run outside [lock]; the observer's main-thread `onChange` takes [lock] and must never
     * wait on them. The lock only swaps the installed watcher.
     */
    override fun setScreenshotWatch(owner: Any, enabled: Boolean) {
        if (!enabled) {
            val old = synchronized(lock) {
                if (closed || this.owner !== owner) return
                detachLocked()
            }
            runCatching { old?.close() }
            return
        }
        synchronized(lock) {
            if (closed) return
            if (this.owner === owner && registration != null) return
        }
        val base = platform.captureBaseline()
        val reg = platform.register { scheduleScan() }
        val old = synchronized(lock) {
            if (closed) {
                runCatching { reg.close() }
                return
            }
            val prev = detachLocked()
            this.owner = owner
            baseline = base
            deduplicator.clear()
            registration = reg
            prev
        }
        runCatching { old?.close() }
        scheduleScan()
    }

    override fun sessionClosed(owner: Any) {
        val old = synchronized(lock) {
            if (this.owner !== owner) return
            detachLocked()
        }
        runCatching { old?.close() }
    }

    fun isEnabledFor(owner: Any): Boolean = synchronized(lock) {
        !closed && this.owner === owner && registration != null
    }

    override fun close() {
        val old = synchronized(lock) {
            if (closed) return
            closed = true
            detachLocked()
        }
        runCatching { old?.close() }
        executor.shutdownNow()
    }

    /** Clears the watcher under [lock]; the caller closes the returned registration outside it. */
    private fun detachLocked(): AutoCloseable? {
        val reg = registration
        registration = null
        owner = null
        baseline = null
        scanQueued = false
        deduplicator.clear()
        return reg
    }

    private fun scheduleScan() {
        synchronized(lock) {
            if (closed || baseline == null || scanQueued) return
            scanQueued = true
        }
        try {
            executor.execute {
                synchronized(lock) { scanQueued = false }
                scan()
            }
        } catch (_: RejectedExecutionException) {
            // The service is shutting down.
        }
    }

    private fun scan() {
        val baseline: ScreenshotBaseline
        val owner: Any
        synchronized(lock) {
            baseline = this.baseline ?: return
            owner = this.owner ?: return
        }
        val candidates = try {
            platform.newCandidates(baseline)
        } catch (_: SecurityException) {
            return
        } catch (_: RuntimeException) {
            return
        }
        var newestId = baseline.maxMediaId
        for (candidate in candidates) {
            newestId = maxOf(newestId, candidate.mediaId)
            if (!ScreenshotClassifier.isHandoffImage(candidate.relativePath, candidate.isPending)) continue
            if (!ScreenshotClassifier.isNewerThanBaseline(candidate.mediaId, candidate.takenMs, baseline)) continue
            val vfsPath = candidate.vfsPath ?: continue
            if (!HandoffCodec.isHandoffImagePath(vfsPath)) continue
            try {
                jail.resolve(vfsPath)
            } catch (_: VfsException) {
                continue
            } catch (_: RuntimeException) {
                continue
            }
            val preview = try {
                platform.preview(candidate)
            } catch (_: SecurityException) {
                null
            } catch (_: RuntimeException) {
                null
            } ?: continue
            if (!HandoffCodec.isJpeg(preview) || preview.size > HandoffCodec.MAX_PREVIEW_JPEG_BYTES) continue
            // A stale scan that outlived its watcher must not consume ids in the new dedupe set.
            val stillWatching = synchronized(lock) {
                !closed && this.owner === owner && this.baseline === baseline
            }
            if (!stillWatching) return
            // Consume an id only once its preview is ready; the scan floor advances regardless, so
            // an undecodable row is not retried forever.
            if (!deduplicator.firstSighting(candidate.mediaId)) continue
            val event = ScreenshotEvent(
                mediaId = candidate.mediaId,
                vfsPath = vfsPath,
                name = candidate.name,
                mime = candidate.mime,
                sizeBytes = candidate.sizeBytes,
                width = candidate.width,
                height = candidate.height,
                takenMs = candidate.takenMs,
                previewJpeg = preview,
            )
            try {
                emit(event)
            } catch (_: RuntimeException) {
                // A closed session must never break the observer.
            }
        }
        // Move the query floor past everything this scan saw, even filtered rows. Dedupe is
        // bounded, so without this an evicted id would be emitted again on a later callback.
        synchronized(lock) {
            if (!closed && this.owner === owner && this.baseline === baseline) {
                this.baseline = baseline.copy(maxMediaId = newestId)
            }
        }
    }
}

/** MediaStore-backed platform for production. Paths are only used locally; nothing is logged. */
class AndroidScreenshotWatchPlatform(
    context: Context,
    private val jail: PathJail,
) : ScreenshotWatchPlatform {
    private val resolver: ContentResolver = context.applicationContext.contentResolver

    override fun register(onChange: () -> Unit): AutoCloseable {
        val observer = object : ContentObserver(Handler(Looper.getMainLooper())) {
            override fun onChange(selfChange: Boolean) {
                onChange()
            }

            override fun onChange(selfChange: Boolean, uri: Uri?) {
                onChange()
            }
        }
        resolver.registerContentObserver(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, true, observer)
        return AutoCloseable { resolver.unregisterContentObserver(observer) }
    }

    override fun captureBaseline(): ScreenshotBaseline {
        val now = System.currentTimeMillis()
        val maxId = try {
            resolver.query(
                MediaStore.Images.Media.EXTERNAL_CONTENT_URI,
                arrayOf("MAX(${MediaStore.MediaColumns._ID})"),
                null,
                null,
                null,
            )?.use { cursor ->
                if (cursor.moveToFirst() && !cursor.isNull(0)) cursor.getLong(0) else 0L
            } ?: 0L
        } catch (_: SecurityException) {
            0L
        }
        return ScreenshotBaseline(maxId, now)
    }

    override fun newCandidates(baseline: ScreenshotBaseline): List<ScreenshotCandidate> {
        val selection = "${MediaStore.MediaColumns._ID} > ? AND ${MediaStore.Images.Media.IS_PENDING} = 0"
        val args = arrayOf(baseline.maxMediaId.toString())
        val sort = "${MediaStore.MediaColumns._ID} ASC"
        @Suppress("DEPRECATION") // DATA is needed to map MediaStore rows onto VFS paths.
        val projection = arrayOf(
            MediaStore.MediaColumns._ID,
            MediaStore.MediaColumns.RELATIVE_PATH,
            MediaStore.MediaColumns.DISPLAY_NAME,
            MediaStore.MediaColumns.MIME_TYPE,
            MediaStore.MediaColumns.SIZE,
            MediaStore.MediaColumns.WIDTH,
            MediaStore.MediaColumns.HEIGHT,
            MediaStore.Images.Media.DATE_TAKEN,
            MediaStore.MediaColumns.DATE_ADDED,
            MediaStore.MediaColumns.DATA,
            MediaStore.Images.Media.IS_PENDING,
        )
        val cursor = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val extras = Bundle().apply {
                putString(ContentResolver.QUERY_ARG_SQL_SELECTION, selection)
                putStringArray(ContentResolver.QUERY_ARG_SQL_SELECTION_ARGS, args)
                putString(ContentResolver.QUERY_ARG_SQL_SORT_ORDER, sort)
                putInt(ContentResolver.QUERY_ARG_LIMIT, MAX_NEW_ROWS)
            }
            resolver.query(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, projection, extras, null)
        } else {
            resolver.query(
                MediaStore.Images.Media.EXTERNAL_CONTENT_URI,
                projection,
                selection,
                args,
                "$sort LIMIT $MAX_NEW_ROWS",
            )
        }
        return cursor?.use { readRows(it) } ?: emptyList()
    }

    @Suppress("DEPRECATION")
    private fun readRows(cursor: Cursor): List<ScreenshotCandidate> {
        val id = cursor.getColumnIndexOrThrow(MediaStore.MediaColumns._ID)
        val relative = cursor.getColumnIndexOrThrow(MediaStore.MediaColumns.RELATIVE_PATH)
        val name = cursor.getColumnIndexOrThrow(MediaStore.MediaColumns.DISPLAY_NAME)
        val mime = cursor.getColumnIndexOrThrow(MediaStore.MediaColumns.MIME_TYPE)
        val size = cursor.getColumnIndexOrThrow(MediaStore.MediaColumns.SIZE)
        val width = cursor.getColumnIndexOrThrow(MediaStore.MediaColumns.WIDTH)
        val height = cursor.getColumnIndexOrThrow(MediaStore.MediaColumns.HEIGHT)
        val taken = cursor.getColumnIndexOrThrow(MediaStore.Images.Media.DATE_TAKEN)
        val added = cursor.getColumnIndexOrThrow(MediaStore.MediaColumns.DATE_ADDED)
        val data = cursor.getColumnIndexOrThrow(MediaStore.MediaColumns.DATA)
        val pending = cursor.getColumnIndexOrThrow(MediaStore.Images.Media.IS_PENDING)
        val rows = ArrayList<ScreenshotCandidate>()
        while (cursor.moveToNext()) {
            val absolute = cursor.getString(data)
            val displayName = cursor.getString(name) ?: absolute?.let { File(it).name } ?: continue
            val vfsFromData = absolute?.let { jail.virtualOf(File(it)) }
            val relativePath = cursor.getString(relative)
                ?: vfsFromData?.substringBeforeLast('/', "")?.trimStart('/')
            val vfsPath = vfsFromData
                ?: relativePath?.let { ScreenshotClassifier.canonicalVirtualPath(it, displayName) }
                ?: continue
            val mimeType = normalizedMime(cursor.getString(mime), displayName)
            var imageWidth = cursor.getInt(width)
            var imageHeight = cursor.getInt(height)
            if ((imageWidth <= 0 || imageHeight <= 0) && absolute != null) {
                val bounds = boundsOf(absolute)
                if (bounds != null) {
                    imageWidth = bounds.first
                    imageHeight = bounds.second
                }
            }
            val takenMs = cursor.getLong(taken).takeIf { it > 0 }
                ?: (cursor.getLong(added) * 1000)
            val bytes = cursor.getLong(size).takeIf { it > 0 }
                ?: absolute?.let { File(it).length() } ?: 0L
            rows += ScreenshotCandidate(
                mediaId = cursor.getLong(id),
                relativePath = relativePath,
                vfsPath = vfsPath,
                absolutePath = absolute,
                name = displayName,
                mime = mimeType,
                sizeBytes = bytes,
                width = imageWidth,
                height = imageHeight,
                takenMs = takenMs,
                isPending = cursor.getInt(pending) != 0,
            )
        }
        return rows
    }

    private fun normalizedMime(mime: String?, name: String): String = when {
        mime == "image/jpeg" || mime == "image/png" -> mime
        name.endsWith(".jpg", ignoreCase = true) || name.endsWith(".jpeg", ignoreCase = true) -> "image/jpeg"
        else -> "image/png"
    }

    private fun boundsOf(path: String): Pair<Int, Int>? {
        val options = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(path, options)
        return if (options.outWidth > 0 && options.outHeight > 0) options.outWidth to options.outHeight else null
    }

    override fun preview(candidate: ScreenshotCandidate): ByteArray? {
        // Resolve through the jail rather than trusting MediaStore's DATA column.
        val path = candidate.vfsPath?.let { vfsPath ->
            try {
                jail.resolve(vfsPath).absolutePath
            } catch (_: VfsException) {
                null
            } catch (_: RuntimeException) {
                null
            }
        } ?: return null
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(path, bounds)
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
        var sample = 1
        while (maxOf(bounds.outWidth, bounds.outHeight) / (sample * 2) >= HandoffCodec.PREVIEW_MAX_EDGE * 2) {
            sample *= 2
        }
        val bitmap = try {
            BitmapFactory.decodeFile(path, BitmapFactory.Options().apply { inSampleSize = sample })
        } catch (_: RuntimeException) {
            null
        } ?: return null
        return try {
            encodeBounded(bitmap)
        } finally {
            bitmap.recycle()
        }
    }

    private fun encodeBounded(source: Bitmap): ByteArray? {
        val out = ByteArrayOutputStream(16 * 1024)
        var edge = HandoffCodec.PREVIEW_MAX_EDGE
        while (edge >= 32) {
            val scale = edge.toFloat() / maxOf(source.width, source.height)
            val scaled = if (scale < 1f) {
                Bitmap.createScaledBitmap(
                    source,
                    maxOf(1, (source.width * scale).toInt()),
                    maxOf(1, (source.height * scale).toInt()),
                    true,
                )
            } else {
                source
            }
            try {
                for (quality in intArrayOf(85, 70, 55, 40)) {
                    out.reset()
                    scaled.compress(Bitmap.CompressFormat.JPEG, quality, out)
                    val bytes = out.toByteArray()
                    if (bytes.size <= HandoffCodec.MAX_PREVIEW_JPEG_BYTES && HandoffCodec.isJpeg(bytes)) {
                        return bytes
                    }
                }
            } finally {
                if (scaled !== source) scaled.recycle()
            }
            edge /= 2
        }
        return null
    }

    private companion object {
        const val MAX_NEW_ROWS = 32
    }
}

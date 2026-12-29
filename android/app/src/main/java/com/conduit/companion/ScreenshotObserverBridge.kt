package com.conduit.companion

import android.content.ContentResolver
import android.content.Context
import android.database.ContentObserver
import android.database.Cursor
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.media.ExifInterface
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.MediaStore
import java.io.Closeable
import java.io.File
import java.io.IOException
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.RejectedExecutionException

/** Supplies MediaStore access so [ScreenshotObserverBridge] itself stays pure JVM-testable. */
interface ScreenshotWatchPlatform {
    /** Starts change notifications; closing the handle unregisters the observer immediately. */
    fun register(onChange: () -> Unit): AutoCloseable

    /** Max existing `_ID` plus the wall clock instant at which watching started. */
    fun captureBaseline(): ScreenshotBaseline

    /** Images indexed after the baseline id, ordered by `_ID`; one still being saved is marked `isPending`. */
    fun newCandidates(baseline: ScreenshotBaseline): List<ScreenshotCandidate>

    /** The images with these ids as they are now, ordered by `_ID`; one that is gone is left out. */
    fun lookAgain(mediaIds: Collection<Long>): List<ScreenshotCandidate>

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

    /**
     * Pictures a scan went past before they were ready: still being saved, or without a preview yet. They are
     * asked for by id, so the scan floor moves on without them. The value is the row as it was last seen. A new
     * map per watch; only the scan thread changes it.
     */
    private var unfinished = LinkedHashMap<Long, ScreenshotCandidate>()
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
        unfinished = LinkedHashMap()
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
        val unfinished: LinkedHashMap<Long, ScreenshotCandidate>
        synchronized(lock) {
            baseline = this.baseline ?: return
            owner = this.owner ?: return
            unfinished = this.unfinished
        }
        val candidates = try {
            val again = if (unfinished.isEmpty()) emptyList() else platform.lookAgain(unfinished.keys.toList())
            // Deleted before it was finished.
            unfinished.keys.retainAll(again.mapTo(HashSet()) { it.mediaId })
            again + platform.newCandidates(baseline)
        } catch (_: SecurityException) {
            return
        } catch (_: RuntimeException) {
            return
        }
        var newestId = baseline.maxMediaId
        for (candidate in candidates) {
            newestId = maxOf(newestId, candidate.mediaId)
            val before = unfinished.remove(candidate.mediaId)
            if (!ScreenshotClassifier.isHandoffImage(candidate.relativePath, isPending = false)) continue
            // The id of one seen before was checked then; the floor has passed it since.
            val from = if (before == null) baseline else baseline.copy(maxMediaId = 0)
            if (candidate.isPending) {
                if (candidate.mediaId > from.maxMediaId) unfinished[candidate.mediaId] = candidate
                continue
            }
            if (!ScreenshotClassifier.isNewerThanBaseline(candidate.mediaId, candidate.takenMs, from)) continue
            // Nothing happened to it since its preview failed.
            if (candidate == before) {
                unfinished[candidate.mediaId] = candidate
                continue
            }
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
            }
            if (preview == null) {
                unfinished[candidate.mediaId] = candidate
                continue
            }
            if (!HandoffCodec.isJpeg(preview) || preview.size > HandoffCodec.MAX_PREVIEW_JPEG_BYTES) continue
            // A stale scan that outlived its watcher must not consume ids in the new dedupe set.
            val stillWatching = synchronized(lock) {
                !closed && this.owner === owner && this.baseline === baseline
            }
            if (!stillWatching) return
            // Consume an id only once its preview is ready.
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
        // Some phones leave entries behind that never get finished: only the newest few are kept.
        while (unfinished.size > MAX_UNFINISHED) unfinished.remove(unfinished.keys.first())
        if (newestId == baseline.maxMediaId) return
        // Move the query floor past everything this scan saw, even filtered rows. Dedupe is
        // bounded, so without this an evicted id would be emitted again on a later callback.
        synchronized(lock) {
            if (!closed && this.owner === owner && this.baseline === baseline) {
                this.baseline = baseline.copy(maxMediaId = newestId)
            }
        }
        // A scan reads a limited number of rows: look for more until there is nothing new.
        scheduleScan()
    }

    private companion object {
        const val MAX_UNFINISHED = 32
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

    override fun newCandidates(baseline: ScreenshotBaseline): List<ScreenshotCandidate> =
        query("${MediaStore.MediaColumns._ID} > ?", arrayOf(baseline.maxMediaId.toString()))

    override fun lookAgain(mediaIds: Collection<Long>): List<ScreenshotCandidate> =
        query("${MediaStore.MediaColumns._ID} IN (${mediaIds.joinToString { "?" }})", mediaIds.map(Long::toString).toTypedArray())

    private fun query(selection: String, args: Array<String>): List<ScreenshotCandidate> {
        // Android 9 has neither column: a file shows up there once it is written, and its folder is in DATA.
        val hasPending = Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q
        val sort = "${MediaStore.MediaColumns._ID} ASC"
        @Suppress("DEPRECATION") // DATA is needed to map MediaStore rows onto VFS paths.
        val projection = listOfNotNull(
            MediaStore.MediaColumns._ID,
            MediaStore.MediaColumns.RELATIVE_PATH.takeIf { hasPending },
            MediaStore.MediaColumns.DISPLAY_NAME,
            MediaStore.MediaColumns.MIME_TYPE,
            MediaStore.MediaColumns.SIZE,
            MediaStore.MediaColumns.WIDTH,
            MediaStore.MediaColumns.HEIGHT,
            MediaStore.Images.Media.ORIENTATION,
            MediaStore.Images.Media.DATE_TAKEN,
            MediaStore.MediaColumns.DATE_ADDED,
            MediaStore.MediaColumns.DATA,
            MediaStore.Images.Media.IS_PENDING.takeIf { hasPending },
        ).toTypedArray()
        val images = MediaStore.Images.Media.EXTERNAL_CONTENT_URI
        val cursor = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val extras = Bundle().apply {
                putString(ContentResolver.QUERY_ARG_SQL_SELECTION, selection)
                putStringArray(ContentResolver.QUERY_ARG_SQL_SELECTION_ARGS, args)
                putString(ContentResolver.QUERY_ARG_SQL_SORT_ORDER, sort)
                putInt(ContentResolver.QUERY_ARG_LIMIT, MAX_NEW_ROWS)
                putInt(MediaStore.QUERY_ARG_MATCH_PENDING, MediaStore.MATCH_INCLUDE)
            }
            resolver.query(images, projection, extras, null)
        } else {
            @Suppress("DEPRECATION") // Android 10's way to include them.
            val uri = if (hasPending) MediaStore.setIncludePending(images) else images
            resolver.query(uri, projection, selection, args, "$sort LIMIT $MAX_NEW_ROWS")
        }
        return cursor?.use { readRows(it) } ?: emptyList()
    }

    @Suppress("DEPRECATION")
    private fun readRows(cursor: Cursor): List<ScreenshotCandidate> {
        val id = cursor.getColumnIndexOrThrow(MediaStore.MediaColumns._ID)
        val relative = cursor.getColumnIndex(MediaStore.MediaColumns.RELATIVE_PATH) // -1: not on this Android
        val name = cursor.getColumnIndexOrThrow(MediaStore.MediaColumns.DISPLAY_NAME)
        val mime = cursor.getColumnIndexOrThrow(MediaStore.MediaColumns.MIME_TYPE)
        val size = cursor.getColumnIndexOrThrow(MediaStore.MediaColumns.SIZE)
        val width = cursor.getColumnIndexOrThrow(MediaStore.MediaColumns.WIDTH)
        val height = cursor.getColumnIndexOrThrow(MediaStore.MediaColumns.HEIGHT)
        val orientation = cursor.getColumnIndex(MediaStore.Images.Media.ORIENTATION)
        val taken = cursor.getColumnIndexOrThrow(MediaStore.Images.Media.DATE_TAKEN)
        val added = cursor.getColumnIndexOrThrow(MediaStore.MediaColumns.DATE_ADDED)
        val data = cursor.getColumnIndexOrThrow(MediaStore.MediaColumns.DATA)
        val pending = cursor.getColumnIndex(MediaStore.Images.Media.IS_PENDING)
        val rows = ArrayList<ScreenshotCandidate>()
        while (cursor.moveToNext()) {
            val absolute = cursor.getString(data)
            val displayName = cursor.getString(name) ?: absolute?.let { File(it).name } ?: continue
            val vfsFromData = absolute?.let { jail.virtualOf(File(it)) }
            val relativePath = relative.takeIf { it >= 0 }?.let(cursor::getString)
                ?: vfsFromData?.substringBeforeLast('/', "")?.trimStart('/')
            val vfsPath = vfsFromData
                ?: relativePath?.let { ScreenshotClassifier.canonicalVirtualPath(it, displayName) }
                ?: continue
            val mimeType = ScreenshotClassifier.mimeForTheComputer(cursor.getString(mime), displayName)
            val degrees = if (orientation >= 0) cursor.getInt(orientation) else 0
            var (seenWidth, seenHeight) = ScreenshotClassifier.sizeAsSeen(cursor.getInt(width), cursor.getInt(height), degrees)
            val isPending = pending >= 0 && cursor.getInt(pending) != 0
            if ((seenWidth <= 0 || seenHeight <= 0) && absolute != null && !isPending) {
                val bounds = sizeInFile(absolute)
                if (bounds != null) {
                    seenWidth = bounds.first
                    seenHeight = bounds.second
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
                width = seenWidth,
                height = seenHeight,
                takenMs = takenMs,
                isPending = isPending,
            )
        }
        return rows
    }

    /** For a row Android has not filled in yet. */
    private fun sizeInFile(path: String): Pair<Int, Int>? {
        val options = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(path, options)
        if (options.outWidth <= 0 || options.outHeight <= 0) return null
        val turn = try {
            ExifInterface(path).getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL)
        } catch (_: IOException) {
            ExifInterface.ORIENTATION_NORMAL
        }
        val lies = turn in ExifInterface.ORIENTATION_TRANSPOSE..ExifInterface.ORIENTATION_ROTATE_270
        return ScreenshotClassifier.sizeAsSeen(options.outWidth, options.outHeight, if (lies) 90 else 0)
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
        // Unlike BitmapFactory it turns a photo the way the phone was held.
        val bitmap = try {
            ImageDecoder.decodeBitmap(ImageDecoder.createSource(File(path))) { decoder, info, _ ->
                var sample = 1
                while (maxOf(info.size.width, info.size.height) / (sample * 2) >= HandoffCodec.PREVIEW_MAX_EDGE * 2) sample *= 2
                decoder.setTargetSampleSize(sample)
                decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            }
        } catch (_: IOException) {
            return null // Not written to the end yet, or no picture.
        } catch (_: RuntimeException) {
            return null
        }
        return try {
            JpegFit.encode(bitmap, HandoffCodec.PREVIEW_MAX_EDGE, HandoffCodec.MAX_PREVIEW_JPEG_BYTES, HandoffCodec::isJpeg)
        } finally {
            bitmap.recycle()
        }
    }

    private companion object {
        const val MAX_NEW_ROWS = 32
    }
}

package com.conduit.companion

import java.io.File
import java.io.IOException
import java.io.RandomAccessFile
import java.security.SecureRandom

/** One staged file of a share: a private copy under the app cache, addressed only by index. */
class StagedFile(val meta: SharedFileMeta, val file: File)

/**
 * Pure-JVM registry of files the user shared from the Android share sheet. Copies live in
 * `<root>/<shareId>/<index>` (never under the user's file names), are served to the Mac by
 * `(shareId, index, offset)` only, and are deleted on release, expiry or [clear].
 */
class ShareStaging(
    private val root: File,
    /** R-64: monotonic (production passes `SystemClock::elapsedRealtime`); share expiry only. */
    private val clock: () -> Long = { System.nanoTime() / 1_000_000 },
    /** Wall clock, compared only with `File.lastModified()` for orphaned directories. */
    private val wallClock: () -> Long = System::currentTimeMillis,
    private val random: SecureRandom = SecureRandom(),
) {
    /** R-64: expires [TTL_MS] after its last use, so a long multi-file download is never cut off. */
    private class Entry(val files: List<StagedFile>, @Volatile var lastUsedMs: Long)

    private val entries = HashMap<Long, Entry>()

    /** File shares still being copied: [sweep] never deletes their directories. */
    private val inProgress = HashSet<Long>()

    /** A fresh non-zero positive id. */
    @Synchronized
    fun newShareId(): Long {
        while (true) {
            val id = random.nextLong() and Long.MAX_VALUE
            if (id != 0L && id !in entries && id !in inProgress) return id
        }
    }

    /** A fresh id for a file share whose copy starts now; ends with [register] or [release]. */
    @Synchronized
    fun beginShare(): Long = newShareId().also { inProgress.add(it) }

    /** Usable bytes on the staging volume (0 when it cannot be read). */
    fun usableSpace(): Long {
        if (!root.isDirectory) root.mkdirs()
        return root.usableSpace
    }

    /** Directory the caller copies file `index` into (as plain file name `index`). */
    fun slotFile(shareId: Long, index: Int): File {
        val dir = File(root, shareId.toString())
        if (!dir.isDirectory && !dir.mkdirs() && !dir.isDirectory) throw IOException("cannot create staging dir")
        return File(dir, index.toString())
    }

    fun register(shareId: Long, files: List<StagedFile>) {
        val expired = synchronized(this) {
            inProgress.remove(shareId)
            entries[shareId] = Entry(files, clock())
            takeExpiredLocked()
        }
        expired.forEach(::deleteDir)
    }

    /** Returns up to [length] bytes at [offset]; empty at end of file. */
    fun read(shareId: Long, index: Int, offset: Long, length: Int): ByteArray {
        val (staged, expired) = synchronized(this) {
            val expired = takeExpiredLocked()
            // A share still registered is touched, so it never expires while it is being read.
            val file = entries[shareId]?.also { it.lastUsedMs = clock() }?.files?.getOrNull(index)
            file to expired
        }
        expired.forEach(::deleteDir)
        staged ?: throw VfsException(Rpc.STATUS_NOT_FOUND, "unknown share")
        val size = staged.file.length()
        if (offset < 0 || offset > size) throw VfsException(Rpc.STATUS_RANGE_NOT_SATISFIABLE, "offset past end")
        val n = minOf(length.toLong(), size - offset).toInt()
        if (n <= 0) return ByteArray(0)
        return try {
            RandomAccessFile(staged.file, "r").use { raf ->
                raf.seek(offset)
                ByteArray(n).also { raf.readFully(it) }
            }
        } catch (_: IOException) {
            throw VfsException(Rpc.STATUS_NOT_FOUND, "staged file gone")
        }
    }

    fun release(shareId: Long) {
        synchronized(this) {
            entries.remove(shareId)
            inProgress.remove(shareId)
        }
        deleteDir(shareId)
    }

    /** Deletes every staged share (service start/stop). */
    fun clear() {
        val ids = synchronized(this) { entries.keys.toList().also { entries.clear() } }
        ids.forEach(::deleteDir)
        root.listFiles()?.forEach { it.deleteRecursively() }
    }

    /**
     * Periodic sweep (F-17): drops expired shares and any leftover directory that is neither
     * registered nor still being copied and has not been written for [TTL_MS] (for example the
     * remains of a copy whose process died).
     */
    fun sweep() {
        val expired = synchronized(this) { takeExpiredLocked() }
        expired.forEach(::deleteDir)
        val wallNow = wallClock()
        val orphans = synchronized(this) {
            root.listFiles().orEmpty().filter { dir ->
                val id = dir.name.toLongOrNull()
                val known = id != null && (id in entries || id in inProgress)
                !known && wallNow - newestWrite(dir) > TTL_MS
            }
        }
        orphans.forEach { it.deleteRecursively() }
    }

    private fun newestWrite(f: File): Long =
        maxOf(f.lastModified(), f.listFiles().orEmpty().maxOfOrNull { it.lastModified() } ?: 0L)

    /** Unregisters expired shares; the caller deletes their directories outside the monitor. */
    private fun takeExpiredLocked(): List<Long> {
        val now = clock()
        val expired = entries.filter { now - it.value.lastUsedMs > TTL_MS }.keys.toList()
        expired.forEach { entries.remove(it) }
        return expired
    }

    private fun deleteDir(shareId: Long) {
        File(root, shareId.toString()).deleteRecursively()
    }

    companion object {
        const val TTL_MS = 30L * 60 * 1000

        /** How often the service runs [sweep]. */
        const val SWEEP_INTERVAL_MS = 10L * 60 * 1000
    }
}

/** Pure helpers for turning a share-sheet intent into a protocol payload. */
object ShareIntentClassifier {
    /** Whole-text URLs become a link; everything else stays plain text. Null for blank input. */
    fun classifyText(raw: String?): ShareContent? {
        val text = raw?.trim().orEmpty()
        if (text.isEmpty()) return null
        if (ShareCodec.isAllowedShareUrl(text)) return ShareContent.Url(text)
        val bytes = text.toByteArray(Charsets.UTF_8)
        val clipped = if (bytes.size <= ShareCodec.MAX_TEXT_BYTES) text else Utf8.truncate(text, ShareCodec.MAX_TEXT_BYTES)
        return ShareContent.Text(clipped)
    }

    /** Safe single-component display name; falls back to `shared-<index>` and keeps the extension. */
    fun sanitizeName(raw: String?, index: Int): String {
        val cleaned = raw.orEmpty()
            .substringAfterLast('/')
            .substringAfterLast('\\')
            .filterNot { Character.isISOControl(it) }
            .trim()
            .trimStart('.')
        val name = Utf8.truncate(cleaned, ShareCodec.MAX_NAME_LEN)
        return if (ShareCodec.isSafeShareName(name)) name else "shared-${index + 1}"
    }
}

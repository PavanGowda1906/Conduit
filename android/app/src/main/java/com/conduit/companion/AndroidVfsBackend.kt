package com.conduit.companion

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.media.MediaScannerConnection
import android.os.Build
import android.os.Environment
import android.webkit.MimeTypeMap
import android.system.ErrnoException
import android.system.OsConstants
import androidx.core.content.ContextCompat
import java.io.File
import java.io.FileNotFoundException
import java.io.IOException
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.nio.channels.FileChannel
import java.nio.file.AtomicMoveNotSupportedException
import java.nio.file.FileVisitResult
import java.nio.file.Files
import java.nio.file.LinkOption
import java.nio.file.Path
import java.nio.file.SimpleFileVisitor
import java.nio.file.StandardCopyOption
import java.nio.file.StandardOpenOption
import java.nio.file.attribute.BasicFileAttributes

/** Android services the file backend needs; faked in JVM tests. */
interface VfsPlatform {
    fun hasAllFilesAccess(): Boolean
    fun mimeOf(name: String): String
    /** Tell MediaStore about created, changed or deleted paths. */
    fun scan(paths: List<String>)
    val media: MediaSource

    /** R-58: the errno behind [e] (its `ErrnoException` cause on Android); null when unknown. */
    fun errnoOf(e: Throwable): IoErrno? = null
}

/** The errnos the file backend maps to a status (R-58); everything else is [Other]. */
enum class IoErrno {
    NoSpace, Quota, Access, Perm, ReadOnly, NotFound, NameTooLong, CrossDevice, Other;

    companion object {
        /**
         * NIO's `FileSystemException` carries only libc's strerror text as its reason, never an
         * errno cause, so this is the one place a reason string is read.
         */
        fun fromReason(reason: String?): IoErrno {
            val r = reason ?: return Other
            return when {
                r.contains("No space left") -> NoSpace
                r.contains("quota", ignoreCase = true) -> Quota
                r.contains("Permission denied") -> Access
                r.contains("Operation not permitted") -> Perm
                r.contains("Read-only file system") -> ReadOnly
                r.contains("No such file") -> NotFound
                r.contains("File name too long") -> NameTooLong
                r.contains("Cross-device link") -> CrossDevice
                else -> Other
            }
        }

        /** The status a failed file operation answers with. */
        fun status(errno: IoErrno, e: IOException): Int = when (errno) {
            NoSpace, Quota -> Rpc.STATUS_INSUFFICIENT_STORAGE
            Access, Perm, ReadOnly -> Rpc.STATUS_FORBIDDEN
            NameTooLong -> Rpc.STATUS_BAD_REQUEST
            NotFound -> Rpc.STATUS_NOT_FOUND
            CrossDevice, Other ->
                if (e is java.io.FileNotFoundException || e is java.nio.file.NoSuchFileException) Rpc.STATUS_NOT_FOUND else Rpc.STATUS_INTERNAL
        }
    }
}

class MediaRow(val absolutePath: String, val name: String, val size: Long, val mtimeMs: Long, val mime: String)
class MediaRows(val rows: List<MediaRow>, val totalCount: Int)

interface MediaSource {
    fun query(category: MediaCategory, search: String, offset: Long, limit: Long): MediaRows
    /** JPEG bytes no larger than [VfsCodec.MAX_THUMB_BYTES], or null when no thumbnail can be made. */
    fun thumbnail(file: File, mime: String, maxPx: Int): ByteArray?
}

/**
 * `vfs.*` / `media.*` over the shared storage root. Every path goes through [PathJail]; nothing is
 * served without All Files Access (`403`, never an empty listing). Uploads are staged in
 * [stagingDir] and only appear at their destination on `write_commit`.
 * One instance belongs to one session; [close] aborts its staged writes.
 */
class AndroidVfsBackend(
    root: File,
    private val stagingDir: File,
    private val platform: VfsPlatform,
    /** Monotonic nanoseconds; replaced in tests to exercise the search time budget. */
    private val clock: () -> Long = System::nanoTime,
) : VfsBackend {
    private val jail = PathJail(root)
    private val lock = Any()
    private val writes = HashMap<Long, Staged>()
    private var nextId = 1L

    private class Staged(
        val id: Long,
        val virtual: String,
        val tmp: File,
        val channel: FileChannel,
        val expected: Long,
        val overwrite: Boolean,
    ) {
        var written = 0L
    }

    init {
        stagingDir.mkdirs()
        // Leftovers from sessions that died without cleanup (process killed mid-upload).
        val cutoff = System.currentTimeMillis() - STALE_MS
        stagingDir.listFiles()?.filter { it.name.endsWith(".part") && it.lastModified() < cutoff }?.forEach { it.delete() }
    }

    private fun requireAccess() {
        if (!platform.hasAllFilesAccess()) throw VfsException(Rpc.STATUS_FORBIDDEN, "All files access not granted")
    }

    private fun exists(f: File) = Files.exists(f.toPath(), LinkOption.NOFOLLOW_LINKS)

    private fun entryOf(f: File): FileEntry {
        val v = jail.virtualOf(f) ?: throw VfsException(Rpc.STATUS_FORBIDDEN, "outside storage root")
        val dir = f.isDirectory
        return FileEntry(
            path = v,
            name = if (v == "/") "" else f.name,
            isDir = dir,
            size = if (dir) 0 else f.length(),
            mtimeMs = f.lastModified(),
            mime = if (dir) "" else platform.mimeOf(f.name),
        )
    }

    private fun existing(path: String): File {
        val f = jail.resolve(path)
        if (!f.exists()) throw VfsException(Rpc.STATUS_NOT_FOUND, "not found")
        return f
    }

    /** R-58: typed errno first (platform seam), NIO's reason second; never the message text. */
    private fun errnoOf(e: IOException): IoErrno =
        platform.errnoOf(e) ?: (e as? java.nio.file.FileSystemException)?.let { IoErrno.fromReason(it.reason) } ?: IoErrno.Other

    private fun ioStatus(e: IOException): Int = IoErrno.status(errnoOf(e), e)

    private inline fun <T> io(block: () -> T): T = try {
        block()
    } catch (e: IOException) {
        throw VfsException(ioStatus(e), "i/o failure")
    }

    override fun list(path: String, offset: Long, limit: Long): ListPage {
        requireAccess()
        val dir = existing(path)
        if (!dir.isDirectory) throw VfsException(Rpc.STATUS_CONFLICT, "not a directory")
        val children = (dir.listFiles() ?: throw VfsException(Rpc.STATUS_FORBIDDEN, "directory not readable"))
            .filter { !Files.isSymbolicLink(it.toPath()) || insideJail(it) }
            .toMutableList()
        children.sortWith(compareByDescending<File> { it.isDirectory }.thenBy { it.name.lowercase() }.thenBy { it.name })
        val max = limit.coerceIn(1, VfsCodec.MAX_PAGE_LIMIT).toInt()
        val start = offset.coerceIn(0, children.size.toLong()).toInt()
        val out = ArrayList<FileEntry>(minOf(max, children.size - start))
        var bytes = 0
        var i = start
        while (i < children.size && out.size < max) {
            val e = entryOf(children[i])
            val cost = 23 + Utf8.length(e.path) + Utf8.length(e.name) + e.mime.length
            if (out.isNotEmpty() && bytes + cost > VfsCodec.MAX_PAGE_BYTES) break
            out += e
            bytes += cost
            i++
        }
        return ListPage(out, i < children.size)
    }

    /** Symlinks are listed only when their real target stays inside the root. */
    private fun insideJail(f: File): Boolean {
        val v = jail.virtualOf(f) ?: return false
        return runCatching { jail.resolve(v) }.isSuccess
    }

    override fun stat(path: String): FileEntry {
        requireAccess()
        return entryOf(existing(path))
    }

    override fun read(path: String, offset: Long, length: Int): ReadChunk {
        requireAccess()
        if (length < 0 || length > VfsCodec.MAX_CHUNK) throw VfsException(Rpc.STATUS_BAD_REQUEST, "bad length")
        val f = existing(path)
        if (f.isDirectory) throw VfsException(Rpc.STATUS_CONFLICT, "is a directory")
        return io {
            RandomAccessFile(f, "r").use { raf ->
                val ch = raf.channel
                val size = ch.size()
                if (offset > size) throw VfsException(Rpc.STATUS_RANGE_NOT_SATISFIABLE, "offset past end")
                val want = minOf(length.toLong(), size - offset).toInt()
                val buf = ByteBuffer.allocate(want)
                while (buf.hasRemaining()) {
                    if (ch.read(buf, offset + buf.position()) < 0) break
                }
                val data = if (buf.position() == want) buf.array() else buf.array().copyOf(buf.position())
                ReadChunk(size, offset + data.size >= size, data)
            }
        }
    }

    override fun writeOpen(path: String, expectedSize: Long, overwrite: Boolean): Long {
        requireAccess()
        val virtual = jail.normalize(path)
        val target = jail.resolve(virtual)
        if (target == jail.root || target.isDirectory) throw VfsException(Rpc.STATUS_CONFLICT, "is a directory")
        if (exists(target) && !overwrite) throw VfsException(Rpc.STATUS_CONFLICT, "exists")
        val parent = target.parentFile
        if (parent == null || !parent.isDirectory) throw VfsException(Rpc.STATUS_NOT_FOUND, "parent missing")
        if (expectedSize > 0 && (stagingDir.usableSpace < expectedSize || parent.usableSpace < expectedSize)) {
            throw VfsException(Rpc.STATUS_INSUFFICIENT_STORAGE, "not enough space")
        }
        synchronized(lock) {
            if (writes.size >= MAX_OPEN_WRITES) throw VfsException(Rpc.STATUS_UNAVAILABLE, "too many open writes")
            val id = nextId
            nextId = if (nextId >= 0xFFFFFFFFL) 1 else nextId + 1
            val tmp = File(stagingDir, "conduit-$id-${System.nanoTime()}.part")
            val channel = io {
                FileChannel.open(tmp.toPath(), StandardOpenOption.CREATE_NEW, StandardOpenOption.WRITE)
            }
            writes[id] = Staged(id, virtual, tmp, channel, expectedSize, overwrite)
            return id
        }
    }

    private fun staged(id: Long): Staged =
        synchronized(lock) { writes[id] } ?: throw VfsException(Rpc.STATUS_NOT_FOUND, "unknown write id")

    override fun writeChunk(writeId: Long, offset: Long, data: ByteBuffer) {
        val s = staged(writeId)
        synchronized(s) {
            val len = data.remaining()
            if (offset != s.written) throw VfsException(Rpc.STATUS_RANGE_NOT_SATISFIABLE, "out-of-sequence chunk")
            if (s.expected > 0 && offset + len > s.expected) throw VfsException(Rpc.STATUS_RANGE_NOT_SATISFIABLE, "past expected size")
            io {
                var pos = offset
                while (data.hasRemaining()) pos += s.channel.write(data, pos)
            }
            s.written += len
        }
    }

    override fun writeCommit(writeId: Long): FileEntry {
        val s = synchronized(lock) { writes.remove(writeId) } ?: throw VfsException(Rpc.STATUS_NOT_FOUND, "unknown write id")
        synchronized(s) {
            try {
                if (s.expected > 0 && s.written != s.expected) throw VfsException(Rpc.STATUS_CONFLICT, "size mismatch")
                io { s.channel.force(true) }
                s.channel.close()
                // Re-resolve: the destination may have changed (e.g. a symlink swapped in) since open.
                val target = jail.resolve(s.virtual)
                if (target.isDirectory) throw VfsException(Rpc.STATUS_CONFLICT, "is a directory")
                if (exists(target) && !s.overwrite) throw VfsException(Rpc.STATUS_CONFLICT, "exists")
                io { moveInto(s, target) }
                platform.scan(listOf(target.absolutePath))
                return entryOf(target)
            } finally {
                runCatching { s.channel.close() }
                s.tmp.delete()
            }
        }
    }

    /** Atomic rename when possible; otherwise copy beside the target and rename that into place. */
    private fun moveInto(s: Staged, target: File) {
        val replace = if (s.overwrite) arrayOf(StandardCopyOption.REPLACE_EXISTING) else emptyArray()
        try {
            Files.move(s.tmp.toPath(), target.toPath(), StandardCopyOption.ATOMIC_MOVE, *replace)
            return
        } catch (_: AtomicMoveNotSupportedException) {
        } catch (e: IOException) {
            if (errnoOf(e) != IoErrno.CrossDevice) throw e
        }
        // Without the file's own name: a long one would leave no room for the rest.
        val sibling = File(target.parentFile, ".conduit-${s.id}-${System.nanoTime()}.part")
        try {
            FileChannel.open(s.tmp.toPath(), StandardOpenOption.READ).use { src ->
                FileChannel.open(sibling.toPath(), StandardOpenOption.CREATE_NEW, StandardOpenOption.WRITE).use { dst ->
                    var pos = 0L
                    val size = src.size()
                    while (pos < size) pos += src.transferTo(pos, size - pos, dst)
                    dst.force(true)
                }
            }
            Files.move(sibling.toPath(), target.toPath(), StandardCopyOption.ATOMIC_MOVE, *replace)
        } finally {
            sibling.delete()
        }
    }

    override fun writeAbort(writeId: Long) {
        val s = synchronized(lock) { writes.remove(writeId) } ?: throw VfsException(Rpc.STATUS_NOT_FOUND, "unknown write id")
        discard(s)
    }

    private fun discard(s: Staged) {
        synchronized(s) {
            runCatching { s.channel.close() }
            s.tmp.delete()
        }
    }

    override fun close() {
        val all = synchronized(lock) { writes.values.toList().also { writes.clear() } }
        all.forEach(::discard)
    }

    /** Number of staged uploads (for tests and diagnostics). */
    fun openWrites(): Int = synchronized(lock) { writes.size }

    override fun mkdir(path: String) {
        requireAccess()
        val f = jail.resolve(path)
        if (exists(f)) throw VfsException(Rpc.STATUS_CONFLICT, "exists")
        if (f.parentFile?.isDirectory != true) throw VfsException(Rpc.STATUS_NOT_FOUND, "parent missing")
        if (!f.mkdir()) throw VfsException(Rpc.STATUS_INTERNAL, "mkdir failed")
    }

    override fun rename(from: String, to: String, overwrite: Boolean) {
        requireAccess()
        val src = jail.resolveMutable(from)
        val dst = jail.resolveMutable(to)
        if (!exists(src)) throw VfsException(Rpc.STATUS_NOT_FOUND, "not found")
        if (src == dst) return
        if (dst.path.startsWith(src.path + "/")) throw VfsException(Rpc.STATUS_CONFLICT, "into own subtree")
        if (dst.parentFile?.isDirectory != true) throw VfsException(Rpc.STATUS_NOT_FOUND, "parent missing")
        if (exists(dst)) {
            if (!overwrite) throw VfsException(Rpc.STATUS_CONFLICT, "exists")
            if (dst.isDirectory || src.isDirectory) throw VfsException(Rpc.STATUS_CONFLICT, "cannot replace a directory")
        }
        val opts = if (overwrite) arrayOf(StandardCopyOption.REPLACE_EXISTING) else emptyArray()
        io { Files.move(src.toPath(), dst.toPath(), *opts) }
        platform.scan(listOf(src.absolutePath, dst.absolutePath))
    }

    override fun delete(path: String, recursive: Boolean) {
        requireAccess()
        val f = jail.resolveMutable(path)
        val p = f.toPath()
        if (!exists(f)) throw VfsException(Rpc.STATUS_NOT_FOUND, "not found")
        val scanned = ArrayList<String>()
        io {
            if (Files.isDirectory(p, LinkOption.NOFOLLOW_LINKS)) {
                if (!recursive && Files.newDirectoryStream(p).use { it.iterator().hasNext() }) {
                    throw VfsException(Rpc.STATUS_CONFLICT, "directory not empty")
                }
                // walkFileTree never follows symlinks unless asked: a link is removed, not its target.
                Files.walkFileTree(p, object : SimpleFileVisitor<Path>() {
                    override fun visitFile(file: Path, attrs: BasicFileAttributes): FileVisitResult {
                        Files.delete(file)
                        if (scanned.size < MAX_SCAN_PATHS) scanned += file.toString()
                        return FileVisitResult.CONTINUE
                    }

                    override fun postVisitDirectory(dir: Path, exc: IOException?): FileVisitResult {
                        if (exc != null) throw exc
                        Files.delete(dir)
                        return FileVisitResult.CONTINUE
                    }
                })
                if (scanned.size >= MAX_SCAN_PATHS) scanned.clear()
                scanned += f.absolutePath
            } else {
                Files.delete(p)
                scanned += f.absolutePath
            }
        }
        platform.scan(scanned)
    }

    override fun storageSummary(): StorageSummary {
        val total = jail.root.totalSpace
        val free = jail.root.usableSpace
        return StorageSummary(total, (total - free).coerceAtLeast(0), free, platform.hasAllFilesAccess())
    }

    override fun mediaQuery(category: MediaCategory, search: String, offset: Long, limit: Long): MediaPage {
        requireAccess()
        val rows = platform.media.query(category, search, offset.coerceAtLeast(0), limit.coerceIn(1, VfsCodec.MAX_PAGE_LIMIT))
        val entries = rows.rows.mapNotNull { r ->
            val v = jail.virtualOf(File(r.absolutePath)) ?: return@mapNotNull null
            FileEntry(v, r.name, false, r.size, r.mtimeMs, r.mime)
        }
        return MediaPage(entries, rows.totalCount)
    }

    /**
     * Breadth-first walk below [root] for names containing [query], so shallow matches come first.
     * Runs on the session's single RPC worker, so it is bounded: [SEARCH_BUDGET_NS] of wall time,
     * [MAX_SEARCH_VISITS] entries, [limit] matches and [VfsCodec.MAX_PAGE_BYTES]; hitting any of
     * them returns what was found with `hasMore = true`. One `lstat` per entry; symlinks are never
     * followed; unreadable folders are skipped. Dot-files and dot-folders are skipped unless the
     * query itself starts with `.`; `Android/data` and `Android/obb` are not entered (apps cannot
     * read them on Android 11+). The query and names are never logged.
     */
    override fun search(root: String, query: String, limit: Long): ListPage {
        requireAccess()
        val needle = query.trim().lowercase()
        if (needle.isEmpty()) throw VfsException(Rpc.STATUS_BAD_REQUEST, "empty query")
        val start = existing(root)
        if (!start.isDirectory) throw VfsException(Rpc.STATUS_CONFLICT, "not a directory")
        val max = limit.coerceIn(1, VfsCodec.MAX_SEARCH_RESULTS).toInt()
        val showHidden = needle.startsWith(".")
        val deadline = clock() + SEARCH_BUDGET_NS
        val skipped = setOf(File(jail.root, "Android/data").toPath(), File(jail.root, "Android/obb").toPath())
        val out = ArrayList<FileEntry>()
        var bytes = 0
        var visited = 0
        val queue = ArrayDeque<Path>()
        queue.addLast(start.toPath())
        while (queue.isNotEmpty()) {
            val dir = queue.removeFirst()
            val children = try {
                Files.newDirectoryStream(dir).use { stream -> stream.mapNotNull { it.fileName?.toString() } }
            } catch (_: IOException) {
                continue
            } catch (_: RuntimeException) {
                continue // DirectoryIteratorException, SecurityException
            }.sortedWith(compareBy<String> { it.lowercase() }.thenBy { it })
            for (name in children) {
                visited++
                if (visited > MAX_SEARCH_VISITS || (visited % 64 == 0 && clock() - deadline > 0)) {
                    return ListPage(out, true)
                }
                if (!showHidden && name.startsWith(".")) continue
                val child = dir.resolve(name)
                val attrs = try {
                    Files.readAttributes(child, BasicFileAttributes::class.java, LinkOption.NOFOLLOW_LINKS)
                } catch (_: IOException) {
                    continue
                }
                if (attrs.isSymbolicLink || attrs.isOther) continue
                if (attrs.isDirectory && child !in skipped) queue.addLast(child)
                if (!name.lowercase().contains(needle)) continue
                val v = jail.virtualOf(child.toFile()) ?: continue
                val e = FileEntry(
                    path = v,
                    name = name,
                    isDir = attrs.isDirectory,
                    size = if (attrs.isDirectory) 0 else attrs.size(),
                    mtimeMs = attrs.lastModifiedTime().toMillis(),
                    mime = if (attrs.isDirectory) "" else platform.mimeOf(name),
                )
                val cost = 23 + Utf8.length(e.path) + Utf8.length(e.name) + e.mime.length
                if (out.size >= max || bytes + cost > VfsCodec.MAX_PAGE_BYTES) return ListPage(out, true)
                out += e
                bytes += cost
            }
        }
        return ListPage(out, false)
    }

    override fun mediaThumb(path: String, maxPx: Int): Thumbnail {
        requireAccess()
        val f = existing(path)
        if (!f.isFile) throw VfsException(Rpc.STATUS_NOT_FOUND, "not a file")
        val px = maxPx.coerceIn(16, VfsCodec.MAX_THUMB_PX)
        val jpeg = platform.media.thumbnail(f, platform.mimeOf(f.name), px)
            ?: throw VfsException(Rpc.STATUS_NOT_FOUND, "no thumbnail")
        if (jpeg.size > VfsCodec.MAX_THUMB_BYTES) throw VfsException(Rpc.STATUS_INTERNAL, "thumbnail too large")
        return Thumbnail("image/jpeg", jpeg)
    }

    companion object {
        private const val MAX_OPEN_WRITES = 16
        private const val MAX_SCAN_PATHS = 500
        private const val STALE_MS = 60 * 60 * 1000L
        /** Keeps one search from holding the RPC worker (uploads, thumbnails) for long. */
        private const val SEARCH_BUDGET_NS = 3_000_000_000L
        private const val MAX_SEARCH_VISITS = 250_000

        /** Backend for one session on the primary shared storage volume. */
        fun create(context: Context): AndroidVfsBackend {
            val app = context.applicationContext
            @Suppress("DEPRECATION") // the canonical root of primary shared storage
            val root = Environment.getExternalStorageDirectory()
            val staging = File(app.externalCacheDir ?: app.cacheDir, "conduit-staging")
            return AndroidVfsBackend(root, staging, AndroidPlatform(app))
        }

        /** The one All Files Access predicate the backend and the UI share (Task 15). */
        @SuppressLint("NewApi") // `allFilesAccess` asks each only where Android has it
        fun hasAllFilesAccess(context: Context): Boolean = allFilesAccess(
            Build.VERSION.SDK_INT,
            isExternalStorageManager = { Environment.isExternalStorageManager() },
            isExternalStorageLegacy = { Environment.isExternalStorageLegacy() },
            mayWrite = {
                ContextCompat.checkSelfPermission(context, Manifest.permission.WRITE_EXTERNAL_STORAGE) == PackageManager.PERMISSION_GRANTED
            },
        )

        /**
         * All Files Access came with Android 11. Before it the storage permission opens the same files; Android 10
         * can still keep an app in its own corner then, and says so.
         */
        fun allFilesAccess(
            sdkInt: Int,
            isExternalStorageManager: () -> Boolean,
            isExternalStorageLegacy: () -> Boolean,
            mayWrite: () -> Boolean,
        ): Boolean = when {
            sdkInt >= Build.VERSION_CODES.R -> isExternalStorageManager()
            sdkInt == Build.VERSION_CODES.Q -> mayWrite() && isExternalStorageLegacy()
            else -> mayWrite()
        }
    }
}

private class AndroidPlatform(private val context: Context) : VfsPlatform {
    override val media: MediaSource = MediaStoreBridge(context)

    override fun hasAllFilesAccess() = AndroidVfsBackend.hasAllFilesAccess(context)

    override fun mimeOf(name: String): String {
        val ext = name.substringAfterLast('.', "").lowercase()
        return MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext) ?: "application/octet-stream"
    }

    override fun scan(paths: List<String>) {
        if (paths.isNotEmpty()) MediaScannerConnection.scanFile(context, paths.toTypedArray(), null, null)
    }

    override fun errnoOf(e: Throwable): IoErrno? {
        var t: Throwable? = e
        var depth = 0
        while (t != null && depth < 8) {
            if (t is ErrnoException) {
                return when (t.errno) {
                    OsConstants.ENOSPC -> IoErrno.NoSpace
                    OsConstants.EDQUOT -> IoErrno.Quota
                    OsConstants.EACCES -> IoErrno.Access
                    OsConstants.EPERM -> IoErrno.Perm
                    OsConstants.EROFS -> IoErrno.ReadOnly
                    OsConstants.ENOENT -> IoErrno.NotFound
                    OsConstants.ENAMETOOLONG -> IoErrno.NameTooLong
                    OsConstants.EXDEV -> IoErrno.CrossDevice
                    else -> IoErrno.Other
                }
            }
            t = t.cause
            depth++
        }
        return null
    }
}

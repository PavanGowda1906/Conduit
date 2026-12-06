package com.conduit.companion

import java.nio.ByteBuffer

/** Paths are virtual: `/` is the shared storage root (`/storage/emulated/0`). */
data class FileEntry(
    val path: String,
    val name: String,
    val isDir: Boolean,
    val size: Long,
    val mtimeMs: Long,
    val mime: String,
)

data class StorageSummary(val totalBytes: Long, val usedBytes: Long, val freeBytes: Long, val allFilesAccess: Boolean)

enum class MediaCategory(val code: Int) {
    Recent(0), Images(1), Videos(2), Audio(3), Documents(4), WhatsApp(5), Downloads(6);

    companion object {
        fun fromCode(code: Int): MediaCategory =
            entries.firstOrNull { it.code == code } ?: throw ProtocolException("unknown media category")
    }
}

class ListPage(val entries: List<FileEntry>, val hasMore: Boolean)

/** [data] is exactly the bytes read; it is written to the socket without further copies. */
class ReadChunk(val totalSize: Long, val eof: Boolean, val data: ByteArray)

class MediaPage(val entries: List<FileEntry>, val totalCount: Int)

class Thumbnail(val mime: String, val data: ByteArray)

/** A failed file operation; [status] is an `Rpc.STATUS_*` code. */
class VfsException(val status: Int, message: String) : RuntimeException(message)

interface VfsBackend : AutoCloseable {
    fun list(path: String, offset: Long, limit: Long): ListPage
    fun stat(path: String): FileEntry
    fun read(path: String, offset: Long, length: Int): ReadChunk
    fun writeOpen(path: String, expectedSize: Long, overwrite: Boolean): Long
    fun writeChunk(writeId: Long, offset: Long, data: ByteBuffer)
    fun writeCommit(writeId: Long): FileEntry
    fun writeAbort(writeId: Long)
    fun mkdir(path: String)
    fun rename(from: String, to: String, overwrite: Boolean)
    fun delete(path: String, recursive: Boolean)
    fun storageSummary(): StorageSummary
    fun mediaQuery(category: MediaCategory, search: String, offset: Long, limit: Long): MediaPage
    fun mediaThumb(path: String, maxPx: Int): Thumbnail

    /**
     * Entries below [root] whose name contains [query] (case-insensitive), shallower folders
     * first, at most [limit]. `hasMore` means the walk stopped early (cap or time budget).
     */
    fun search(root: String, query: String, limit: Long): ListPage

    /** Aborts every staged write (session ended). Idempotent. */
    override fun close()

    /** No file access configured (tests, or before the service wires a backend). */
    object Unavailable : VfsBackend {
        private fun no(): Nothing = throw VfsException(Rpc.STATUS_UNAVAILABLE, "file system unavailable")
        override fun list(path: String, offset: Long, limit: Long) = no()
        override fun stat(path: String) = no()
        override fun read(path: String, offset: Long, length: Int) = no()
        override fun writeOpen(path: String, expectedSize: Long, overwrite: Boolean) = no()
        override fun writeChunk(writeId: Long, offset: Long, data: ByteBuffer) = no()
        override fun writeCommit(writeId: Long) = no()
        override fun writeAbort(writeId: Long) = no()
        override fun mkdir(path: String) = no()
        override fun rename(from: String, to: String, overwrite: Boolean) = no()
        override fun delete(path: String, recursive: Boolean) = no()
        override fun storageSummary() = no()
        override fun mediaQuery(category: MediaCategory, search: String, offset: Long, limit: Long) = no()
        override fun mediaThumb(path: String, maxPx: Int) = no()
        override fun search(root: String, query: String, limit: Long) = no()
        override fun close() = Unit
    }
}

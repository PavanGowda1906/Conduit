package com.conduit.companion

import java.nio.ByteBuffer

/** `vfs.*` / `media.*` payload codecs, byte-compatible with Rust `conduit-protocol::vfs`. */
object VfsCodec {
    const val METHOD_LIST = "vfs.list"
    const val METHOD_STAT = "vfs.stat"
    const val METHOD_READ = "vfs.read"
    const val METHOD_WRITE_OPEN = "vfs.write_open"
    const val METHOD_WRITE_CHUNK = "vfs.write_chunk"
    const val METHOD_WRITE_COMMIT = "vfs.write_commit"
    const val METHOD_WRITE_ABORT = "vfs.write_abort"
    const val METHOD_MKDIR = "vfs.mkdir"
    const val METHOD_RENAME = "vfs.rename"
    const val METHOD_DELETE = "vfs.delete"
    const val METHOD_STORAGE_SUMMARY = "vfs.storage_summary"
    const val METHOD_MEDIA_QUERY = "media.query"
    const val METHOD_MEDIA_THUMB = "media.thumb"
    const val METHOD_SEARCH = "vfs.search"

    const val MAX_PATH_LEN = 4096
    const val MAX_FILE_NAME_LEN = 1024
    const val MAX_MIME_LEN = 255
    const val MAX_SEARCH_LEN = 256
    const val MAX_CHUNK = 256 * 1024
    const val MAX_PAGE_LIMIT = 1000L
    const val MAX_SEARCH_RESULTS = 500L
    const val MAX_THUMB_PX = 256
    const val MAX_THUMB_BYTES = 64 * 1024

    /** Keeps a listing page well under the frame cap even with very long names. */
    const val MAX_PAGE_BYTES = 1024 * 1024

    fun writeEntry(w: WireWriter, e: FileEntry) {
        w.string(e.path, MAX_PATH_LEN)
            .string(e.name, MAX_FILE_NAME_LEN)
            .bool(e.isDir)
            .u64(e.size)
            .i64(e.mtimeMs)
            .string(e.mime, MAX_MIME_LEN)
    }

    fun encodeEntry(e: FileEntry): ByteArray = WireWriter().also { writeEntry(it, e) }.bytes()

    fun readEntry(r: WireReader): FileEntry {
        val e = FileEntry(r.string(MAX_PATH_LEN), r.string(MAX_FILE_NAME_LEN), r.bool(), r.u64(), r.u64(), r.string(MAX_MIME_LEN))
        if (!e.path.startsWith("/")) throw ProtocolException("entry path must be absolute")
        return e
    }

    private fun writeEntries(w: WireWriter, entries: List<FileEntry>) {
        if (entries.size > MAX_PAGE_LIMIT) throw ProtocolException("too many entries")
        w.u32(entries.size.toLong())
        entries.forEach { writeEntry(w, it) }
    }

    fun encodeListPage(p: ListPage): ByteArray = WireWriter(4096).also { writeEntries(it, p.entries); it.bool(p.hasMore) }.bytes()

    fun encodeMediaPage(p: MediaPage): ByteArray =
        WireWriter(4096).also { it.u32(p.totalCount.toLong()); writeEntries(it, p.entries) }.bytes()

    fun encodeStorage(s: StorageSummary): ByteArray =
        WireWriter(25).u64(s.totalBytes).u64(s.usedBytes).u64(s.freeBytes).bool(s.allFilesAccess).bytes()

    /** Header of a `vfs.read` response; the data bytes follow as a separate write. */
    fun encodeReadHeader(c: ReadChunk): ByteArray {
        if (c.data.size > MAX_CHUNK) throw ProtocolException("chunk too large")
        return WireWriter(13).u64(c.totalSize).bool(c.eof).u32(c.data.size.toLong()).bytes()
    }

    fun encodeThumbnail(t: Thumbnail): ByteArray = WireWriter(t.data.size + 32).string(t.mime, MAX_MIME_LEN).blob(t.data, MAX_THUMB_BYTES).bytes()

    fun encodeWriteId(id: Long): ByteArray = WireWriter(4).u32(id).bytes()

    // ---- requests

    private fun WireReader.path(): String {
        val p = string(MAX_PATH_LEN)
        if (!p.startsWith("/")) throw ProtocolException("path must be absolute")
        return p
    }

    private inline fun <T> parse(body: ByteArray, block: WireReader.() -> T): T {
        val r = WireReader(body)
        val v = r.block()
        r.finish()
        return v
    }

    fun decodePath(body: ByteArray): String = parse(body) { path() }

    class ListReq(val path: String, val offset: Long, val limit: Long)
    fun decodeList(body: ByteArray) = parse(body) { ListReq(path(), u32(), u32()) }

    class ReadReq(val path: String, val offset: Long, val length: Int)
    fun decodeRead(body: ByteArray) = parse(body) {
        val p = path()
        val off = u64()
        val len = u32()
        if (len > MAX_CHUNK) throw ProtocolException("read length over chunk cap")
        if (off < 0) throw ProtocolException("offset out of range")
        ReadReq(p, off, len.toInt())
    }

    class WriteOpenReq(val path: String, val expectedSize: Long, val overwrite: Boolean)
    fun decodeWriteOpen(body: ByteArray) = parse(body) {
        val r = WriteOpenReq(path(), u64(), bool())
        if (r.expectedSize < 0) throw ProtocolException("size out of range")
        r
    }

    class WriteChunkReq(val writeId: Long, val offset: Long, val data: ByteBuffer)
    fun decodeWriteChunk(body: ByteArray) = parse(body) {
        val r = WriteChunkReq(u32(), u64(), blob(MAX_CHUNK))
        if (r.offset < 0) throw ProtocolException("offset out of range")
        r
    }

    fun decodeWriteId(body: ByteArray): Long = parse(body) { u32() }

    class RenameReq(val from: String, val to: String, val overwrite: Boolean)
    fun decodeRename(body: ByteArray) = parse(body) { RenameReq(path(), path(), bool()) }

    class DeleteReq(val path: String, val recursive: Boolean)
    fun decodeDelete(body: ByteArray) = parse(body) { DeleteReq(path(), bool()) }

    class MediaQueryReq(val category: MediaCategory, val search: String, val offset: Long, val limit: Long)
    fun decodeMediaQuery(body: ByteArray) = parse(body) {
        MediaQueryReq(MediaCategory.fromCode(u8()), string(MAX_SEARCH_LEN), u32(), u32())
    }

    class SearchReq(val root: String, val query: String, val limit: Long)
    fun decodeSearch(body: ByteArray) = parse(body) {
        val r = SearchReq(path(), string(MAX_SEARCH_LEN), u32())
        if (r.query.isBlank()) throw ProtocolException("empty search query")
        r
    }

    class ThumbReq(val path: String, val maxPx: Int)
    fun decodeThumb(body: ByteArray) = parse(body) { ThumbReq(path(), u16()) }
}

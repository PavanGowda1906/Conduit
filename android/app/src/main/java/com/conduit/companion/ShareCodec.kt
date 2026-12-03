package com.conduit.companion

import java.util.Locale

/*
 * Wireless handoff wire codec, byte-compatible with Rust `conduit-protocol::share`.
 *
 * PUSH handoff.share: share_id u64 | kind u8 | body (1 Url str, 2 Text blob, 3 Files, 4 Clipboard blob)
 * handoff.read_shared    share_id u64 | index u16 | offset u64 | length u32 -> raw bytes
 * handoff.release_shared share_id u64
 * handoff.open_url       url str (http/https only)
 * handoff.open_file      vfs_path str (below /Download/Conduit/)
 *
 * URLs, text, clipboard text and file names are private: toString only carries lengths.
 */

data class SharedFileMeta(val name: String, val mime: String, val sizeBytes: Long) {
    override fun toString(): String = "SharedFileMeta(size=$sizeBytes)"
}

sealed class ShareContent {
    data class Url(val url: String) : ShareContent() {
        override fun toString(): String = "Url(len=${url.length})"
    }

    data class Text(val text: String) : ShareContent() {
        override fun toString(): String = "Text(len=${text.length})"
    }

    data class Files(val files: List<SharedFileMeta>) : ShareContent() {
        override fun toString(): String = "Files(count=${files.size})"
    }

    data class Clipboard(val text: String) : ShareContent() {
        override fun toString(): String = "Clipboard(len=${text.length})"
    }
}

data class ShareEvent(val shareId: Long, val content: ShareContent)

data class ReadSharedRequest(val shareId: Long, val index: Int, val offset: Long, val length: Int)

object ShareCodec {
    const val TOPIC_SHARE = "handoff.share"
    const val METHOD_READ_SHARED = "handoff.read_shared"
    const val METHOD_RELEASE_SHARED = "handoff.release_shared"
    const val METHOD_OPEN_URL = "handoff.open_url"
    const val METHOD_OPEN_FILE = "handoff.open_file"

    const val MAX_URL_LEN = 2048
    const val MAX_TEXT_BYTES = 64 * 1024
    const val MAX_FILES = 32
    const val MAX_NAME_LEN = 255
    const val MAX_MIME_LEN = 127
    const val MAX_FILE_BYTES = 4L * 1024 * 1024 * 1024
    const val MAX_READ_CHUNK = 4 * 1024 * 1024
    const val MAX_OPEN_FILE_PATH_LEN = 4096
    const val OPEN_FILE_ROOT = "/Download/Conduit/"

    private const val KIND_URL = 1
    private const val KIND_TEXT = 2
    private const val KIND_FILES = 3
    private const val KIND_CLIPBOARD = 4

    /** `http`/`https` only (case-insensitive), non-empty host, no whitespace/control characters. */
    fun isAllowedShareUrl(url: String): Boolean {
        if (url.isEmpty() || Utf8.length(url) > MAX_URL_LEN) return false
        if (url.any { it.isWhitespace() || Character.isISOControl(it) }) return false
        val lower = url.lowercase(Locale.ROOT)
        val rest = when {
            lower.startsWith("https://") -> lower.substring(8)
            lower.startsWith("http://") -> lower.substring(7)
            else -> return false
        }
        val authority = rest.split('/', '?', '#', limit = 2).first()
        val host = authority.substringAfterLast('@')
        return host.isNotEmpty() && !host.startsWith(":")
    }

    /** A shared file name must be one safe path component. */
    fun isSafeShareName(name: String): Boolean =
        name.isNotEmpty() && Utf8.length(name) <= MAX_NAME_LEN && name != "." && name != ".." &&
            name.none { it == '/' || it == '\\' || Character.isISOControl(it) }

    fun isOpenFilePath(path: String): Boolean {
        if (Utf8.length(path) > MAX_OPEN_FILE_PATH_LEN || path.indexOf('\u0000') >= 0) return false
        if (!path.startsWith(OPEN_FILE_ROOT)) return false
        val rest = path.substring(OPEN_FILE_ROOT.length)
        return rest.isNotEmpty() && !rest.endsWith("/") &&
            rest.split('/').none { it.isEmpty() || it == "." || it == ".." || it.contains('\\') }
    }

    fun encodeEvent(event: ShareEvent): ByteArray {
        if (event.shareId == 0L) throw ProtocolException("empty share id")
        val w = WireWriter(64).apply { u64(event.shareId) }
        when (val c = event.content) {
            is ShareContent.Url -> {
                if (!isAllowedShareUrl(c.url)) throw ProtocolException("url scheme not allowed")
                w.u8(KIND_URL).string(c.url, MAX_URL_LEN)
            }
            is ShareContent.Text -> w.u8(KIND_TEXT).blob(requireText(c.text), MAX_TEXT_BYTES)
            is ShareContent.Clipboard -> w.u8(KIND_CLIPBOARD).blob(requireText(c.text), MAX_TEXT_BYTES)
            is ShareContent.Files -> {
                if (c.files.isEmpty() || c.files.size > MAX_FILES) throw ProtocolException("share file count out of range")
                w.u8(KIND_FILES).u16(c.files.size)
                for (f in c.files) {
                    validate(f)
                    w.string(f.name, MAX_NAME_LEN).string(f.mime, MAX_MIME_LEN).u64(f.sizeBytes)
                }
            }
        }
        return w.bytes()
    }

    fun decodeEvent(body: ByteArray): ShareEvent {
        val r = WireReader(body)
        val id = r.u64()
        if (id == 0L) throw ProtocolException("empty share id")
        val content = when (r.u8()) {
            KIND_URL -> r.string(MAX_URL_LEN).also {
                if (!isAllowedShareUrl(it)) throw ProtocolException("url scheme not allowed")
            }.let { ShareContent.Url(it) }
            KIND_TEXT -> ShareContent.Text(readText(r))
            KIND_CLIPBOARD -> ShareContent.Clipboard(readText(r))
            KIND_FILES -> {
                val count = r.u16()
                if (count == 0 || count > MAX_FILES) throw ProtocolException("share file count out of range")
                ShareContent.Files(
                    List(count) {
                        SharedFileMeta(r.string(MAX_NAME_LEN), r.string(MAX_MIME_LEN), r.u64()).also(::validate)
                    },
                )
            }
            else -> throw ProtocolException("unknown share kind")
        }
        r.finish()
        return ShareEvent(id, content)
    }

    fun decodeReadShared(body: ByteArray): ReadSharedRequest {
        val r = WireReader(body)
        val req = ReadSharedRequest(r.u64(), r.u16(), r.u64(), r.u32().let { if (it > Int.MAX_VALUE) -1 else it.toInt() })
        r.finish()
        if (req.shareId == 0L || req.length <= 0 || req.length > MAX_READ_CHUNK || req.offset < 0) {
            throw ProtocolException("invalid read_shared request")
        }
        return req
    }

    fun decodeReleaseShared(body: ByteArray): Long {
        val r = WireReader(body)
        val id = r.u64()
        r.finish()
        if (id == 0L) throw ProtocolException("empty share id")
        return id
    }

    fun decodeOpenUrl(body: ByteArray): String {
        val r = WireReader(body)
        val url = r.string(MAX_URL_LEN)
        r.finish()
        if (!isAllowedShareUrl(url)) throw ProtocolException("url scheme not allowed")
        return url
    }

    fun decodeOpenFile(body: ByteArray): String {
        val r = WireReader(body)
        val path = r.string(MAX_OPEN_FILE_PATH_LEN)
        r.finish()
        if (!isOpenFilePath(path)) throw ProtocolException("open_file path outside the Conduit download folder")
        return path
    }

    private fun requireText(text: String): ByteArray {
        if (text.isEmpty()) throw ProtocolException("empty share text")
        return text.toByteArray(Charsets.UTF_8)
    }

    private fun readText(r: WireReader): String {
        val buf = r.blob(MAX_TEXT_BYTES)
        val bytes = ByteArray(buf.remaining()).also { buf.get(it) }
        if (bytes.isEmpty()) throw ProtocolException("empty share text")
        return try {
            Charsets.UTF_8.newDecoder().decode(java.nio.ByteBuffer.wrap(bytes)).toString()
        } catch (_: java.nio.charset.CharacterCodingException) {
            throw ProtocolException("invalid utf-8")
        }
    }

    private fun validate(f: SharedFileMeta) {
        if (!isSafeShareName(f.name)) throw ProtocolException("invalid shared file name")
        if (f.mime.any { Character.isISOControl(it) }) throw ProtocolException("invalid shared file mime")
        if (f.sizeBytes < 0 || f.sizeBytes > MAX_FILE_BYTES) throw ProtocolException("shared file too large")
    }
}

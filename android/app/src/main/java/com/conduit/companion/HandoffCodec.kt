package com.conduit.companion

import java.nio.ByteBuffer
import java.util.Locale

/*
 * `handoff.screenshot` wire codec, byte-compatible with Rust `conduit-protocol::handoff`.
 *
 * Layout (little-endian): media_id u64 | vfs_path str | name str | mime str | size_bytes u64 |
 * width u32 | height u32 | taken_ms i64 | preview_jpeg blob (<= 64 KiB, JPEG magic checked).
 *
 * A screenshot can contain private content: toString only carries lengths, never the path, file
 * name or image bytes.
 */

data class ScreenshotEvent(
    val mediaId: Long,
    val vfsPath: String,
    val name: String,
    val mime: String,
    val sizeBytes: Long,
    val width: Int,
    val height: Int,
    val takenMs: Long,
    val previewJpeg: ByteArray,
) {
    override fun equals(other: Any?): Boolean =
        other is ScreenshotEvent &&
            mediaId == other.mediaId &&
            vfsPath == other.vfsPath &&
            name == other.name &&
            mime == other.mime &&
            sizeBytes == other.sizeBytes &&
            width == other.width &&
            height == other.height &&
            takenMs == other.takenMs &&
            previewJpeg.contentEquals(other.previewJpeg)

    override fun hashCode(): Int {
        var h = mediaId.hashCode()
        h = 31 * h + vfsPath.hashCode()
        h = 31 * h + name.hashCode()
        h = 31 * h + mime.hashCode()
        h = 31 * h + sizeBytes.hashCode()
        h = 31 * h + width
        h = 31 * h + height
        h = 31 * h + takenMs.hashCode()
        h = 31 * h + previewJpeg.contentHashCode()
        return h
    }

    override fun toString(): String =
        "ScreenshotEvent(mediaId=$mediaId, width=$width, height=$height, size=$sizeBytes, preview=${previewJpeg.size})"
}

object HandoffCodec {
    const val METHOD_SET_SCREENSHOT_WATCH = "handoff.set_screenshot_watch"
    const val TOPIC_SCREENSHOT = "handoff.screenshot"

    const val MAX_PATH_LEN = 4096
    const val MAX_NAME_LEN = 1024
    const val MAX_MIME_LEN = 255
    const val MAX_PREVIEW_JPEG_BYTES = 64 * 1024
    const val PREVIEW_MAX_EDGE = 360

    fun isJpeg(bytes: ByteArray): Boolean =
        bytes.size >= 3 && bytes[0] == 0xFF.toByte() && bytes[1] == 0xD8.toByte() && bytes[2] == 0xFF.toByte()

    /**
     * Whether a lowercase folder right below `/DCIM` or `/Pictures` holds photos or screenshots. Makers name them
     * differently: `Camera`, `Screenshots`, `Screenshot`, Sony's `100ANDRO` or HTC's `100MEDIA` (the camera standard
     * DCF: three digits and five characters, only in `/DCIM`) and `OpenCamera`, which many people put on phones without
     * Google. The computers check with the same rule (`is_capture_folder` in `handoff.rs`).
     */
    private fun isCaptureFolder(top: String, folder: String): Boolean = when (top) {
        "dcim" -> folder == "camera" || folder == "opencamera" || DCF.matches(folder) || folder.startsWith("screenshot")
        "pictures" -> folder == "camera" || folder.startsWith("screenshot")
        else -> false
    }

    private val DCF = Regex("[0-9]{3}[a-z0-9_]{5}")

    /** Case-insensitive check for a canonical virtual path under a capture folder. */
    fun isHandoffImagePath(path: String): Boolean {
        if (!path.startsWith("/") || Utf8.length(path) > MAX_PATH_LEN || path.indexOf('\u0000') >= 0) return false
        val lower = path.lowercase(Locale.ROOT)
        val parts = lower.substring(1).split('/', limit = 3)
        if (parts.size < 3 || !isCaptureFolder(parts[0], parts[1])) return false
        val rest = parts[2]
        if (rest.isEmpty() || rest.endsWith("/")) return false
        return rest.split('/').none { it.isEmpty() || it == "." || it == ".." }
    }

    fun encodeEvent(event: ScreenshotEvent): ByteArray {
        validate(event)
        return WireWriter(96 + event.vfsPath.length + event.name.length + event.previewJpeg.size).apply {
            u64(event.mediaId)
            string(event.vfsPath, MAX_PATH_LEN)
            string(event.name, MAX_NAME_LEN)
            string(event.mime, MAX_MIME_LEN)
            u64(event.sizeBytes)
            u32(event.width.toLong())
            u32(event.height.toLong())
            i64(event.takenMs)
            blob(event.previewJpeg, MAX_PREVIEW_JPEG_BYTES)
        }.bytes()
    }

    fun decodeEvent(body: ByteArray): ScreenshotEvent {
        val r = WireReader(body)
        val event = ScreenshotEvent(
            mediaId = r.u64(),
            vfsPath = r.string(MAX_PATH_LEN),
            name = r.string(MAX_NAME_LEN),
            mime = r.string(MAX_MIME_LEN),
            sizeBytes = r.u64(),
            width = r.u32().toInt(),
            height = r.u32().toInt(),
            takenMs = r.u64(),
            previewJpeg = r.blob(MAX_PREVIEW_JPEG_BYTES).toByteArray(),
        )
        r.finish()
        validate(event)
        return event
    }

    fun decodeWatchRequest(body: ByteArray): Boolean {
        val r = WireReader(body)
        val enabled = r.bool()
        r.finish()
        return enabled
    }

    private fun validate(event: ScreenshotEvent) {
        if (event.mediaId <= 0) throw ProtocolException("empty screenshot media id")
        if (!isHandoffImagePath(event.vfsPath)) throw ProtocolException("image path outside the capture folders")
        if (event.name.isEmpty() || Utf8.length(event.name) > MAX_NAME_LEN) {
            throw ProtocolException("invalid screenshot name")
        }
        if (event.name == "." || event.name == ".." || event.name.any { it == '/' || it == '\\' || it == '\u0000' }) {
            throw ProtocolException("invalid screenshot name")
        }
        if (event.mime != "image/png" && event.mime != "image/jpeg") {
            throw ProtocolException("invalid screenshot mime")
        }
        if (event.sizeBytes <= 0 || event.width <= 0 || event.height <= 0) {
            throw ProtocolException("invalid screenshot dimensions")
        }
        if (event.takenMs <= 0) throw ProtocolException("invalid screenshot timestamp")
        if (event.previewJpeg.isEmpty() || event.previewJpeg.size > MAX_PREVIEW_JPEG_BYTES) {
            throw ProtocolException("preview size out of range")
        }
        if (!isJpeg(event.previewJpeg)) throw ProtocolException("preview is not a JPEG")
    }

    private fun ByteBuffer.toByteArray(): ByteArray = ByteArray(remaining()).also { duplicate().get(it) }
}

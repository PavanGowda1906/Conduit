package com.conduit.companion

import java.nio.ByteBuffer
import java.nio.ByteOrder

/*
 * Wireless camera / mirror wire codec, byte-compatible with Rust `conduit-protocol::media`.
 *
 * MEDIA frame payload: stream_id u32 | flags u8 | pts_us u64 | width u16 | height u16 |
 * rotation u16 | Annex-B H.264 access unit. flags: bit0 CONFIG (SPS/PPS), bit1 KEY (IDR),
 * bit2 END_OF_STREAM.
 *
 * Video bytes are private and never logged.
 */

enum class MediaKind(val code: Int) { Camera(1), Mirror(2) }

enum class MediaPhase(val code: Int) { Starting(1), AwaitingConsent(2), Streaming(3), Stopped(4) }

enum class StopReason(val code: Int) {
    None(0), StoppedByMac(1), StoppedOnPhone(2), ConsentDenied(3), PermissionMissing(4),
    EncoderFailed(5), CaptureFailed(6), Replaced(7), Disconnected(8), Busy(9),
}

enum class CameraLens(val code: Int) {
    Back(0), Front(1);

    companion object {
        fun fromCode(c: Int): CameraLens = entries.firstOrNull { it.code == c } ?: throw ProtocolException("invalid camera lens")
    }
}

enum class InputKind(val code: Int) {
    Tap(1), LongPress(2), Swipe(3), Back(4), Home(5), Recents(6);

    companion object {
        fun fromCode(c: Int): InputKind = entries.firstOrNull { it.code == c } ?: throw ProtocolException("invalid input kind")
    }
}

enum class TouchAction(val code: Int) {
    Down(1), Move(2), Up(3), Cancel(4);

    companion object {
        fun fromCode(c: Int): TouchAction = entries.firstOrNull { it.code == c } ?: throw ProtocolException("invalid touch action")
    }
}

/** One live pointer point, normalized to 0..65535; [dtMs] is the time since the previous point. */
data class TouchPoint(val x: Int, val y: Int, val dtMs: Int)

/** `media.touch`: Down and Up carry one point, Move 1..[MediaWire.MAX_TOUCH_POINTS], Cancel none. */
data class TouchEvent(val action: TouchAction, val points: List<TouchPoint>)

/** `media.scroll`: a wheel step at a normalized point; [dx]/[dy] move the content (32767 = one screen). */
data class ScrollEvent(val x: Int, val y: Int, val dx: Int, val dy: Int)

/** `media.key`: an Android keycode and `META_*_ON` bits; the phone sends down then up. */
data class KeyPress(val keycode: Int, val meta: Int)

enum class EditAction(val code: Int) {
    SelectAll(1), Cut(2), Copy(3), Paste(4);

    companion object {
        fun fromCode(c: Int): EditAction = entries.firstOrNull { it.code == c } ?: throw ProtocolException("invalid edit action")
    }
}

data class CameraConfig(
    val lens: CameraLens,
    val maxEdge: Int,
    val fps: Int,
    val bitrateBps: Int,
    val zoomX100: Int,
    val torch: Boolean,
    /** [MediaWire.ROTATION_FOLLOW_GRAVITY] or 0 / 90 / 180 / 270. */
    val rotationLock: Int,
)

data class CameraUpdate(
    val lens: CameraLens,
    val zoomX100: Int,
    val torch: Boolean,
    val bitrateBps: Int,
    val rotationLock: Int,
)

data class MirrorConfig(val maxEdge: Int, val fps: Int, val bitrateBps: Int)

/** Normalized 0..65535 coordinates across the phone screen. */
data class InputEvent(val kind: InputKind, val x0: Int, val y0: Int, val x1: Int, val y1: Int, val durationMs: Int)

data class StreamState(
    val streamId: Int,
    val kind: MediaKind,
    val phase: MediaPhase,
    val reason: StopReason = StopReason.None,
    val inputAvailable: Boolean = false,
    val torchAvailable: Boolean = false,
    val maxZoomX100: Int = 100,
    val lens: CameraLens = CameraLens.Back,
    /** Mirror only: the phone shows its lock screen, which Android hides from capture (black). */
    val phoneLocked: Boolean = false,
)

object MediaWire {
    const val METHOD_CAMERA_START = "media.camera_start"
    const val METHOD_CAMERA_UPDATE = "media.camera_update"
    const val METHOD_CAMERA_STOP = "media.camera_stop"
    const val METHOD_MIRROR_START = "media.mirror_start"
    const val METHOD_MIRROR_STOP = "media.mirror_stop"
    const val METHOD_INPUT = "media.input"
    const val METHOD_TOUCH = "media.touch"
    const val METHOD_SCROLL = "media.scroll"
    const val METHOD_KEY = "media.key"
    const val METHOD_TEXT = "media.text"
    const val METHOD_EDIT = "media.edit"
    const val METHOD_REQUEST_KEYFRAME = "media.request_keyframe"
    /** The phone's monotonic clock in µs, the video timestamps' time base (Rust `METHOD_MEDIA_CLOCK`). */
    const val METHOD_CLOCK = "media.clock"
    const val TOPIC_STATE = "media.state"

    const val HEADER_LEN = 19
    const val MAX_AU_BYTES = 4 * 1024 * 1024
    const val FLAG_CONFIG = 0b001
    const val FLAG_KEY = 0b010
    const val FLAG_EOS = 0b100
    const val ROTATION_FOLLOW_GRAVITY = 0xFFFF
    const val MIN_MAX_EDGE = 320
    const val MAX_MAX_EDGE = 2560
    const val MAX_FPS = 60
    const val MIN_BITRATE = 250_000
    const val MAX_BITRATE = 20_000_000
    const val MIN_ZOOM_X100 = 100
    const val MAX_ZOOM_X100 = 10_000
    const val MAX_GESTURE_MS = 10_000
    const val MAX_TOUCH_POINTS = 32
    const val SCROLL_FULL_SCREEN = 32_767
    const val MAX_TEXT_INPUT_BYTES = 1024
    const val MAX_KEYCODE = 400
    /** `KeyEvent.META_SHIFT_ON | META_ALT_ON | META_CTRL_ON | META_META_ON`. */
    const val KEY_META_ALLOWED = 0x1 or 0x2 or 0x1000 or 0x10000

    private fun validRotation(r: Int) = r == 0 || r == 90 || r == 180 || r == 270

    /** The 19-byte header written before the access unit (sent as a separate AEAD part). */
    fun header(streamId: Int, flags: Int, ptsUs: Long, width: Int, height: Int, rotation: Int, dataLen: Int): ByteArray {
        if (streamId == 0) throw ProtocolException("empty media stream id")
        if (flags and FLAG_CONFIG.or(FLAG_KEY).or(FLAG_EOS).inv() != 0) throw ProtocolException("unknown media flags")
        if (!validRotation(rotation)) throw ProtocolException("invalid media rotation")
        if (dataLen > MAX_AU_BYTES) throw ProtocolException("access unit too large")
        if (flags and FLAG_EOS == 0 && (width !in 1..0xFFFF || height !in 1..0xFFFF)) {
            throw ProtocolException("invalid media dimensions")
        }
        return ByteBuffer.allocate(HEADER_LEN).order(ByteOrder.LITTLE_ENDIAN)
            .putInt(streamId)
            .put(flags.toByte())
            .putLong(ptsUs)
            .putShort(width.toShort())
            .putShort(height.toShort())
            .putShort(rotation.toShort())
            .array()
    }

    private fun checkEncoder(maxEdge: Int?, fps: Int?, bitrate: Int) {
        if (maxEdge != null && maxEdge !in MIN_MAX_EDGE..MAX_MAX_EDGE) throw ProtocolException("max_edge out of range")
        if (fps != null && fps !in 1..MAX_FPS) throw ProtocolException("fps out of range")
        if (bitrate !in MIN_BITRATE..MAX_BITRATE) throw ProtocolException("bitrate out of range")
    }

    private fun checkCamera(zoom: Int, rotationLock: Int) {
        if (zoom !in MIN_ZOOM_X100..MAX_ZOOM_X100) throw ProtocolException("zoom out of range")
        if (rotationLock != ROTATION_FOLLOW_GRAVITY && !validRotation(rotationLock)) {
            throw ProtocolException("invalid rotation lock")
        }
    }

    private fun bitrate(r: WireReader): Int {
        val v = r.u32()
        if (v > Int.MAX_VALUE) throw ProtocolException("bitrate out of range")
        return v.toInt()
    }

    fun decodeCameraConfig(body: ByteArray): CameraConfig {
        val r = WireReader(body)
        val c = CameraConfig(
            lens = CameraLens.fromCode(r.u8()),
            maxEdge = r.u16(),
            fps = r.u8(),
            bitrateBps = bitrate(r),
            zoomX100 = r.u16(),
            torch = r.bool(),
            rotationLock = r.u16(),
        )
        r.finish()
        checkEncoder(c.maxEdge, c.fps, c.bitrateBps)
        checkCamera(c.zoomX100, c.rotationLock)
        return c
    }

    fun decodeCameraUpdate(body: ByteArray): CameraUpdate {
        val r = WireReader(body)
        val u = CameraUpdate(
            lens = CameraLens.fromCode(r.u8()),
            zoomX100 = r.u16(),
            torch = r.bool(),
            bitrateBps = bitrate(r),
            rotationLock = r.u16(),
        )
        r.finish()
        checkEncoder(null, null, u.bitrateBps)
        checkCamera(u.zoomX100, u.rotationLock)
        return u
    }

    fun decodeMirrorConfig(body: ByteArray): MirrorConfig {
        val r = WireReader(body)
        val c = MirrorConfig(maxEdge = r.u16(), fps = r.u8(), bitrateBps = bitrate(r))
        r.finish()
        checkEncoder(c.maxEdge, c.fps, c.bitrateBps)
        return c
    }

    fun decodeInput(body: ByteArray): InputEvent {
        val r = WireReader(body)
        val e = InputEvent(InputKind.fromCode(r.u8()), r.u16(), r.u16(), r.u16(), r.u16(), r.u16())
        r.finish()
        if (e.durationMs > MAX_GESTURE_MS) throw ProtocolException("gesture too long")
        return e
    }

    fun decodeTouch(body: ByteArray): TouchEvent {
        val r = WireReader(body)
        val action = TouchAction.fromCode(r.u8())
        if (r.u8() != 0) throw ProtocolException("unsupported pointer id")
        val count = r.u8()
        if (count > MAX_TOUCH_POINTS) throw ProtocolException("too many touch points")
        val points = List(count) { TouchPoint(r.u16(), r.u16(), r.u16()) }
        r.finish()
        val ok = when (action) {
            TouchAction.Down, TouchAction.Up -> count == 1
            TouchAction.Move -> count >= 1
            TouchAction.Cancel -> count == 0
        }
        if (!ok) throw ProtocolException("wrong touch point count")
        if (points.any { it.dtMs > MAX_GESTURE_MS }) throw ProtocolException("touch step too long")
        return TouchEvent(action, points)
    }

    fun decodeScroll(body: ByteArray): ScrollEvent {
        val r = WireReader(body)
        val e = ScrollEvent(r.u16(), r.u16(), r.i16(), r.i16())
        r.finish()
        return e
    }

    fun decodeKey(body: ByteArray): KeyPress {
        val r = WireReader(body)
        val k = KeyPress(r.u16(), r.u32().toInt())
        r.finish()
        if (k.keycode !in 1..MAX_KEYCODE) throw ProtocolException("invalid keycode")
        if (k.meta and KEY_META_ALLOWED.inv() != 0) throw ProtocolException("invalid key meta state")
        return k
    }

    /** Typed text: checked UTF-8, never logged. */
    fun decodeText(body: ByteArray): String {
        if (body.isEmpty() || body.size > MAX_TEXT_INPUT_BYTES) throw ProtocolException("text length out of range")
        val decoder = Charsets.UTF_8.newDecoder()
            .onMalformedInput(java.nio.charset.CodingErrorAction.REPORT)
            .onUnmappableCharacter(java.nio.charset.CodingErrorAction.REPORT)
        return try {
            decoder.decode(java.nio.ByteBuffer.wrap(body)).toString()
        } catch (_: java.nio.charset.CharacterCodingException) {
            throw ProtocolException("text is not UTF-8")
        }
    }

    fun decodeEdit(body: ByteArray): EditAction {
        val r = WireReader(body)
        val a = EditAction.fromCode(r.u8())
        r.finish()
        return a
    }

    fun decodeStreamId(body: ByteArray): Int {
        val r = WireReader(body)
        val id = r.u32()
        r.finish()
        if (id == 0L) throw ProtocolException("empty media stream id")
        return id.toInt()
    }

    fun encodeStartReply(streamId: Int, phase: MediaPhase): ByteArray =
        WireWriter(5).u32(streamId.toLong() and 0xFFFFFFFFL).u8(phase.code).bytes()

    fun encodeState(s: StreamState): ByteArray {
        if (s.streamId == 0) throw ProtocolException("empty media stream id")
        return WireWriter(15)
            .u32(s.streamId.toLong() and 0xFFFFFFFFL)
            .u8(s.kind.code)
            .u8(s.phase.code)
            .u8(s.reason.code)
            .bool(s.inputAvailable)
            .bool(s.torchAvailable)
            .u16(s.maxZoomX100.coerceIn(MIN_ZOOM_X100, MAX_ZOOM_X100))
            .u8(s.lens.code)
            .bool(s.phoneLocked)
            .bytes()
    }

    /** 8-byte little-endian µs (Rust `encode_media_clock`). */
    fun encodeClock(us: Long): ByteArray =
        java.nio.ByteBuffer.allocate(8).order(java.nio.ByteOrder.LITTLE_ENDIAN).putLong(us).array()


    /**
     * True if the access unit [data] starts with an SPS (after an optional AUD, SEI or PPS). Stops at
     * the first picture slice, so it costs a few bytes per frame instead of a scan of all of it.
     */
    fun leadsWithSps(data: ByteArray): Boolean {
        var i = 0
        while (i + 3 < data.size) {
            if (data[i].toInt() == 0 && data[i + 1].toInt() == 0 && data[i + 2].toInt() == 1) {
                val type = data[i + 3].toInt() and 0x1F
                if (type == 7) return true
                if (type in 1..5) return false
                i += 4
            } else {
                i++
            }
        }
        return false
    }

    /** True if [data] (Annex-B) contains a NAL unit of [type] (7 = SPS, 8 = PPS, 5 = IDR). */
    fun containsNal(data: ByteArray, type: Int): Boolean {
        var i = 0
        val n = data.size
        while (i + 3 < n) {
            if (data[i].toInt() == 0 && data[i + 1].toInt() == 0) {
                val startLen = when {
                    data[i + 2].toInt() == 1 -> 3
                    data[i + 2].toInt() == 0 && i + 3 < n && data[i + 3].toInt() == 1 -> 4
                    else -> 0
                }
                if (startLen > 0) {
                    val h = i + startLen
                    if (h < n && (data[h].toInt() and 0x1F) == type) return true
                    i = h
                    continue
                }
            }
            i++
        }
        return false
    }
}

package com.conduit.companion.remotepc

import com.conduit.companion.ProtocolException
import com.conduit.companion.WireReader
import com.conduit.companion.WireWriter

/**
 * Remote PC wire format, byte-identical to Rust `conduit_protocol::remote_pc` (golden vector
 * `crates/conduit-protocol/testdata/remote_pc_input.hex`). Pure JVM.
 *
 * Phone -> computer: pushes `remotepc.input` (an event batch) and `remotepc.control`.
 * Computer -> phone: RPCs `remotepc.status` and `remotepc.frame` (410 Gone when not viewing).
 */
object RemotePcWire {
    const val TOPIC_INPUT = "remotepc.input"
    const val TOPIC_CONTROL = "remotepc.control"
    const val METHOD_STATUS = "remotepc.status"
    const val METHOD_FRAME = "remotepc.frame"

    const val INPUT_VERSION = 1
    const val MAX_EVENTS_PER_BATCH = 64
    const val MAX_TEXT_BYTES = 1024
    const val MAX_BACKEND_LEN = 64
    const val MAX_DETAIL_LEN = 256
    const val MAX_FRAME_JPEG_BYTES = 4 * 1024 * 1024

    /** Capability bits in [Status.caps]. */
    object Caps {
        const val POINTER = 1
        const val KEYBOARD = 2
        const val UNICODE_TEXT = 4
        const val ABSOLUTE_POINTER = 8
        const val SCREEN_VIEW = 16
        const val MEDIA = 32
        const val LOCK = 64
        /** The computer is a Mac ([RemotePcKeyboard]). */
        const val MAC_KEYS = 128
    }

    /** Modifier bits for [Event.Key]. */
    object Mods {
        const val CTRL = 1
        const val SHIFT = 2
        const val ALT = 4
        const val SUPER = 8
        const val ALL = CTRL or SHIFT or ALT or SUPER
    }

    enum class Button(val code: Int) { Left(1), Right(2), Middle(3) }

    enum class Press(val code: Int) { Up(0), Down(1), Tap(2) }

    enum class Media(val code: Int) { PlayPause(1), Next(2), Previous(3), VolumeUp(4), VolumeDown(5), Mute(6), Stop(7) }

    sealed interface Event {
        data class Move(val dx: Int, val dy: Int) : Event
        /** Fractions of the shared screen in 0..65535. */
        data class MoveTo(val x: Int, val y: Int) : Event
        data class Click(val button: Button, val press: Press) : Event
        /** 1/120 of a wheel notch; +dy scrolls down. */
        data class Scroll(val dx: Int, val dy: Int) : Event
        /** Linux evdev key code ([Keys]). */
        data class Key(val code: Int, val press: Press = Press.Tap, val mods: Int = 0) : Event {
            override fun toString() = "Key(<redacted>, $press)"
        }
        data class Text(val text: String) : Event {
            override fun toString() = "Text(<${text.length} chars>)"
        }
        data class MediaKey(val action: Media) : Event
        data object Lock : Event
    }

    /** Printable text plus newline and tab, at most [MAX_TEXT_BYTES] UTF-8 bytes. */
    fun isTypeable(s: String): Boolean =
        s.isNotEmpty() &&
            s.toByteArray(Charsets.UTF_8).size <= MAX_TEXT_BYTES &&
            s.codePoints().allMatch { it == '\n'.code || it == '\t'.code || !Character.isISOControl(it) }

    fun clampI16(v: Int): Int = v.coerceIn(Short.MIN_VALUE.toInt(), Short.MAX_VALUE.toInt())

    fun encodeInput(events: List<Event>): ByteArray {
        if (events.isEmpty() || events.size > MAX_EVENTS_PER_BATCH) throw ProtocolException("event count out of range")
        val w = WireWriter(2 + events.size * 6)
        w.u8(INPUT_VERSION).u8(events.size)
        for (e in events) {
            when (e) {
                is Event.Move -> w.u8(1).i16(clampI16(e.dx)).i16(clampI16(e.dy))
                is Event.MoveTo -> w.u8(2).u16(e.x.coerceIn(0, 65535)).u16(e.y.coerceIn(0, 65535))
                is Event.Click -> w.u8(3).u8(e.button.code).u8(e.press.code)
                is Event.Scroll -> w.u8(4).i16(clampI16(e.dx)).i16(clampI16(e.dy))
                is Event.Key -> {
                    if (e.code !in 1..0xFFFF) throw ProtocolException("bad key code")
                    if (e.mods and Mods.ALL.inv() != 0) throw ProtocolException("bad modifiers")
                    w.u8(5).u16(e.code).u8(e.press.code).u8(e.mods)
                }
                is Event.Text -> {
                    if (!isTypeable(e.text)) throw ProtocolException("text not typeable")
                    w.u8(6).string(e.text, MAX_TEXT_BYTES)
                }
                is Event.MediaKey -> w.u8(7).u8(e.action.code)
                Event.Lock -> w.u8(8).u8(1)
            }
        }
        return w.bytes()
    }

    /** Decoder (tests and symmetry with Rust); the computer is the real consumer. */
    fun decodeInput(body: ByteArray): List<Event> {
        val r = WireReader(body)
        if (r.u8() != INPUT_VERSION) throw ProtocolException("unsupported version")
        val count = r.u8()
        if (count == 0 || count > MAX_EVENTS_PER_BATCH) throw ProtocolException("event count out of range")
        return List(count) {
            when (r.u8()) {
                1 -> Event.Move(r.i16(), r.i16())
                2 -> Event.MoveTo(r.u16(), r.u16())
                3 -> {
                    // Read each byte once: a read inside firstOrNull would consume one per entry tried.
                    val b = r.u8()
                    Event.Click(Button.entries.firstOrNull { it.code == b } ?: throw ProtocolException("button"), pressOf(r.u8()))
                }
                4 -> Event.Scroll(r.i16(), r.i16())
                5 -> Event.Key(r.u16(), pressOf(r.u8()), r.u8().also { if (it and Mods.ALL.inv() != 0) throw ProtocolException("mods") })
                6 -> Event.Text(r.string(MAX_TEXT_BYTES).also { if (!isTypeable(it)) throw ProtocolException("text") })
                7 -> {
                    val m = r.u8()
                    Event.MediaKey(Media.entries.firstOrNull { it.code == m } ?: throw ProtocolException("media"))
                }
                8 -> { if (r.u8() != 1) throw ProtocolException("power"); Event.Lock }
                else -> throw ProtocolException("unknown event")
            }
        }
    }

    private fun pressOf(c: Int) = Press.entries.firstOrNull { it.code == c } ?: throw ProtocolException("press")

    sealed interface Control {
        data object Open : Control
        data object Close : Control
        data class ViewStart(val maxEdge: Int, val fps: Int, val quality: Int) : Control
        data object ViewStop : Control
    }

    fun encodeControl(c: Control): ByteArray = when (c) {
        Control.Open -> byteArrayOf(1)
        Control.Close -> byteArrayOf(2)
        is Control.ViewStart -> WireWriter(5).u8(3).u16(c.maxEdge.coerceIn(240, 2560)).u8(c.fps.coerceIn(1, 15))
            .u8(c.quality.coerceIn(1, 100)).bytes()
        Control.ViewStop -> byteArrayOf(4)
    }

    data class Status(
        val enabled: Boolean,
        val controlling: Boolean,
        val caps: Int,
        val backend: String,
        val detail: String,
    ) {
        fun has(bit: Int) = caps and bit != 0
    }

    fun encodeStatus(s: Status): ByteArray = WireWriter(8 + s.backend.length + s.detail.length)
        .bool(s.enabled).bool(s.controlling).u16(s.caps).string(s.backend, MAX_BACKEND_LEN).string(s.detail, MAX_DETAIL_LEN)
        .bytes()

    /** Lenient on trailing bytes (a newer computer may append fields). */
    fun decodeStatus(body: ByteArray): Status {
        val r = WireReader(body)
        return Status(r.bool(), r.bool(), r.u16(), r.string(MAX_BACKEND_LEN), r.string(MAX_DETAIL_LEN))
    }

    class Frame(val seq: Long, val width: Int, val height: Int, val jpeg: ByteArray) {
        override fun toString() = "Frame(seq=$seq, ${width}x$height, ${jpeg.size} bytes)"
    }

    fun decodeFrame(body: ByteArray): Frame {
        val r = WireReader(body)
        val seq = r.u32()
        val w = r.u16()
        val h = r.u16()
        val blob = r.blob(MAX_FRAME_JPEG_BYTES)
        val jpeg = ByteArray(blob.remaining()).also { blob.get(it) }
        if (w == 0 || h == 0 || jpeg.size < 3 || jpeg[0] != 0xFF.toByte() || jpeg[1] != 0xD8.toByte()) {
            throw ProtocolException("bad frame")
        }
        return Frame(seq, w, h, jpeg)
    }

    fun encodeFrame(f: Frame): ByteArray =
        WireWriter(12 + f.jpeg.size).u32(f.seq).u16(f.width).u16(f.height).blob(f.jpeg, MAX_FRAME_JPEG_BYTES).bytes()
}

/** Linux evdev key codes the phone sends (`linux/input-event-codes.h`). */
object Keys {
    const val ESC = 1
    const val BACKSPACE = 14
    const val TAB = 15
    const val ENTER = 28
    const val LEFTCTRL = 29
    const val LEFTSHIFT = 42
    const val LEFTALT = 56
    const val SPACE = 57
    const val F1 = 59
    const val F5 = 63
    const val F11 = 87
    const val F12 = 88
    const val HOME = 102
    const val UP = 103
    const val PAGEUP = 104
    const val LEFT = 105
    const val RIGHT = 106
    const val END = 107
    const val DOWN = 108
    const val PAGEDOWN = 109
    const val INSERT = 110
    const val DELETE = 111
    const val LEFTMETA = 125
    const val PRINT = 99
    const val A = 30
    const val B = 48
    const val C = 46
    const val F = 33
    const val L = 38
    const val Q = 16
    const val S = 31
    const val T = 20
    const val V = 47
    const val W = 17
    const val X = 45
    const val Y = 21
    const val Z = 44

    /** F1..F10 are 59..68; F11, F12 are 87, 88. */
    fun function(n: Int): Int = when (n) {
        in 1..10 -> F1 + n - 1
        11 -> F11
        12 -> F12
        else -> throw IllegalArgumentException("F$n")
    }
}

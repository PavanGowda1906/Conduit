package com.conduit.companion

import java.nio.ByteBuffer

/*
 * Pure-JVM clipboard / telemetry / ring models and wire codec, byte-compatible with Rust
 * `conduit-protocol::device`. Content-carrying types redact `toString()` so clipboard data and
 * track metadata never reach logcat.
 */

enum class ChargeSource(val code: Int) {
    None(0), Ac(1), Usb(2), Wireless(3);

    companion object {
        fun fromCode(code: Int): ChargeSource =
            entries.firstOrNull { it.code == code } ?: throw ProtocolException("unknown charge source")
    }
}

data class BatteryState(
    val levelPct: Int,
    val isCharging: Boolean,
    val chargeSource: ChargeSource,
    val tempTenthsC: Int,
)

class MediaState(
    val available: Boolean,
    val packageName: String,
    val title: String,
    val artist: String,
    val album: String,
    val isPlaying: Boolean,
    val canNext: Boolean,
    val canPrev: Boolean,
    val artworkJpeg: ByteArray?,
) {
    fun withoutArtwork() = if (artworkJpeg == null) this else copy(artworkJpeg = null)

    fun copy(artworkJpeg: ByteArray?) =
        MediaState(available, packageName, title, artist, album, isPlaying, canNext, canPrev, artworkJpeg)

    override fun equals(other: Any?) = other is MediaState &&
        available == other.available && packageName == other.packageName && title == other.title &&
        artist == other.artist && album == other.album && isPlaying == other.isPlaying &&
        canNext == other.canNext && canPrev == other.canPrev &&
        (artworkJpeg ?: ByteArray(0)).contentEquals(other.artworkJpeg ?: ByteArray(0)) &&
        (artworkJpeg == null) == (other.artworkJpeg == null)

    override fun hashCode() = listOf(packageName, title, artist, album, isPlaying).hashCode()

    override fun toString() = "MediaState(available=$available, playing=$isPlaying, artwork=${artworkJpeg != null})"

    companion object {
        val NONE = MediaState(false, "", "", "", "", false, false, false, null)
    }
}

enum class CallPhase(val code: Int) {
    Idle(0), Ringing(1), OffHook(2);

    companion object {
        fun fromCode(code: Int): CallPhase =
            entries.firstOrNull { it.code == code } ?: throw ProtocolException("unknown call phase")
    }
}

/** Coarse call state only: never a number, contact, audio or history. Who is calling goes as an alert. */
data class CallState(
    val supported: Boolean,
    val permissionGranted: Boolean,
    val enabled: Boolean,
    val canControl: Boolean,
    val phase: CallPhase,
    val isIncoming: Boolean,
    val sinceMs: Long,
) {
    companion object {
        val OFF = CallState(false, false, false, false, CallPhase.Idle, false, 0)
    }
}

data class TelemetrySnapshot(
    val battery: BatteryState,
    val media: MediaState,
    val call: CallState,
    val isRingingPhone: Boolean,
)

/**
 * The Material You system palette (Android 12+): five tonal palettes (accent1, accent2, accent3,
 * neutral1, neutral2) of 13 tones each (0, 10, 50, 100 … 900, 1000) as `0x00RRGGBB`.
 */
class PhoneTheme private constructor(val available: Boolean, private val colors: IntArray) {
    /** [palette] 0..4, [tone] index 0..12. */
    fun color(palette: Int, tone: Int): Int = colors[palette * TONES + tone]

    fun rgbValues(): IntArray = colors.copyOf()

    override fun equals(other: Any?) = other is PhoneTheme && other.available == available && other.colors.contentEquals(colors)
    override fun hashCode() = 31 * available.hashCode() + colors.contentHashCode()
    override fun toString() = if (available) "PhoneTheme(${colors.size} tones)" else "PhoneTheme(unavailable)"

    companion object {
        const val PALETTES = 5
        const val TONES = 13
        const val COLORS = PALETTES * TONES

        val UNAVAILABLE = PhoneTheme(false, IntArray(0))

        /** [rgb] holds 65 colors, palette-major; the alpha byte is dropped. */
        fun of(rgb: IntArray): PhoneTheme {
            if (rgb.size != COLORS) throw ProtocolException("phone theme needs $COLORS colors")
            return PhoneTheme(true, IntArray(COLORS) { rgb[it] and 0x00FFFFFF })
        }
    }
}

/**
 * The Mac's active palette for the companion UI: 20 `0x00RRGGBB` colors in [ROLES] order
 * (same order as the Rust `MAC_THEME_ROLE_NAMES`).
 */
class MacTheme(val name: String, val isDark: Boolean, colors: IntArray) {
    private val rgb: IntArray = colors.copyOf()

    init {
        if (rgb.size != ROLES.size) throw ProtocolException("mac theme needs ${ROLES.size} colors")
        if (rgb.any { it !in 0..0xFFFFFF }) throw ProtocolException("mac theme color out of range")
    }

    fun color(role: Int): Int = rgb[role]

    fun rgbValues(): IntArray = rgb.copyOf()

    override fun equals(other: Any?) =
        other is MacTheme && other.name == name && other.isDark == isDark && other.rgb.contentEquals(rgb)
    override fun hashCode() = (name.hashCode() * 31 + isDark.hashCode()) * 31 + rgb.contentHashCode()
    override fun toString() = "MacTheme($name, dark=$isDark)"

    companion object {
        const val MAX_NAME_LEN = 128
        val ROLES = listOf(
            "surface", "surfaceContainerLowest", "surfaceContainerLow", "surfaceContainer",
            "surfaceContainerHigh", "surfaceContainerHighest", "primary", "onPrimary",
            "primaryContainer", "onPrimaryContainer", "secondaryContainer", "onSecondaryContainer",
            "onSurface", "onSurfaceVariant", "outline", "outlineVariant", "error", "errorContainer",
            "onErrorContainer", "seed",
        )
    }
}

class ClipImage(val mime: String, val bytes: ByteArray) {
    override fun toString() = "ClipImage(mime=$mime, len=${bytes.size})"
}

/** A failed device RPC; [status] is an `Rpc.STATUS_*` code and [body] an optional response body. */
class DeviceException(val status: Int, message: String, val body: ByteArray = ByteArray(0)) : RuntimeException(message)

sealed class TelemetryPush(val topic: String) {
    class Battery(val state: BatteryState) : TelemetryPush(DeviceCodec.TOPIC_BATTERY)
    class Media(val state: MediaState) : TelemetryPush(DeviceCodec.TOPIC_MEDIA)

    /** Right after [Media], on a change only ([PlaybackPushes]). */
    class Player(val state: PlayerState) : TelemetryPush(PlayerCodec.TOPIC_PLAYER)
    class Call(val state: CallState) : TelemetryPush(DeviceCodec.TOPIC_CALL)

    /** While a call is up, on a change ([CallControlsBridge]). */
    class CallControls(val state: com.conduit.companion.CallControls) : TelemetryPush(CallCodec.TOPIC_CONTROLS)
    class Ring(val isRinging: Boolean) : TelemetryPush(DeviceCodec.TOPIC_RING)
    class Theme(val theme: PhoneTheme) : TelemetryPush(DeviceCodec.TOPIC_THEME)
}

object DeviceCodec {
    const val METHOD_CLIP_SET_TEXT = "clip.set_text"
    const val METHOD_CLIP_GET_TEXT = "clip.get_text"
    const val METHOD_CLIP_SET_IMAGE = "clip.set_image"
    const val METHOD_CLIP_GET_IMAGE = "clip.get_image"
    const val METHOD_TELEMETRY_GET = "telemetry.get"
    const val METHOD_MEDIA_CONTROL = "media.control"
    const val METHOD_CALL_CONTROL = "call.control"
    const val METHOD_RING_START = "ring.start"
    const val METHOD_RING_STOP = "ring.stop"
    const val METHOD_THEME_GET = "theme.get"
    const val METHOD_THEME_SET = "theme.set"

    const val TOPIC_BATTERY = "telemetry.battery"
    const val TOPIC_MEDIA = "telemetry.media"
    const val TOPIC_CALL = "telemetry.call"
    const val TOPIC_RING = "telemetry.ring"
    const val TOPIC_THEME = "telemetry.theme"

    /** Body of a `403` answer when Android blocks a background clipboard read. */
    const val FOCUS_REQUIRED = "focus_required"

    const val MAX_CLIP_TEXT_BYTES = 256 * 1024
    const val MAX_CLIP_IMAGE_BYTES = 8 * 1024 * 1024
    const val MAX_ARTWORK_BYTES = 96 * 1024
    const val MAX_ARTWORK_PX = 256
    const val MAX_MIME_LEN = 64
    const val MAX_MEDIA_PACKAGE_LEN = 255
    const val MAX_MEDIA_TEXT_LEN = 1024

    const val RING_MIN_MS = 1_000L
    const val RING_MAX_MS = 30_000L

    const val MEDIA_PLAY = 0
    const val MEDIA_PAUSE = 1
    const val MEDIA_NEXT = 2
    const val MEDIA_PREV = 3
    const val CALL_ANSWER = 0
    const val CALL_END = 1

    fun clampRingDuration(ms: Long): Long = ms.coerceIn(RING_MIN_MS, RING_MAX_MS)

    // ---- battery / call ----

    private fun WireWriter.battery(b: BatteryState) = apply {
        u8(b.levelPct).bool(b.isCharging).u8(b.chargeSource.code).i16(b.tempTenthsC)
    }

    private fun WireReader.battery(): BatteryState {
        val level = u8()
        if (level > 100) throw ProtocolException("battery level above 100")
        return BatteryState(level, bool(), ChargeSource.fromCode(u8()), i16())
    }

    private fun WireWriter.call(c: CallState) = apply {
        bool(c.supported).bool(c.permissionGranted).bool(c.enabled).bool(c.canControl)
            .u8(c.phase.code).bool(c.isIncoming).i64(c.sinceMs)
    }

    private fun WireReader.call() = CallState(
        supported = bool(), permissionGranted = bool(), enabled = bool(), canControl = bool(),
        phase = CallPhase.fromCode(u8()), isIncoming = bool(), sinceMs = u64(),
    )

    private fun WireWriter.media(m: MediaState) = apply {
        bool(m.available)
            .string(Utf8.truncate(m.packageName, MAX_MEDIA_PACKAGE_LEN), MAX_MEDIA_PACKAGE_LEN)
            .string(Utf8.truncate(m.title, MAX_MEDIA_TEXT_LEN), MAX_MEDIA_TEXT_LEN)
            .string(Utf8.truncate(m.artist, MAX_MEDIA_TEXT_LEN), MAX_MEDIA_TEXT_LEN)
            .string(Utf8.truncate(m.album, MAX_MEDIA_TEXT_LEN), MAX_MEDIA_TEXT_LEN)
            .bool(m.isPlaying).bool(m.canNext).bool(m.canPrev)
        val art = m.artworkJpeg
        bool(art != null)
        if (art != null) blob(art, MAX_ARTWORK_BYTES)
    }

    private fun WireReader.media(): MediaState {
        val available = bool()
        val pkg = string(MAX_MEDIA_PACKAGE_LEN)
        val title = string(MAX_MEDIA_TEXT_LEN)
        val artist = string(MAX_MEDIA_TEXT_LEN)
        val album = string(MAX_MEDIA_TEXT_LEN)
        val playing = bool()
        val next = bool()
        val prev = bool()
        val art = if (bool()) blob(MAX_ARTWORK_BYTES).toByteArray() else null
        return MediaState(available, pkg, title, artist, album, playing, next, prev, art)
    }

    private fun ByteBuffer.toByteArray() = ByteArray(remaining()).also { duplicate().get(it) }

    fun encodeBattery(b: BatteryState): ByteArray = WireWriter().battery(b).bytes()

    fun decodeBattery(body: ByteArray): BatteryState = WireReader(body).let { it.battery().also { _ -> it.finish() } }

    fun encodeMedia(m: MediaState): ByteArray = WireWriter().media(m).bytes()

    fun decodeMedia(body: ByteArray): MediaState = WireReader(body).let { it.media().also { _ -> it.finish() } }

    fun encodeCall(c: CallState): ByteArray = WireWriter().call(c).bytes()

    fun encodeSnapshot(s: TelemetrySnapshot): ByteArray =
        WireWriter(128).battery(s.battery).media(s.media).call(s.call).bool(s.isRingingPhone).bytes()

    fun decodeSnapshot(body: ByteArray): TelemetrySnapshot {
        val r = WireReader(body)
        val s = TelemetrySnapshot(r.battery(), r.media(), r.call(), r.bool())
        r.finish()
        return s
    }

    /** Push bodies never carry artwork; the Mac asks for it with `telemetry.get` on track change. */
    fun encodePush(p: TelemetryPush): ByteArray = when (p) {
        is TelemetryPush.Battery -> encodeBattery(p.state)
        is TelemetryPush.Media -> encodeMedia(p.state.withoutArtwork())
        is TelemetryPush.Player -> PlayerCodec.encodeState(p.state)
        is TelemetryPush.Call -> encodeCall(p.state)
        is TelemetryPush.CallControls -> CallCodec.encodeControls(p.state)
        is TelemetryPush.Ring -> byteArrayOf(if (p.isRinging) 1 else 0)
        is TelemetryPush.Theme -> encodeTheme(p.theme)
    }

    // ---- phone theme ----

    /** `available bool | [65 × rgb u32]` (colors only when available). */
    fun encodeTheme(t: PhoneTheme): ByteArray {
        val w = WireWriter(1 + PhoneTheme.COLORS * 4).bool(t.available)
        if (t.available) t.rgbValues().forEach { w.u32(it.toLong() and 0xFFFFFFFFL) }
        return w.bytes()
    }

    /** `name str | is_dark bool | [20 × rgb u32]`. */
    fun encodeMacTheme(t: MacTheme): ByteArray {
        val w = WireWriter(8 + t.name.length + MacTheme.ROLES.size * 4)
            .string(t.name, MacTheme.MAX_NAME_LEN)
            .bool(t.isDark)
        t.rgbValues().forEach { w.u32(it.toLong()) }
        return w.bytes()
    }

    fun decodeMacTheme(body: ByteArray): MacTheme {
        val r = WireReader(body)
        val name = r.string(MacTheme.MAX_NAME_LEN)
        val dark = r.bool()
        val colors = IntArray(MacTheme.ROLES.size) {
            val v = r.u32()
            if (v > 0x00FFFFFFL) throw ProtocolException("mac theme color out of range")
            v.toInt()
        }
        r.finish()
        return MacTheme(name, dark, colors)
    }

    fun decodeTheme(body: ByteArray): PhoneTheme {
        val r = WireReader(body)
        val theme = if (r.bool()) {
            PhoneTheme.of(
                IntArray(PhoneTheme.COLORS) {
                    val v = r.u32()
                    if (v > 0x00FFFFFFL) throw ProtocolException("phone theme color out of range")
                    v.toInt()
                },
            )
        } else {
            PhoneTheme.UNAVAILABLE
        }
        r.finish()
        return theme
    }

    // ---- request bodies ----

    fun encodeClipText(text: String): ByteArray =
        WireWriter(4 + text.length).blob(text.toByteArray(Charsets.UTF_8), MAX_CLIP_TEXT_BYTES).bytes()

    /** Strict UTF-8; oversize input throws [DeviceException] 413 rather than a protocol error. */
    fun decodeClipText(body: ByteArray): String {
        val r = WireReader(body)
        val raw = try {
            r.blob(MAX_CLIP_TEXT_BYTES)
        } catch (_: PayloadTooLargeException) {
            throw DeviceException(Rpc.STATUS_PAYLOAD_TOO_LARGE, "text too large")
        }
        r.finish()
        return try {
            Charsets.UTF_8.newDecoder().decode(raw).toString()
        } catch (_: java.nio.charset.CharacterCodingException) {
            throw ProtocolException("invalid utf-8")
        }
    }

    fun encodeClipImage(img: ClipImage): ByteArray {
        ClipboardValidation.validateImage(img.mime, img.bytes)
        return WireWriter(8 + img.bytes.size).string(img.mime, MAX_MIME_LEN).blob(img.bytes, MAX_CLIP_IMAGE_BYTES).bytes()
    }

    /** Validates size and magic bytes; failures are [DeviceException]s carrying the reply status. */
    fun decodeClipImage(body: ByteArray): ClipImage {
        val r = WireReader(body)
        val mime = r.string(MAX_MIME_LEN)
        val bytes = try {
            r.blob(MAX_CLIP_IMAGE_BYTES).toByteArray()
        } catch (_: PayloadTooLargeException) {
            throw DeviceException(Rpc.STATUS_PAYLOAD_TOO_LARGE, "image too large")
        }
        r.finish()
        ClipboardValidation.validateImage(mime, bytes)
        return ClipImage(mime, bytes)
    }

    fun decodeBoolBody(body: ByteArray): Boolean = WireReader(body).let { it.bool().also { _ -> it.finish() } }

    fun decodeActionBody(body: ByteArray): Int = WireReader(body).let { it.u8().also { _ -> it.finish() } }

    fun encodeRingStart(durationMs: Long): ByteArray = WireWriter(4).u32(clampRingDuration(durationMs)).bytes()

    /** Returns the requested duration, already clamped to `1_000..=30_000` ms. */
    fun decodeRingStart(body: ByteArray): Long = WireReader(body).let { clampRingDuration(it.u32().also { _ -> it.finish() }) }
}

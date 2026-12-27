package com.conduit.companion

/*
 * The playing app's own controls on the wire, byte-compatible with Rust `conduit-protocol::player`
 * (its header is the contract). Pure JVM. `toString()` never shows apps, labels, ids or pictures.
 */

enum class PlayerRatingKind(val code: Int) {
    None(0), Heart(1), Thumbs(2);

    companion object {
        fun fromCode(code: Int): PlayerRatingKind =
            entries.firstOrNull { it.code == code } ?: throw ProtocolException("unknown rating kind")
    }
}

enum class PlayerRating(val code: Int) {
    None(0), Up(1), Down(2);

    companion object {
        fun fromCode(code: Int): PlayerRating =
            entries.firstOrNull { it.code == code } ?: throw ProtocolException("unknown rating")
    }
}

/** A button the playing app adds itself (like, shuffle, repeat, ...). [icon] is for `player.icon`; 0 without one. */
data class PlayerButton(val id: String, val label: String, val icon: Int) {
    override fun toString() = "PlayerButton"
}

data class PlayerState(
    val available: Boolean,
    val packageName: String,
    /** The position moves on by itself (playing, not buffering). */
    val isAdvancing: Boolean,
    /** At the moment of sending. */
    val positionMs: Long,
    /** -1 when unknown, as for a live stream. */
    val durationMs: Long,
    val speedMilli: Long,
    val canSeek: Boolean,
    val canSetSpeed: Boolean,
    val ratingKind: PlayerRatingKind,
    val rating: PlayerRating,
    val volume: Int,
    /** 0 when the volume cannot be set from here. */
    val volumeMax: Int,
    /** A `u32` that changes with the picture; 0 without one. */
    val artworkId: Int,
    val buttons: List<PlayerButton>,
) {
    override fun toString() =
        "PlayerState(available=$available, advancing=$isAdvancing, buttons=${buttons.size}, artwork=${artworkId != 0})"

    companion object {
        val NONE = PlayerState(
            available = false, packageName = "", isAdvancing = false, positionMs = 0, durationMs = -1, speedMilli = 0,
            canSeek = false, canSetSpeed = false, ratingKind = PlayerRatingKind.None, rating = PlayerRating.None,
            volume = 0, volumeMax = 0, artworkId = 0, buttons = emptyList(),
        )
    }
}

sealed class PlayerAction(val code: Int) {
    data class Seek(val positionMs: Long) : PlayerAction(0)

    /** [id] is a [PlayerButton.id]. */
    data class Button(val id: String) : PlayerAction(1)
    data class Rate(val rating: PlayerRating) : PlayerAction(2)
    data class Speed(val milli: Long) : PlayerAction(3)
    data class Volume(val value: Int) : PlayerAction(4)

    final override fun toString() = "PlayerAction(code=$code)"
}

/** An action for one app: refused once another app plays. */
data class PlayerCommand(val packageName: String, val action: PlayerAction) {
    override fun toString() = "PlayerCommand(code=${action.code})"
}

/** The picture and the id it belongs to; the track may have changed since it was asked for. */
class PlayerArtwork(val id: Int, val jpeg: ByteArray) {
    override fun toString() = "PlayerArtwork(len=${jpeg.size})"
}

object PlayerCodec {
    const val METHOD_GET = "player.get"
    const val METHOD_COMMAND = "player.command"
    const val METHOD_ICON = "player.icon"
    const val METHOD_ARTWORK = "player.artwork"
    const val TOPIC_PLAYER = "telemetry.player"

    const val MAX_BUTTONS = 6
    const val MAX_PACKAGE_LEN = 255
    const val MAX_ID_LEN = 255
    const val MAX_LABEL_LEN = 128
    const val MAX_ICON_BYTES = 8 * 1024
    const val MAX_ARTWORK_BYTES = 512 * 1024

    /** Longest side the Mac asks for; Android itself caps what an app may hand over at about this. */
    const val ARTWORK_EDGE = 1024

    private const val FLAG_SEEK = 1
    private const val FLAG_SPEED = 2

    /** An id is never cut: a cut one would not match on the way back. */
    fun fitsId(id: String) = Utf8.length(id) <= MAX_ID_LEN

    fun encodeState(s: PlayerState): ByteArray {
        val buttons = s.buttons.filter { fitsId(it.id) }
        if (buttons.size > MAX_BUTTONS) throw ProtocolException("too many player buttons")
        val w = WireWriter(96)
            .bool(s.available)
            .string(if (Utf8.length(s.packageName) <= MAX_PACKAGE_LEN) s.packageName else "", MAX_PACKAGE_LEN)
            .bool(s.isAdvancing).i64(s.positionMs).i64(s.durationMs).u32(s.speedMilli)
            .u8((if (s.canSeek) FLAG_SEEK else 0) or (if (s.canSetSpeed) FLAG_SPEED else 0))
            .u8(s.ratingKind.code).u8(s.rating.code)
            .u16(s.volume).u16(s.volumeMax).u32(s.artworkId.toLong())
            .u8(buttons.size)
        buttons.forEach {
            w.string(it.id, MAX_ID_LEN).string(Utf8.truncate(it.label, MAX_LABEL_LEN), MAX_LABEL_LEN).u32(it.icon.toLong())
        }
        return w.bytes()
    }

    // Like Rust's `finish_lenient`, every decoder here ignores what a newer peer adds at the end.

    fun decodeState(body: ByteArray): PlayerState {
        val r = WireReader(body)
        val available = r.bool()
        val packageName = r.string(MAX_PACKAGE_LEN)
        val isAdvancing = r.bool()
        val positionMs = r.u64()
        val durationMs = r.u64()
        if (positionMs < 0 || durationMs < -1) throw ProtocolException("negative player time")
        val speedMilli = r.u32()
        val flags = r.u8()
        val ratingKind = PlayerRatingKind.fromCode(r.u8())
        val rating = PlayerRating.fromCode(r.u8())
        val volume = r.u16()
        val volumeMax = r.u16()
        val artworkId = r.u32().toInt()
        val count = r.u8()
        if (count > MAX_BUTTONS) throw ProtocolException("too many player buttons")
        val buttons = List(count) { PlayerButton(r.string(MAX_ID_LEN), r.string(MAX_LABEL_LEN), r.u32().toInt()) }
        return PlayerState(
            available, packageName, isAdvancing, positionMs, durationMs, speedMilli,
            canSeek = flags and FLAG_SEEK != 0, canSetSpeed = flags and FLAG_SPEED != 0,
            ratingKind, rating, volume, volumeMax, artworkId, buttons,
        )
    }

    fun encodeCommand(c: PlayerCommand): ByteArray {
        val w = WireWriter(48).string(c.packageName, MAX_PACKAGE_LEN).u8(c.action.code)
        when (val a = c.action) {
            is PlayerAction.Seek -> w.i64(checkedPosition(a.positionMs))
            is PlayerAction.Button -> w.string(a.id, MAX_ID_LEN)
            is PlayerAction.Rate -> w.u8(a.rating.code)
            is PlayerAction.Speed -> w.u32(a.milli)
            is PlayerAction.Volume -> w.u16(a.value)
        }
        return w.bytes()
    }

    fun decodeCommand(body: ByteArray): PlayerCommand {
        val r = WireReader(body)
        val packageName = r.string(MAX_PACKAGE_LEN)
        val action = when (r.u8()) {
            0 -> PlayerAction.Seek(checkedPosition(r.u64()))
            1 -> PlayerAction.Button(r.string(MAX_ID_LEN))
            2 -> PlayerAction.Rate(PlayerRating.fromCode(r.u8()))
            3 -> PlayerAction.Speed(r.u32())
            4 -> PlayerAction.Volume(r.u16())
            else -> throw ProtocolException("unknown player command")
        }
        return PlayerCommand(packageName, action)
    }

    private fun checkedPosition(ms: Long) = if (ms < 0) throw ProtocolException("negative player time") else ms

    fun encodeIconRequest(packageName: String, icon: Int): ByteArray =
        WireWriter().string(packageName, MAX_PACKAGE_LEN).u32(icon.toLong()).bytes()

    fun decodeIconRequest(body: ByteArray): Pair<String, Int> =
        WireReader(body).let { it.string(MAX_PACKAGE_LEN) to it.u32().toInt() }

    fun encodeIcon(png: ByteArray): ByteArray = WireWriter(4 + png.size).blob(png, MAX_ICON_BYTES).bytes()

    fun decodeIcon(body: ByteArray): ByteArray = WireReader(body).bytes(MAX_ICON_BYTES).also {
        if (!it.startsWith(0x89, 'P'.code, 'N'.code, 'G'.code)) throw ProtocolException("player icon is not a PNG")
    }

    fun encodeArtworkRequest(maxEdgePx: Int): ByteArray = WireWriter(2).u16(maxEdgePx).bytes()

    fun decodeArtworkRequest(body: ByteArray): Int = WireReader(body).u16()

    fun encodeArtwork(a: PlayerArtwork): ByteArray =
        WireWriter(8 + a.jpeg.size).u32(a.id.toLong()).blob(a.jpeg, MAX_ARTWORK_BYTES).bytes()

    fun decodeArtwork(body: ByteArray): PlayerArtwork {
        val r = WireReader(body)
        val art = PlayerArtwork(r.u32().toInt(), r.bytes(MAX_ARTWORK_BYTES))
        if (!art.jpeg.startsWith(0xFF, 0xD8)) throw ProtocolException("player artwork is not a JPEG")
        return art
    }

    private fun WireReader.bytes(max: Int): ByteArray = blob(max).let { b -> ByteArray(b.remaining()).also { b.get(it) } }

    private fun ByteArray.startsWith(vararg magic: Int) =
        size >= magic.size && magic.indices.all { this[it] == magic[it].toByte() }
}

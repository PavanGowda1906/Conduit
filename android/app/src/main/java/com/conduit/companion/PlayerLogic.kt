package com.conduit.companion

import android.media.Rating
import android.media.VolumeProvider
import android.media.session.PlaybackState
import java.nio.ByteBuffer
import java.util.zip.CRC32
import kotlin.math.abs
import kotlin.math.roundToLong

/*
 * Every decision about the playing app's controls, on plain values so it is unit-tested on the JVM
 * (the Android constants are inlined at compile time). MediaBridge only reads and calls.
 */

/** The track's `METADATA_KEY_USER_RATING`: [isPositive] is a heart or a thumb up. */
data class UserRating(val style: Int, val isRated: Boolean, val isPositive: Boolean)

data class PlayerVolume(val now: Int, val max: Int) {
    companion object {
        /** Cannot be set from here. */
        val NONE = PlayerVolume(0, 0)
    }
}

/** What the playing session says about itself. The ids of [buttons] are the app's own action names. */
class PlayerReading(
    val packageName: String,
    /** `PlaybackState.STATE_*`. */
    val playback: Int,
    val positionMs: Long,
    /** `elapsedRealtime` at which [positionMs] was true; 0 when the app never said. */
    val positionAtMs: Long,
    /** 0 or below while nothing moves, whatever speed is chosen. */
    val speed: Float,
    /** The chosen speed as Media3 apps name it apart from [speed]; 0 when the app does not. */
    val appSpeed: Float,
    val actions: Long,
    val durationMs: Long,
    val ratingType: Int,
    val userRating: UserRating?,
    val volume: PlayerVolume,
    val buttons: List<PlayerButton>,
    /** Plays on the phone itself, not on a cast device. */
    val isLocal: Boolean,
) {
    override fun toString() = "PlayerReading(buttons=${buttons.size})"
}

/** What a [PlayerAction] comes down to for the session that plays now. */
sealed class PlayerCall {
    data class Seek(val positionMs: Long) : PlayerCall()

    /** The place in the live list of custom actions. */
    data class Button(val index: Int) : PlayerCall()
    data class Heart(val on: Boolean) : PlayerCall()

    /** `null` takes the rating back. */
    data class Thumb(val up: Boolean?) : PlayerCall()
    data class Speed(val factor: Float) : PlayerCall()

    /** The volume of a cast device, set through its session. */
    data class Volume(val value: Int) : PlayerCall()

    /** The phone's own volume, which a local app plays at. */
    data class PhoneVolume(val value: Int) : PlayerCall()
}

object PlayerRules {
    private const val U16_MAX = 0xFFFF
    private const val U32_MAX = 0xFFFFFFFFL
    private const val MIN_SPEED = 0.25f
    private const val MAX_SPEED = 4f

    fun state(r: PlayerReading, artworkId: Int, nowMs: Long): PlayerState {
        val kind = ratingKind(r.ratingType)
        return PlayerState(
            available = true,
            packageName = r.packageName,
            // At speed 0 or below the Mac's clock must not run on.
            isAdvancing = isMoving(r.playback) && r.speed > 0,
            positionMs = position(r, nowMs),
            durationMs = duration(r),
            speedMilli = (chosenSpeed(r) * 1000.0).roundToLong().coerceIn(1, U32_MAX),
            canSeek = canSeek(r),
            canSetSpeed = canSetSpeed(r),
            ratingKind = kind,
            rating = rating(kind, r.userRating),
            volume = r.volume.now,
            volumeMax = r.volume.max,
            artworkId = artworkId,
            buttons = offered(r.buttons),
        )
    }

    private fun isMoving(playback: Int) = when (playback) {
        PlaybackState.STATE_PLAYING, PlaybackState.STATE_FAST_FORWARDING, PlaybackState.STATE_REWINDING -> true
        else -> false
    }

    /** Not for the position: that stands still at speed 0. */
    private fun chosenSpeed(r: PlayerReading) = when {
        r.speed > 0 -> r.speed
        r.appSpeed > 0 -> r.appSpeed
        else -> 1f
    }

    private fun duration(r: PlayerReading) = if (r.durationMs > 0) r.durationMs else -1

    /** Where the track is at [nowMs]: the app only says where it was at its last change. */
    private fun position(r: PlayerReading, nowMs: Long): Long {
        val since = if (isMoving(r.playback) && r.positionAtMs > 0) (nowMs - r.positionAtMs).coerceAtLeast(0) else 0
        val position = r.positionMs.coerceAtLeast(0) + (since * r.speed.toDouble()).toLong()
        return position.coerceIn(0, if (r.durationMs > 0) r.durationMs else Long.MAX_VALUE)
    }

    private fun canSeek(r: PlayerReading) = r.actions and PlaybackState.ACTION_SEEK_TO != 0L && r.durationMs > 0

    private fun canSetSpeed(r: PlayerReading) = r.actions and PlaybackState.ACTION_SET_PLAYBACK_SPEED != 0L

    /** Only the rating type counts: apps set `ACTION_SET_RATING` without taking a rating. */
    private fun ratingKind(ratingType: Int) = when (ratingType) {
        Rating.RATING_HEART -> PlayerRatingKind.Heart
        Rating.RATING_THUMB_UP_DOWN -> PlayerRatingKind.Thumbs
        else -> PlayerRatingKind.None
    }

    private fun rating(kind: PlayerRatingKind, r: UserRating?) = when {
        r == null || !r.isRated || kind == PlayerRatingKind.None || ratingKind(r.style) != kind -> PlayerRating.None
        r.isPositive -> PlayerRating.Up
        kind == PlayerRatingKind.Thumbs -> PlayerRating.Down
        else -> PlayerRating.None
    }

    /**
     * [own] is what the session reports, [stream] the phone's media volume: a local session plays
     * at that, and some phones report no numbers for it. A remote one must take absolute values.
     */
    fun volume(isLocal: Boolean, control: Int, own: PlayerVolume, stream: PlayerVolume, isStreamFixed: Boolean): PlayerVolume {
        val v = when {
            isLocal && isStreamFixed -> PlayerVolume.NONE
            isLocal && own.max <= 0 -> stream
            control == VolumeProvider.VOLUME_CONTROL_ABSOLUTE -> own
            else -> PlayerVolume.NONE
        }
        val max = v.max.coerceIn(0, U16_MAX)
        return PlayerVolume(v.now.coerceIn(0, max), max)
    }

    /** One id per action, in order: a repeated action gets a suffix. The same list always gives the same ids. */
    fun ids(actions: List<String>): List<String> {
        val used = HashSet<String>()
        return actions.map { action ->
            generateSequence(1) { it + 1 }.map { if (it == 1) action else "$action#$it" }.first(used::add)
        }
    }

    private fun offered(buttons: List<PlayerButton>): List<PlayerButton> =
        buttons.zip(ids(buttons.map { it.id })) { b, id -> b.copy(id = id) }
            .filter { PlayerCodec.fitsId(it.id) }
            .take(PlayerCodec.MAX_BUTTONS)

    /** The phone took the call and left the volume alone. */
    fun isVolumeIgnored(before: Int, wanted: Int, after: Int) = wanted != before && after == before

    /** True when one of the buttons the Mac shows has this icon. */
    fun offersIcon(buttons: List<PlayerButton>, icon: Int) = icon != 0 && offered(buttons).any { it.icon == icon }

    /**
     * The icon that [draw] makes. 409 when no button of the [playing] app shows it now: the Mac asks again
     * at the next change. 404 when it is no use as an icon: the Mac remembers that and shows the label.
     */
    fun icon(packageName: String, icon: Int, playing: String?, buttons: List<PlayerButton>, draw: () -> ByteArray?): ByteArray {
        if (playing != packageName || !offersIcon(buttons, icon)) throw DeviceException(Rpc.STATUS_CONFLICT, "not shown now")
        return draw() ?: throw DeviceException(Rpc.STATUS_NOT_FOUND, "no icon")
    }

    /** `null` when the app does not offer this (any more). */
    fun call(action: PlayerAction, r: PlayerReading): PlayerCall? = when (action) {
        is PlayerAction.Seek -> if (canSeek(r)) PlayerCall.Seek(action.positionMs.coerceIn(0, r.durationMs)) else null
        is PlayerAction.Button -> ids(r.buttons.map { it.id }).indexOf(action.id).takeIf { it >= 0 }?.let(PlayerCall::Button)
        is PlayerAction.Rate -> when (ratingKind(r.ratingType)) {
            PlayerRatingKind.None -> null
            PlayerRatingKind.Heart -> PlayerCall.Heart(action.rating == PlayerRating.Up)
            PlayerRatingKind.Thumbs -> PlayerCall.Thumb(
                when (action.rating) {
                    PlayerRating.Up -> true
                    PlayerRating.Down -> false
                    PlayerRating.None -> null
                },
            )
        }
        is PlayerAction.Speed -> if (canSetSpeed(r)) PlayerCall.Speed((action.milli / 1000f).coerceIn(MIN_SPEED, MAX_SPEED)) else null
        is PlayerAction.Volume -> when {
            r.volume.max <= 0 -> null
            r.isLocal -> PlayerCall.PhoneVolume(action.value.coerceIn(0, r.volume.max))
            else -> PlayerCall.Volume(action.value.coerceIn(0, r.volume.max))
        }
    }

    /**
     * Where to seek before [call] so that a paused app takes it, or `null` when that is not needed or
     * not possible. OriginOS freezes a paused app within seconds. A button does not wake it: the click
     * waits and comes out at some later moment. A seek does wake it, and to where the track already
     * stands it changes nothing.
     */
    fun wakingSeek(call: PlayerCall, r: PlayerReading): Long? = when (call) {
        is PlayerCall.Button, is PlayerCall.Heart, is PlayerCall.Thumb, is PlayerCall.Speed ->
            if (r.playback == PlaybackState.STATE_PAUSED && canSeek(r)) r.positionMs.coerceIn(0, r.durationMs) else null
        is PlayerCall.Seek, is PlayerCall.Volume, is PlayerCall.PhoneVolume -> null
    }
}

/** The Mac counts the position on by itself, so time passing as it expects is no reason to push. Not thread-safe. */
class PlayerPushGate {
    private var last: PlayerState? = null
    private var lastAtMs = 0L

    /** True when [state] must be sent; it then counts as sent. */
    fun offer(state: PlayerState, nowMs: Long): Boolean {
        val prev = last
        if (prev != null && prev.copy(positionMs = state.positionMs) == state &&
            abs(state.positionMs - expected(prev, nowMs - lastAtMs)) <= TOLERANCE_MS
        ) return false
        last = state
        lastAtMs = nowMs
        return true
    }

    /** The next offer passes. */
    fun reset() {
        last = null
    }

    private fun expected(s: PlayerState, elapsedMs: Long): Long {
        val position = s.positionMs + if (s.isAdvancing) elapsedMs * s.speedMilli / 1000 else 0
        return if (s.durationMs > 0) minOf(position, s.durationMs) else position
    }

    private companion object {
        const val TOLERANCE_MS = 1_500L
    }
}

/**
 * Sends `telemetry.media` as ever and `telemetry.player` right after it, when that says something
 * new. Player records are built and compared under one lock, so `player.get` on the RPC thread and
 * a push never judge by each other's older state; sending happens outside it.
 */
class PlaybackPushes(private val push: (TelemetryPush) -> Unit, private val nowMs: () -> Long) {
    private val gate = PlayerPushGate()
    private var lastMedia: MediaState? = null

    fun changed(media: MediaState, player: () -> PlayerState) {
        push(TelemetryPush.Media(media))
        synchronized(this) {
            // On another track the Mac drops the picture and waits for the player record to name
            // the new one, even when that record itself is the same (a radio station's next song).
            if (media != lastMedia) gate.reset()
            lastMedia = media
        }
        playerChanged(player)
    }

    /** A change that `telemetry.media` does not carry (the volume). */
    fun playerChanged(player: () -> PlayerState) {
        val state = synchronized(this) { player().takeIf { gate.offer(it, nowMs()) } } ?: return
        push(TelemetryPush.Player(state))
    }

    /** For `player.get`: the Mac now holds this record, not the last pushed one, so the next change is always sent. */
    fun answer(player: () -> PlayerState): PlayerState = synchronized(this) { player().also { gate.reset() } }
}

/** What tells one track from the next. In memory only. */
data class TrackKey(val title: String, val artist: String, val album: String, val durationMs: Long) {
    override fun toString() = "TrackKey"
}

/**
 * The id of a session's picture. Looking at a picture takes milliseconds and records come often, so it
 * is done once per track and per metadata change the app announces.
 */
class PictureIds {
    private var track: TrackKey? = null
    private var change = 0
    private var id = 0

    /**
     * [track] and [look] belong to the same metadata, and [change] (the number of announcements so far) was
     * read before it. So a new track that is not announced yet does not get the old picture's id, and
     * an announcement that comes while a record is being built counts for the next one.
     */
    @Synchronized
    fun id(track: TrackKey, change: Int, look: () -> Int): Int {
        if (track != this.track || change != this.change) {
            id = look()
            this.track = track
            this.change = change
        }
        return id
    }
}

/** What becomes of the app's pictures, on plain ARGB pixels. */
object PlayerPixels {
    private const val OPAQUE_ALPHA = 0xF0
    private const val VISIBLE_ALPHA = 0x20
    private const val OPAQUE_PERCENT = 90

    /** The id of a picture: its shape and its (scaled down) content. Never 0, which means "no picture". */
    fun pictureId(width: Int, height: Int, pixels: IntArray): Int {
        val bytes = ByteBuffer.allocate(8 + pixels.size * 4).putInt(width).putInt(height)
        pixels.forEach { bytes.putInt(it) }
        return nonZero(CRC32().apply { update(bytes.array()) }.value.toInt())
    }

    fun nonZero(id: Int) = if (id == 0) 1 else id

    /**
     * The icon's shape in white, for the Mac to tint. `null` when the alpha is no shape: nothing to
     * see, or (nearly) all of the [drawn] pixels opaque, as in a coloured picture.
     */
    fun iconMask(argb: IntArray, drawn: Int): IntArray? {
        if (argb.none { it ushr 24 >= VISIBLE_ALPHA }) return null
        if (argb.count { it ushr 24 >= OPAQUE_ALPHA } * 100 >= drawn * OPAQUE_PERCENT) return null
        return IntArray(argb.size) { argb[it] or 0x00FFFFFF }
    }

    /** Width and height that fill a square of [edge] without stretching; a picture without a size fills it all. */
    fun fit(width: Int, height: Int, edge: Int): Pair<Int, Int> {
        if (width <= 0 || height <= 0) return edge to edge
        val longest = maxOf(width, height).toLong()
        return maxOf(1, (width * edge / longest).toInt()) to maxOf(1, (height * edge / longest).toInt())
    }
}

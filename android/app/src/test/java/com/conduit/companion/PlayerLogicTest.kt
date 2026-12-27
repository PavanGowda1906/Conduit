package com.conduit.companion

import android.media.Rating
import android.media.VolumeProvider
import android.media.session.PlaybackState
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

/** Everything the phone decides about the playing app's controls. Android constants are inlined, so no Android code runs. */
class PlayerLogicTest {
    private val at = 1_000_000L

    private fun reading(
        playback: Int = PlaybackState.STATE_PLAYING,
        positionMs: Long = 10_000,
        positionAtMs: Long = at,
        speed: Float = 1f,
        appSpeed: Float = 0f,
        actions: Long = PlaybackState.ACTION_SEEK_TO or PlaybackState.ACTION_SET_PLAYBACK_SPEED,
        durationMs: Long = 60_000,
        ratingType: Int = Rating.RATING_NONE,
        userRating: UserRating? = null,
        volume: PlayerVolume = PlayerVolume(7, 15),
        buttons: List<PlayerButton> = emptyList(),
        isLocal: Boolean = true,
    ) = PlayerReading(
        "com.example.music", playback, positionMs, positionAtMs, speed, appSpeed, actions, durationMs, ratingType, userRating, volume,
        buttons, isLocal,
    )

    private fun state(r: PlayerReading, now: Long = at) = PlayerRules.state(r, artworkId = 5, nowMs = now)

    // ---- position ----

    @Test
    fun positionRunsOnWhilePlaying() {
        val s = state(reading(), at + 2_500)
        assertEquals(12_500L, s.positionMs)
        assertTrue(s.isAdvancing)
        assertEquals(1_000L, s.speedMilli)
    }

    @Test
    fun positionStandsStillWhilePausedOrBuffering() {
        for (playback in listOf(PlaybackState.STATE_PAUSED, PlaybackState.STATE_BUFFERING, PlaybackState.STATE_STOPPED, PlaybackState.STATE_NONE)) {
            val s = state(reading(playback = playback), at + 9_000)
            assertEquals(10_000L, s.positionMs)
            assertFalse(s.isAdvancing)
        }
    }

    @Test
    fun positionFollowsTheSpeed() {
        val s = state(reading(speed = 2f), at + 3_000)
        assertEquals(16_000L, s.positionMs)
        assertEquals(2_000L, s.speedMilli)
        assertEquals(1_250L, state(reading(speed = 1.25f)).speedMilli)
    }

    @Test
    fun positionStaysInsideTheTrack() {
        assertEquals(60_000L, state(reading(), at + 600_000).positionMs)
        assertEquals(0L, state(reading(positionMs = PlaybackState.PLAYBACK_POSITION_UNKNOWN)).positionMs)
        assertEquals(60_000L, state(reading(playback = PlaybackState.STATE_PAUSED, positionMs = 99_000)).positionMs)
        // Rewinding goes back, never before the start. The wire has no word for backwards.
        val back = reading(playback = PlaybackState.STATE_REWINDING, speed = -4f)
        assertEquals(6_000L, state(back, at + 1_000).positionMs)
        assertEquals(0L, state(back, at + 9_000).positionMs)
        assertFalse(state(back).isAdvancing)
        assertEquals(1_000L, state(back).speedMilli)
    }

    @Test
    fun unknownDurationHasNoEnd() {
        for (unknown in listOf(0L, -1L, -7L)) {
            val s = state(reading(durationMs = unknown), at + 600_000)
            assertEquals(-1L, s.durationMs)
            assertEquals(610_000L, s.positionMs)
            assertFalse(s.canSeek)
        }
    }

    @Test
    fun aPositionWithoutAUsableTimeIsTakenAsItIs() {
        assertEquals(10_000L, state(reading(positionAtMs = 0), at + 5_000).positionMs)
        assertEquals(10_000L, state(reading(positionAtMs = at + 5_000), at).positionMs)
    }

    @Test
    fun speedZeroIsReportedAsNormal() {
        val s = state(reading(speed = 0f), at + 5_000)
        assertEquals(1_000L, s.speedMilli)
        // A session that says "playing" at speed 0 (audio focus lost for a moment) stands still.
        assertFalse(s.isAdvancing)
        assertEquals(10_000L, s.positionMs)
        assertEquals(1_000L, state(reading(speed = Float.NaN)).speedMilli)
    }

    /** Media3 reports speed 0 whenever nothing moves and names the chosen speed apart. */
    @Test
    fun aPausedAppKeepsItsChosenSpeed() {
        for (playback in listOf(PlaybackState.STATE_PAUSED, PlaybackState.STATE_BUFFERING, PlaybackState.STATE_PLAYING)) {
            val s = state(reading(playback = playback, speed = 0f, appSpeed = 1.5f), at + 5_000)
            assertEquals(1_500L, s.speedMilli)
            assertFalse(s.isAdvancing)
            assertEquals(10_000L, s.positionMs)
        }
        // While it moves, the real speed counts.
        assertEquals(2_000L, state(reading(speed = 2f, appSpeed = 1.5f)).speedMilli)
        for (useless in listOf(0f, -1f, Float.NaN)) assertEquals(1_000L, state(reading(speed = 0f, appSpeed = useless)).speedMilli)
    }

    @Test
    fun fastForwardCountsAsMoving() {
        assertTrue(state(reading(playback = PlaybackState.STATE_FAST_FORWARDING, speed = 3f)).isAdvancing)
    }

    // ---- what the app offers ----

    @Test
    fun seekAndSpeedFollowTheActions() {
        assertTrue(state(reading()).canSeek)
        assertTrue(state(reading()).canSetSpeed)
        val none = state(reading(actions = PlaybackState.ACTION_PLAY))
        assertFalse(none.canSeek)
        assertFalse(none.canSetSpeed)
    }

    @Test
    fun ratingKindDependsOnTheRatingTypeAlone() {
        // SimpMusic sets ACTION_SET_RATING with rating type 0.
        assertEquals(PlayerRatingKind.None, state(reading(actions = PlaybackState.ACTION_SET_RATING)).ratingKind)
        assertEquals(PlayerRatingKind.Heart, state(reading(ratingType = Rating.RATING_HEART)).ratingKind)
        assertEquals(PlayerRatingKind.Thumbs, state(reading(ratingType = Rating.RATING_THUMB_UP_DOWN)).ratingKind)
        for (stars in listOf(Rating.RATING_3_STARS, Rating.RATING_4_STARS, Rating.RATING_5_STARS, Rating.RATING_PERCENTAGE)) {
            assertEquals(PlayerRatingKind.None, state(reading(ratingType = stars)).ratingKind)
        }
    }

    @Test
    fun currentRatingComesFromTheTrack() {
        fun rating(type: Int, r: UserRating?) = state(reading(ratingType = type, userRating = r)).rating
        val heart = Rating.RATING_HEART
        val thumbs = Rating.RATING_THUMB_UP_DOWN
        assertEquals(PlayerRating.Up, rating(heart, UserRating(heart, isRated = true, isPositive = true)))
        assertEquals(PlayerRating.None, rating(heart, UserRating(heart, isRated = true, isPositive = false)))
        assertEquals(PlayerRating.Up, rating(thumbs, UserRating(thumbs, isRated = true, isPositive = true)))
        assertEquals(PlayerRating.Down, rating(thumbs, UserRating(thumbs, isRated = true, isPositive = false)))
        assertEquals(PlayerRating.None, rating(thumbs, UserRating(thumbs, isRated = false, isPositive = false)))
        assertEquals(PlayerRating.None, rating(thumbs, null))
        // Another kind than the session takes, or no rating at all, says nothing.
        assertEquals(PlayerRating.None, rating(thumbs, UserRating(heart, isRated = true, isPositive = true)))
        assertEquals(PlayerRating.None, rating(Rating.RATING_NONE, UserRating(heart, isRated = true, isPositive = true)))
    }

    @Test
    fun volumeSources() {
        fun volume(local: Boolean, control: Int, now: Int, max: Int, fixed: Boolean = false) =
            PlayerRules.volume(local, control, PlayerVolume(now, max), stream = PlayerVolume(4, 16), isStreamFixed = fixed)
        val absolute = VolumeProvider.VOLUME_CONTROL_ABSOLUTE
        assertEquals(PlayerVolume(3, 15), volume(true, absolute, 3, 15))
        // A local session without numbers of its own plays at the phone's media volume.
        assertEquals(PlayerVolume(4, 16), volume(true, absolute, 0, 0))
        assertEquals(PlayerVolume.NONE, volume(true, absolute, 3, 15, fixed = true))
        assertEquals(PlayerVolume(20, 100), volume(false, absolute, 20, 100, fixed = true))
        assertEquals(PlayerVolume.NONE, volume(false, absolute, 0, 0))
        assertEquals(PlayerVolume.NONE, volume(false, VolumeProvider.VOLUME_CONTROL_FIXED, 20, 100))
        // "Relative" takes steps only; setting a value does nothing.
        assertEquals(PlayerVolume.NONE, volume(false, VolumeProvider.VOLUME_CONTROL_RELATIVE, 20, 100))
        assertEquals(PlayerVolume(100, 100), volume(false, absolute, 120, 100))
        assertEquals(PlayerVolume(0xFFFF, 0xFFFF), volume(false, absolute, 90_000, 100_000))
    }

    // ---- extra buttons ----

    @Test
    fun duplicateButtonIdsStayUniqueAndResolvable() {
        assertEquals(listOf("A", "B"), PlayerRules.ids(listOf("A", "B")))
        assertEquals(listOf("A", "A#2", "A#3"), PlayerRules.ids(listOf("A", "A", "A")))
        // An app that uses such a name itself.
        for (actions in listOf(listOf("A", "A", "A#2"), listOf("A#2", "A", "A"))) {
            assertEquals(3, PlayerRules.ids(actions).toSet().size)
        }
        val r = reading(buttons = listOf(PlayerButton("A", "One", 1), PlayerButton("A", "Two", 2)))
        assertEquals(listOf("A" to "One", "A#2" to "Two"), state(r).buttons.map { it.id to it.label })
        assertEquals(PlayerCall.Button(0), PlayerRules.call(PlayerAction.Button("A"), r))
        assertEquals(PlayerCall.Button(1), PlayerRules.call(PlayerAction.Button("A#2"), r))
    }

    @Test
    fun atMostSixButtonsInOrderAndNoneThatCannotTravel() {
        val long = "x".repeat(PlayerCodec.MAX_ID_LEN + 1)
        val r = reading(buttons = listOf(PlayerButton(long, "", 0)) + List(8) { PlayerButton("B$it", "", 0) })
        assertEquals(List(6) { "B$it" }, state(r).buttons.map { it.id })
        PlayerCodec.encodeState(state(r))
    }

    @Test
    fun iconsOnlyOfButtonsThatShow() {
        val r = reading(buttons = List(8) { PlayerButton("B$it", "", it) })
        assertTrue(PlayerRules.offersIcon(r.buttons, 5))
        assertFalse(PlayerRules.offersIcon(r.buttons, 6)) // the seventh button
        assertFalse(PlayerRules.offersIcon(r.buttons, 0)) // no icon
        assertFalse(PlayerRules.offersIcon(emptyList(), 5))
    }

    /** The Mac remembers a 404 and asks again after a 409. */
    @Test
    fun onlyAnUnusableIconIsNotFound() {
        val png = byteArrayOf(1, 2, 3)
        fun icon(playing: String?, icon: Int, draw: () -> ByteArray?) =
            PlayerRules.icon("app", icon, playing, listOf(PlayerButton("LIKE", "Like", 7)), draw)
        fun status(playing: String?, icon: Int, draw: () -> ByteArray?) =
            assertThrows(DeviceException::class.java) { icon(playing, icon, draw) }.status
        val never = { error("must not be drawn") }
        assertArrayEquals(png, icon("app", 7) { png })
        assertEquals(404, status("app", 7) { null })
        assertEquals(409, status("app", 8, never)) // the button shows another icon by now
        assertEquals(409, status("other", 7, never))
        assertEquals(409, status(null, 7, never))
    }

    // ---- commands ----

    @Test
    fun commandsBecomeCallsTheAppOffers() {
        val r = reading()
        assertEquals(PlayerCall.Seek(30_000), PlayerRules.call(PlayerAction.Seek(30_000), r))
        assertEquals(PlayerCall.Seek(60_000), PlayerRules.call(PlayerAction.Seek(99_000), r))
        assertEquals(PlayerCall.Speed(1.5f), PlayerRules.call(PlayerAction.Speed(1_500), r))
        assertEquals(PlayerCall.Speed(0.25f), PlayerRules.call(PlayerAction.Speed(0), r))
        assertEquals(PlayerCall.Speed(4f), PlayerRules.call(PlayerAction.Speed(0xFFFFFFFFL), r))
    }

    @Test
    fun aLocalAppPlaysAtThePhonesOwnVolume() {
        fun call(value: Int, isLocal: Boolean) = PlayerRules.call(PlayerAction.Volume(value), reading(isLocal = isLocal))
        assertEquals(PlayerCall.PhoneVolume(9), call(9, isLocal = true))
        assertEquals(PlayerCall.PhoneVolume(15), call(200, isLocal = true))
        assertEquals(PlayerCall.Volume(9), call(9, isLocal = false))
        assertEquals(PlayerCall.Volume(15), call(200, isLocal = false))
    }

    /** OriginOS drops a volume change by an app that is not on the screen, without an error. */
    @Test
    fun aVolumeThatDidNotMoveWasIgnored() {
        assertTrue(PlayerRules.isVolumeIgnored(before = 4, wanted = 7, after = 4))
        assertTrue(PlayerRules.isVolumeIgnored(before = 0, wanted = 3, after = 0))
        assertFalse(PlayerRules.isVolumeIgnored(before = 4, wanted = 7, after = 7))
        assertFalse(PlayerRules.isVolumeIgnored(before = 4, wanted = 4, after = 4))
        // Android may stop short, at the safe level for headphones.
        assertFalse(PlayerRules.isVolumeIgnored(before = 4, wanted = 15, after = 10))
    }

    /** OriginOS freezes a paused app within seconds: a button waits until something wakes the app, and a seek does. */
    @Test
    fun aPausedAppIsWokenBeforeItsButtons() {
        val paused = reading(playback = PlaybackState.STATE_PAUSED, positionMs = 12_345, speed = 0f)
        val sleepers = listOf(PlayerCall.Button(0), PlayerCall.Heart(true), PlayerCall.Thumb(null), PlayerCall.Speed(1.5f))
        for (call in sleepers) {
            assertEquals(12_345L, PlayerRules.wakingSeek(call, paused))
            assertNull(PlayerRules.wakingSeek(call, reading()))
            assertNull(PlayerRules.wakingSeek(call, reading(playback = PlaybackState.STATE_BUFFERING)))
            assertNull(PlayerRules.wakingSeek(call, reading(playback = PlaybackState.STATE_PAUSED, actions = 0)))
            assertNull(PlayerRules.wakingSeek(call, reading(playback = PlaybackState.STATE_PAUSED, durationMs = -1)))
        }
        // Never past the ends, whatever the app says.
        val odd = reading(playback = PlaybackState.STATE_PAUSED, positionMs = 99_000)
        assertEquals(60_000L, PlayerRules.wakingSeek(PlayerCall.Button(0), odd))
        for (call in listOf(PlayerCall.Seek(1), PlayerCall.PhoneVolume(1), PlayerCall.Volume(1))) {
            assertNull(PlayerRules.wakingSeek(call, paused))
        }
    }

    @Test
    fun ratingsUseTheRightKind() {
        fun call(type: Int, rating: PlayerRating) = PlayerRules.call(PlayerAction.Rate(rating), reading(ratingType = type))
        assertEquals(PlayerCall.Heart(true), call(Rating.RATING_HEART, PlayerRating.Up))
        assertEquals(PlayerCall.Heart(false), call(Rating.RATING_HEART, PlayerRating.None))
        assertEquals(PlayerCall.Thumb(true), call(Rating.RATING_THUMB_UP_DOWN, PlayerRating.Up))
        assertEquals(PlayerCall.Thumb(false), call(Rating.RATING_THUMB_UP_DOWN, PlayerRating.Down))
        assertEquals(PlayerCall.Thumb(null), call(Rating.RATING_THUMB_UP_DOWN, PlayerRating.None))
    }

    /** `null` is answered with 409. */
    @Test
    fun whatTheAppNoLongerOffersIsRefused() {
        val bare = reading(actions = 0, volume = PlayerVolume.NONE)
        for (action in listOf(
            PlayerAction.Seek(1), PlayerAction.Button("LIKE"), PlayerAction.Rate(PlayerRating.Up), PlayerAction.Speed(1_000), PlayerAction.Volume(1),
        )) assertNull(PlayerRules.call(action, bare))
        assertNull(PlayerRules.call(PlayerAction.Seek(1), reading(durationMs = -1)))
    }

    // ---- push gate ----

    private val s0 = PlayerRules.state(reading(), artworkId = 5, nowMs = at)
    private fun later(s: PlayerState, ms: Long) = s.copy(positionMs = s.positionMs + ms)

    @Test
    fun gateIsQuietWhileTimePasses() {
        val gate = PlayerPushGate()
        assertTrue(gate.offer(s0, 0))
        assertFalse(gate.offer(s0, 0))
        for (ms in 1_000L..40_000L step 1_000) assertFalse(gate.offer(later(s0, ms), ms))
        // At the end of the track the position stops; that is where the Mac's clock stops too.
        assertFalse(gate.offer(s0.copy(positionMs = 60_000), 90_000))
        val fast = PlayerPushGate()
        assertTrue(fast.offer(s0.copy(speedMilli = 2_000), 0))
        assertFalse(fast.offer(later(s0, 20_000).copy(speedMilli = 2_000), 10_000))
        val paused = PlayerPushGate()
        assertTrue(paused.offer(s0.copy(isAdvancing = false), 0))
        assertFalse(paused.offer(s0.copy(isAdvancing = false), 500_000))
    }

    @Test
    fun gateOpensOnceForAChange() {
        val changes = listOf(
            "seek" to later(s0, 30_000),
            "seek back" to later(s0, -5_000),
            "pause" to later(s0, 1_000).copy(isAdvancing = false),
            "like" to later(s0, 1_000).copy(rating = PlayerRating.Up),
            "volume" to later(s0, 1_000).copy(volume = 8),
            "speed" to later(s0, 1_000).copy(speedMilli = 1_500),
            "picture" to later(s0, 1_000).copy(artworkId = 6),
            "button" to later(s0, 1_000).copy(buttons = listOf(PlayerButton("LIKE", "Liked", 3))),
        )
        for ((name, next) in changes) {
            val gate = PlayerPushGate()
            assertTrue(gate.offer(s0, 0))
            assertTrue(name, gate.offer(next, 1_000))
            assertFalse(name, gate.offer(next, 1_000))
        }
    }

    @Test
    fun gateOpensForASpeedChosenWhilePaused() {
        fun paused(speed: Float) = state(reading(playback = PlaybackState.STATE_PAUSED, speed = 0f, appSpeed = speed))
        val gate = PlayerPushGate()
        assertTrue(gate.offer(paused(1f), 0))
        assertTrue(gate.offer(paused(1.5f), 1_000))
        assertFalse(gate.offer(paused(1.5f), 60_000))
    }

    @Test
    fun gateToleratesSmallDrift() {
        val gate = PlayerPushGate()
        assertTrue(gate.offer(s0, 0))
        assertFalse(gate.offer(later(s0, 10_000 + 1_500), 10_000))
        assertFalse(gate.offer(later(s0, 10_000 - 1_500), 10_000))
        assertTrue(gate.offer(later(s0, 10_000 + 1_501), 10_000))
    }

    // ---- order and conditions of the pushes ----

    private class Pushes {
        val sent = mutableListOf<String>()
        var now = 0L
        val out = PlaybackPushes({ sent += it.topic }, { now })
        fun take() = sent.toList().also { sent.clear() }
    }

    private val both = listOf("telemetry.media", "telemetry.player")
    private fun media(title: String) = MediaState(true, "com.example.music", title, "", "", true, true, true, null)

    @Test
    fun mediaGoesFirstAndAlways() {
        val p = Pushes()
        p.out.changed(media("One")) { s0 }
        assertEquals(both, p.take())
        p.now = 5_000
        p.out.changed(media("One")) { later(s0, 5_000) }
        assertEquals(listOf("telemetry.media"), p.take())
        p.out.changed(media("One")) { s0 }
        assertEquals(both, p.take())
    }

    /** The Mac drops the old track's picture and waits for the player record to name the new one. */
    @Test
    fun aNewTitleAlwaysBringsThePlayerAlong() {
        val p = Pushes()
        p.out.changed(media("Radio: One")) { s0 }
        p.take()
        p.out.changed(media("Radio: Two")) { s0 }
        assertEquals(both, p.take())
    }

    @Test
    fun aFailingPlayerRecordNeverStopsTheMediaPush() {
        val p = Pushes()
        assertThrows(IllegalStateException::class.java) { p.out.changed(media("One")) { error("gone") } }
        assertEquals(listOf("telemetry.media"), p.take())
        p.out.changed(media("One")) { s0 }
        assertEquals(both, p.take())
    }

    @Test
    fun volumeSendsThePlayerAlone() {
        val p = Pushes()
        p.out.changed(media("One")) { s0 }
        p.take()
        p.out.playerChanged { s0.copy(volume = 9) }
        assertEquals(listOf("telemetry.player"), p.take())
        p.out.playerChanged { s0.copy(volume = 9) }
        assertEquals(emptyList<String>(), p.take())
    }

    /** What the Mac got from `player.get` may differ from the last push, so the next change always goes out. */
    @Test
    fun theFirstChangeAfterPlayerGetIsNeverSwallowed() {
        val p = Pushes()
        val paused = s0.copy(isAdvancing = false)
        p.out.changed(media("One")) { paused }
        p.take()
        assertEquals(s0, p.out.answer { s0 })
        assertEquals(emptyList<String>(), p.take())
        p.out.changed(media("One")) { paused }
        assertEquals(both, p.take())
    }

    // ---- pictures ----

    @Test
    fun pictureIdFollowsContentAndShape() {
        val pixels = IntArray(64) { it * 0x010203 }
        val id = PlayerPixels.pictureId(8, 8, pixels)
        assertEquals(id, PlayerPixels.pictureId(8, 8, pixels.copyOf()))
        assertNotEquals(id, PlayerPixels.pictureId(16, 4, pixels))
        assertNotEquals(id, PlayerPixels.pictureId(8, 8, pixels.copyOf().also { it[63] = it[63] xor 1 }))
        assertNotEquals(0, id)
        assertNotEquals(0, PlayerPixels.nonZero(0))
        assertEquals(7, PlayerPixels.nonZero(7))
    }

    private val song = TrackKey("One", "Artist", "Album", 60_000)

    @Test
    fun thePictureIsLookedAtOncePerChange() {
        val ids = PictureIds()
        assertEquals(5, ids.id(song, change = 0) { 5 })
        assertEquals(5, ids.id(song.copy(), change = 0) { error("play and pause bring no new picture") })
        assertEquals(6, ids.id(song, change = 1) { 6 })
        assertEquals(6, ids.id(song, change = 1) { error("already looked at") })
    }

    /** Android hands out the new track before it announces it. */
    @Test
    fun aNewTrackNeverGetsTheOldTracksPicture() {
        val ids = PictureIds()
        ids.id(song, change = 0) { 5 }
        for ((i, next) in listOf(
            song.copy(title = "Two"), song.copy(artist = "Other"), song.copy(album = "Other"), song.copy(durationMs = 61_000),
        ).withIndex()) assertEquals(10 + i, ids.id(next, change = 0) { 10 + i })
    }

    /** The picture often comes a moment after the title: announced while a record of the older metadata is being built. */
    @Test
    fun aPictureThatArrivesLateIsNotMissed() {
        val ids = PictureIds()
        val changeBeforeReading = 0
        // The announcement (change 1) comes here. The older metadata has no picture yet.
        assertEquals(0, ids.id(song, changeBeforeReading) { 0 })
        assertEquals(5, ids.id(song, change = 1) { 5 })
    }

    @Test
    fun iconBecomesWhiteWithItsOwnAlpha() {
        val argb = IntArray(100).also {
            it[0] = 0xFF112233.toInt()
            it[1] = 0x80FF0000.toInt()
        }
        val mask = PlayerPixels.iconMask(argb, drawn = 100)!!
        assertEquals(0xFFFFFFFF.toInt(), mask[0])
        assertEquals(0x80FFFFFF.toInt(), mask[1])
        assertEquals(0x00FFFFFF, mask[2])
    }

    @Test
    fun aFullOrEmptySquareIsNoIcon() {
        val opaque = 0xFF336699.toInt()
        assertNull(PlayerPixels.iconMask(IntArray(100) { opaque }, drawn = 100))
        // Rounded corners do not help.
        assertNull(PlayerPixels.iconMask(IntArray(100) { if (it < 4) 0 else opaque }, drawn = 100))
        // A wide picture leaves the rest of the square empty.
        assertNull(PlayerPixels.iconMask(IntArray(100) { if (it < 50) opaque else 0 }, drawn = 50))
        assertNull(PlayerPixels.iconMask(IntArray(100), drawn = 100))
        assertArrayEquals(IntArray(100) { if (it < 60) -1 else 0xFFFFFF }, PlayerPixels.iconMask(IntArray(100) { if (it < 60) opaque else 0 }, drawn = 100))
    }

    @Test
    fun iconKeepsItsShape() {
        assertEquals(72 to 72, PlayerPixels.fit(24, 24, 72))
        assertEquals(72 to 36, PlayerPixels.fit(48, 24, 72))
        assertEquals(1 to 72, PlayerPixels.fit(1, 1_000, 72))
        assertEquals(72 to 72, PlayerPixels.fit(-1, -1, 72))
    }

    @Test
    fun readingsAreRedacted() {
        val r = reading(buttons = listOf(PlayerButton("LIKE", "Like", 1)))
        for (secret in listOf("example", "LIKE", "Like")) assertFalse(r.toString().contains(secret))
        for (secret in listOf("One", "Artist", "Album", "60000")) assertFalse(song.toString().contains(secret))
    }
}

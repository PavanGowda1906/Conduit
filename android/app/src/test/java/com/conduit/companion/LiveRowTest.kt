package com.conduit.companion

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

class LiveRowTest {
    private val ongoing = NotificationFilter.FLAG_ONGOING_EVENT

    private fun of(
        flags: Int = ongoing, category: String? = null, media: Boolean = false, call: Boolean = false, progress: Int = 0, max: Int = 0,
        unknown: Boolean = false, clock: Boolean = false, down: Boolean = false, at: Long = 5_000, short: String = "",
    ) = LiveRow.of(flags, category, media, call, progress, max, unknown, clock, down, at, short)

    @Test
    fun whatOnlyStaysInTheShadeIsNotRunning() {
        assertNull("USB debugging, a VPN", of())
        assertNull("a service's own row", of(flags = NotificationFilter.FLAG_FOREGROUND_SERVICE, category = "service"))
        assertNull("music has its own card", of(media = true, progress = 3, max = 10))
        assertNull("so has a call", of(call = true, clock = true))
        assertNull("and one in a chat app", of(category = "call", clock = true))
        assertNull("a chat", of(flags = 0, category = "msg"))
        assertNull("a clock on something that can be swiped away", of(flags = 0, clock = true))
    }

    @Test
    fun aBarTellsHowFarItIs() {
        assertEquals(LiveRow(LiveKind.PROGRESS, permille = 340), of(progress = 34, max = 100))
        assertEquals("also when it can be swiped away", 500, of(flags = 0, progress = 1, max = 2)?.permille)
        assertNull("a finished download that stays", of(flags = 0, progress = 100, max = 100))
        assertEquals("the last moment of one that goes on", 1000, of(progress = 100, max = 100)?.permille)
        assertEquals("beyond the end or before the start", listOf(1000, 0), listOf(of(progress = 7, max = 5)?.permille, of(progress = -7, max = 5)?.permille))
        assertEquals("big files count in bytes", 999, of(progress = Int.MAX_VALUE - 1, max = Int.MAX_VALUE)?.permille)
        assertEquals(LiveRow.UNDER_WAY, of(unknown = true)?.permille)
    }

    @Test
    fun aClockIsATimerOrAStopwatch() {
        assertEquals(LiveRow(LiveKind.TIMER, clockAtMs = 5_000, countsDown = true), of(clock = true, down = true))
        assertEquals(LiveRow(LiveKind.STOPWATCH, clockAtMs = 5_000), of(clock = true))
        assertNull("no time given", of(clock = true, at = 0))
        assertEquals("a bar says more than the clock beside it", LiveKind.PROGRESS, of(clock = true, progress = 1, max = 2)?.kind)
        assertEquals(LiveKind.STOPWATCH, of(category = "progress", clock = true)?.kind)
    }

    @Test
    fun theAlertSaysItselfWhatItIs() {
        assertEquals(LiveRow(LiveKind.NAVIGATION, short = "300 m"), of(category = "navigation", short = " 300 m "))
        assertEquals(LiveKind.WORKOUT, of(category = "workout", clock = true)?.kind)
        assertNull("only while it goes on", of(flags = 0, category = "navigation"))
        assertEquals("Android 16 shows it in its status bar", LiveKind.OTHER, of(flags = ongoing or LiveRow.FLAG_PROMOTED_ONGOING)?.kind)
        assertEquals(LiveRow.MAX_SHORT_LEN, of(progress = 1, max = 2, short = "x".repeat(300))?.short?.length)
    }

    @Test
    fun aStoppedClockIsWrittenOut() {
        assertEquals(listOf("1:30", "1:02:05", "0:00"), listOf(90_999L, 3_725_000L, -5L).map(LiveRow::duration))
    }

    @Test
    fun aPausedTimerStaysOnTheList() {
        val paused = { down: Boolean, flags: Int -> LiveRow.of(flags, null, false, false, 0, 0, false, false, down, 5_000, "1:30", isPaused = true) }
        assertEquals(LiveRow(LiveKind.TIMER, short = "1:30"), paused(true, ongoing))
        assertEquals(LiveRow(LiveKind.STOPWATCH, short = "1:30"), paused(false, ongoing))
        assertNull("one that can be swiped away has ended", paused(true, 0))
    }

    private fun hex(b: ByteArray) = b.joinToString("") { "%02x".format(it) }

    private fun record(key: String, live: LiveRow?) = NotificationCodec.record(
        key, "com.example.dl", "Files", 7, null, 1_700_000_000_123, isOngoing = true, isSensitive = false, title = "big.zip", text = "34 %", actions = emptyList(), live = live,
    )

    /** The same bytes the Rust `notif::live::tests` read. */
    @Test
    fun theWireMatchesRust() {
        val now = 1_700_000_100_000
        val timer = record("b", LiveRow(LiveKind.TIMER, clockAtMs = now + 65_000, countsDown = true, short = "1 min"))
        val snapshot = NotificationSnapshot(true, listOf(record("a", null), timer, record("c", LiveRow(LiveKind.PROGRESS, permille = 340))))
        assertEquals(File("../../crates/conduit-protocol/testdata/notification_live.hex").readText().trim(), hex(NotificationCodec.encodeSnapshot(snapshot, now)))
    }

    /** An older computer stops reading behind the last record; one that is not running is byte for byte as before. */
    @Test
    fun itTravelsBehindEverythingElse() {
        val (plain, running) = listOf(null, LiveRow(LiveKind.PROGRESS, permille = 1)).map { NotificationCodec.encodeRecord(record("a", it), 0) }
        assertTrue(running.size > plain.size)
        assertArrayEquals(plain, running.copyOf(plain.size))
        val lists = listOf(null, LiveRow(LiveKind.OTHER)).map { NotificationCodec.encodeSnapshot(NotificationSnapshot(true, listOf(record("a", it), record("b", null))), 0) }
        assertArrayEquals(lists[0], lists[1].copyOf(lists[0].size))
    }

    @Test
    fun nothingOfItReachesALog() {
        assertFalse(record("a", LiveRow(LiveKind.OTHER, short = "Gate 12")).toString().contains("Gate"))
    }
}

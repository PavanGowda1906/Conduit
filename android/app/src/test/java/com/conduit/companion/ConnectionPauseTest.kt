package com.conduit.companion

import android.content.SharedPreferences
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.lang.reflect.Proxy

/** "Disconnect" lasts ten minutes, whatever happens to the process, the phone or its clock. */
class ConnectionPauseTest {
    private val min = 60_000L

    /** A phone whose clocks the test moves; [ConnectionPause] instances stand for processes. */
    private inner class Phone(var elapsed: Long = 5_000_000, var wall: Long = 1_800_000_000_000, var boot: Int? = 7) {
        val values = HashMap<String, Any?>()
        val prefs = fakePrefs(values)
        fun process() = ConnectionPause(PrefsPauseStore(prefs)) { PauseNow(elapsed, wall, boot) }
        fun pass(ms: Long) { elapsed += ms; wall += ms }
        fun restart(tookMs: Long) { wall += tookMs; elapsed = 20_000; boot = boot?.plus(1) }
    }

    private fun left(p: ConnectionPause): Long = (p.current() as? PauseState.Timed)?.anchor?.leftMs ?: 0

    @Test
    fun endsByItselfAfterTenMinutes() {
        val phone = Phone()
        val p = phone.process()
        assertFalse(p.isPaused)
        p.pauseForAWhile()
        assertEquals(10 * min, left(p))
        phone.pass(9 * min + 59_999)
        assertTrue(p.isPaused)
        phone.pass(1)
        assertFalse(p.isPaused)
        assertTrue("nothing is left on disk", phone.values.isEmpty())
    }

    @Test
    fun survivesAKilledProcess() {
        val phone = Phone()
        phone.process().pauseForAWhile()
        phone.pass(4 * min)
        val again = phone.process()
        assertEquals(6 * min, left(again))
        phone.pass(6 * min)
        assertFalse(phone.process().isPaused)
    }

    @Test
    fun aChangedClockChangesNothingWithinOneBoot() {
        for (jump in listOf(-86_400_000L, -min, min, 86_400_000L)) {
            val phone = Phone()
            phone.process().pauseForAWhile()
            phone.pass(3 * min)
            phone.wall += jump
            assertEquals(7 * min, left(phone.process()))
        }
    }

    @Test
    fun survivesARestart() {
        val phone = Phone()
        phone.process().pauseForAWhile()
        phone.pass(2 * min)
        phone.restart(tookMs = min)
        val p = phone.process()
        assertEquals(7 * min, left(p))
        // From here on the new boot's own clock counts.
        phone.wall -= 86_400_000
        phone.pass(7 * min - 1)
        assertTrue(p.isPaused)
        phone.pass(1)
        assertFalse(phone.process().isPaused)
    }

    @Test
    fun aRestartWithAWrongClockNeverMakesItLonger() {
        val back = Phone()
        back.process().pauseForAWhile()
        back.pass(min)
        back.restart(tookMs = -86_400_000)
        assertFalse("the clock went back: over", back.process().isPaused)

        // The clock stood still while the phone was off, but it has been up for 6 minutes since.
        val stuck = Phone()
        stuck.process().pauseForAWhile()
        stuck.restart(tookMs = 0)
        stuck.elapsed = 6 * min
        assertEquals(4 * min, left(stuck.process()))
    }

    @Test
    fun checkpointsBoundWhatAClockChangeBeforeARestartCanAdd() {
        val phone = Phone()
        val p = phone.process()
        p.pauseForAWhile()
        repeat(8) { phone.pass(min); p.checkpoint() }
        phone.wall -= 30_000
        phone.restart(tookMs = 0)
        assertTrue(left(phone.process()) <= 2 * min)
    }

    @Test
    fun anUnknownBootCountStillWorksAndNeverMakesItLonger() {
        val same = Phone(boot = null)
        same.process().pauseForAWhile()
        same.pass(4 * min)
        assertEquals(6 * min, left(same.process()))

        // Restarted: the monotonic clock is behind, or (up longer than before) it says nothing.
        val restarted = Phone(elapsed = 1_000, boot = null)
        restarted.process().pauseForAWhile()
        restarted.pass(min)
        restarted.restart(tookMs = 5 * min)
        assertEquals(4 * min, left(restarted.process()))

        val clockBack = Phone(boot = null)
        clockBack.process().pauseForAWhile()
        clockBack.wall -= min
        assertFalse(clockBack.process().isPaused)
    }

    @Test
    fun aMonotonicClockThatWentBackWithinOneBootEndsThePause() {
        val phone = Phone()
        phone.process().pauseForAWhile()
        phone.elapsed -= 1
        assertFalse(phone.process().isPaused)
    }

    @Test
    fun aDamagedRecordCannotPauseForLonger() {
        val phone = Phone()
        phone.process().pauseForAWhile()
        phone.values[PrefsPauseStore.KEY_LEFT] = Long.MAX_VALUE
        assertEquals(10 * min, left(phone.process()))
        phone.values[PrefsPauseStore.KEY_LEFT] = -5L
        assertFalse(phone.process().isPaused)
        phone.values[PrefsPauseStore.KEY_KIND] = 99
        assertFalse(phone.process().isPaused)
    }

    @Test
    fun stayDisconnectedLastsUntilReconnect() {
        val phone = Phone()
        phone.process().pauseForAWhile()
        phone.process().pauseUntilResumed()
        phone.pass(30L * 86_400_000)
        phone.restart(tookMs = -5)
        val p = phone.process()
        assertEquals(PauseState.UntilResumed, p.current())
        assertEquals(PauseState.UntilResumed, p.checkpoint())
        p.resume()
        assertFalse(phone.process().isPaused)
    }

    @Test
    fun aPauseOfAnOlderVersionStaysUntilResumed() {
        val phone = Phone()
        phone.values["connections_paused"] = true
        phone.values["wireless_enabled"] = true
        assertEquals(PauseState.UntilResumed, phone.process().current())
        assertFalse("the old key is gone", "connections_paused" in phone.values)
        assertEquals("nothing else is touched", true, phone.values["wireless_enabled"])
        phone.process().resume()
        assertFalse("and does not come back", phone.process().isPaused)

        val running = Phone()
        running.values["connections_paused"] = false
        assertFalse(running.process().isPaused)
    }

    @Test
    fun minutesRoundUpAndChangeOnTime() {
        assertEquals(10, PauseClock.minutesLeft(10 * min))
        assertEquals(9, PauseClock.minutesLeft(9 * min))
        assertEquals(10, PauseClock.minutesLeft(9 * min + 1))
        assertEquals(1, PauseClock.minutesLeft(1))
        for (l in listOf(1L, min, min + 1, 5 * min - 1, 10 * min)) {
            val after = l - PauseClock.nextChangeMs(l)
            assertEquals(PauseClock.minutesLeft(l) - 1, PauseClock.minutesLeft(after))
        }
    }

    private fun fakePrefs(values: HashMap<String, Any?>): SharedPreferences {
        lateinit var editor: SharedPreferences.Editor
        editor = Proxy.newProxyInstance(javaClass.classLoader, arrayOf(SharedPreferences.Editor::class.java)) { _, m, a ->
            when {
                m.name.startsWith("put") -> { values[a[0] as String] = a[1]; editor }
                m.name == "remove" -> { values.remove(a[0]); editor }
                m.name == "apply" -> null
                m.name == "commit" -> true
                else -> throw UnsupportedOperationException(m.name)
            }
        } as SharedPreferences.Editor
        return Proxy.newProxyInstance(javaClass.classLoader, arrayOf(SharedPreferences::class.java)) { _, m, a ->
            when {
                m.name == "contains" -> values.containsKey(a[0])
                m.name == "edit" -> editor
                m.name.startsWith("get") -> values[a[0]] ?: a[1]
                else -> throw UnsupportedOperationException(m.name)
            }
        } as SharedPreferences
    }
}

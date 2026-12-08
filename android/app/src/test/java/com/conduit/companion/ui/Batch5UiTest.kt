package com.conduit.companion.ui

import androidx.compose.foundation.interaction.FocusInteraction
import androidx.compose.foundation.interaction.PressInteraction
import androidx.compose.ui.geometry.Offset
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class Batch5UiTest {
    // ---- Task 15: refresh-rate boost

    private class Clock {
        var now = 0L
        val tasks = mutableListOf<Pair<Long, Runnable>>()
        val applied = mutableListOf<Boolean>()
        fun boost(linger: Long = 1_500) = MotionBoost(
            lingerMs = linger,
            now = { now },
            post = { d, r -> tasks += (now + d) to r },
            cancel = { r -> tasks.removeAll { it.second === r } },
            apply = { applied += it },
        )
        fun advanceTo(t: Long) {
            while (true) {
                val next = tasks.filter { it.first <= t }.minByOrNull { it.first } ?: break
                tasks.remove(next)
                now = next.first
                next.second.run()
            }
            now = t
        }
    }

    @Test
    fun highRateIsHeldOnlyWhileBoostedAndDropsAfterTheLinger() {
        val c = Clock()
        val b = c.boost()
        b.boost()
        assertTrue(b.isHigh)
        assertEquals(listOf(true), c.applied)
        c.advanceTo(1_000)
        b.boost() // extends to 2_500 without re-applying
        assertEquals(listOf(true), c.applied)
        c.advanceTo(2_000)
        assertTrue(b.isHigh)
        c.advanceTo(2_500)
        assertFalse(b.isHigh)
        assertEquals(listOf(true, false), c.applied)
        // Idle (e.g. the waiting screen's pulse): nothing re-applies the high rate.
        c.advanceTo(60_000)
        assertEquals(listOf(true, false), c.applied)
        assertTrue(c.tasks.isEmpty())
    }

    @Test
    fun stopDropsAtOnceAndCancelsTheTimer() {
        val c = Clock()
        val b = c.boost()
        b.boost()
        b.stop()
        assertFalse(b.isHigh)
        assertEquals(listOf(true, false), c.applied)
        assertTrue(c.tasks.isEmpty())
        b.stop()
        assertEquals(listOf(true, false), c.applied)
    }

    // ---- Task 15: hidden tabs keep their last status

    @Test
    fun hiddenTabKeepsTheValueItLastShowed() {
        val hold = TabHold("a")
        assertEquals("b", hold.pick(active = true, value = "b"))
        assertEquals("b", hold.pick(active = false, value = "c"))
        assertEquals("b", hold.pick(active = false, value = "d"))
        assertEquals("e", hold.pick(active = true, value = "e"))
    }

    // ---- Task 15: API 29 All Files Access row

    @Test
    fun filesRowIsHonestBelowAndroid11() {
        val q = CompanionStatus.filesAccessItem(sdkInt = 29, granted = false)
        assertFalse(q.granted)
        assertFalse(q.required) // nothing the user can grant; not a permanent attention badge
        assertTrue(q.subtitle.contains("Android 11"))
        val r = CompanionStatus.filesAccessItem(sdkInt = 30, granted = false)
        assertFalse(r.granted)
        assertTrue(r.required)
        val ok = CompanionStatus.filesAccessItem(sdkInt = 36, granted = true)
        assertTrue(ok.granted)
        assertEquals(AccessId.Files, ok.id)
    }

    // ---- R-73: press bookkeeping for the PressScale indication

    @Test
    fun pressTrackerFollowsOverlappingPresses() {
        val t = PressTracker(0.97f)
        val a = PressInteraction.Press(Offset.Zero)
        val b = PressInteraction.Press(Offset(1f, 1f))
        assertEquals(0.97f, t.on(a))
        assertNull(t.on(b)) // still pressed
        assertNull(t.on(PressInteraction.Release(a)))
        assertEquals(1f, t.on(PressInteraction.Cancel(b)))
        assertNull(t.on(FocusInteraction.Focus()))
        assertNull(t.on(PressInteraction.Release(a))) // unknown release: no change
    }
}

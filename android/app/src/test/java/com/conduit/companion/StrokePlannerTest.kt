package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class StrokePlannerTest {
    private fun p(x: Number, y: Number) = StrokePlanner.Point(x.toFloat(), y.toFloat())

    @Test
    fun dragIsOneChainWhoseSegmentsStartWhereTheLastEnded() {
        val s = StrokePlanner()
        val down = s.down(p(100, 500), nowMs = 1_000)
        assertNull(down.continuesId)
        assertTrue(down.willContinue)
        assertEquals(listOf(p(100, 500)), down.path)

        val m1 = s.move(listOf(p(100, 480), p(100, 460)), nowMs = 1_016)!!
        assertEquals(down.id, m1.continuesId)
        assertEquals(p(100, 500), m1.path.first())
        assertEquals(16, m1.durationMs)

        val m2 = s.move(listOf(p(100, 440)), nowMs = 1_030)!!
        assertEquals(m1.id, m2.continuesId)
        assertEquals(m1.path.last(), m2.path.first())

        val up = s.up(p(100, 430), nowMs = 1_040)!!
        assertEquals(m2.id, up.continuesId)
        assertFalse(up.willContinue)
        assertEquals(listOf(p(100, 440), p(100, 430)), up.path)
        assertFalse(s.isDown)
        assertNull(s.up(p(0, 0), nowMs = 1_050))
    }

    @Test
    fun aLiftIsOneMsSoAFlickKeepsItsVelocity() {
        val s = StrokePlanner()
        s.down(p(100, 1000), 0)
        s.move(listOf(p(100, 900)), 16)
        s.move(listOf(p(100, 800)), 32)
        // The Up arrives a slow round trip after the last move: the lift is still 1 ms, not 50.
        val up = s.up(p(100, 800), 200)!!
        assertEquals(1, up.durationMs)
        // An explicit hold (the wheel's) keeps the finger still before lifting.
        s.down(p(0, 0), 300)
        assertEquals(60, s.up(p(0, 0), 310, holdMs = 60)!!.durationMs)
    }

    @Test
    fun wheelPointsAreWholePixelsAndItsLiftHolds() {
        val strokes = StrokePlanner()
        val w = WheelPlanner(strokes, width = 1080f, height = 2408f, settleMs = 120, holdMs = 60)
        val segs = w.wheel(p(540.4, 1204.6), dx = 0f, dy = -144.37f, nowMs = 0)
        assertTrue(segs.all { seg -> seg.path.all { it.x == Math.round(it.x).toFloat() && it.y == Math.round(it.y).toFloat() } })
        val lift = w.settle(200)!!
        assertEquals(60, lift.durationMs)
        assertEquals(listOf(lift.path.first()), lift.path)
    }

    @Test
    fun tapIsADownAndAnUpInPlace() {
        val s = StrokePlanner()
        val down = s.down(p(10, 10), 0)
        val up = s.up(p(10, 10), 30)!!
        assertEquals(down.id, up.continuesId)
        assertEquals(listOf(p(10, 10)), up.path)
        assertTrue(up.durationMs >= 1)
    }

    @Test
    fun segmentsLastAtLeastOneMsAndAtMostTheCap() {
        val s = StrokePlanner(maxSegmentMs = 50)
        s.down(p(0, 0), 1_000)
        assertEquals(1, s.move(listOf(p(1, 1)), 1_000)!!.durationMs)
        // Held still for a second, then moved: the step is capped, not a second long.
        assertEquals(50, s.move(listOf(p(2, 2)), 2_000)!!.durationMs)
    }

    @Test
    fun stepsFollowRealTimeSoABurstCannotQueueUpLag() {
        val s = StrokePlanner(maxSegmentMs = 50, maxLagMs = 120)
        s.down(p(0, 0), 0)
        // Steady 8 ms moves play back at 8 ms each.
        val steady = (1..5).map { i -> s.move(listOf(p(i, i)), i * 8L)!!.durationMs }
        assertEquals(listOf(8L, 8L, 8L, 8L, 8L), steady)
        // A burst that arrives within one millisecond: every step is the 1 ms minimum.
        val burst = (6..30).map { i -> s.move(listOf(p(i, i)), 41)!!.durationMs }
        assertTrue(burst.all { it == 1L })
    }

    @Test
    fun aStillMoveIsDroppedAndAnUnmovedUpHoldsNoPath() {
        val s = StrokePlanner()
        s.down(p(5, 5), 0)
        assertNull(s.move(listOf(p(5, 5), p(5, 5)), 10))
        assertNull(s.move(emptyList(), 10))
    }

    @Test
    fun aCancelledChainRestartsAsAFreshStrokeWhereThePointerIs() {
        val s = StrokePlanner()
        val down = s.down(p(0, 0), 0)
        val m1 = s.move(listOf(p(0, 10)), 16)!!
        // A real finger touched the phone: Android cancelled the injected stroke.
        s.onCancelled(m1.id)
        assertFalse(s.isDown)
        val fresh = s.move(listOf(p(0, 20), p(0, 30)), 32)!!
        assertNull(fresh.continuesId)
        assertTrue(fresh.willContinue)
        assertEquals(listOf(p(0, 20), p(0, 30)), fresh.path)
        // A late cancel for the old chain does not break the new one.
        s.onCancelled(down.id)
        assertTrue(s.isDown)
        val next = s.move(listOf(p(0, 40)), 48)!!
        assertEquals(fresh.id, next.continuesId)
        assertEquals(p(0, 30), next.path.first())
    }

    @Test
    fun aNewDownStartsANewChainAndCancelLiftsInPlace() {
        val s = StrokePlanner()
        s.down(p(0, 0), 0)
        s.move(listOf(p(5, 5)), 16)
        val second = s.down(p(50, 50), 32)
        assertNull(second.continuesId)
        val lift = s.cancel(40)!!
        assertEquals(second.id, lift.continuesId)
        assertEquals(listOf(p(50, 50)), lift.path)
        assertFalse(lift.willContinue)
        assertNull(s.cancel(50))
    }

    @Test
    fun wheelHoldsOneFingerAndLiftsOnlyAfterItSettles() {
        val strokes = StrokePlanner()
        val w = WheelPlanner(strokes, width = 1000f, height = 2000f, edgeInset = 0.1f, settleMs = 120)
        val first = w.wheel(p(500, 1000), dx = 0f, dy = -150f, nowMs = 0)
        assertEquals(2, first.size)
        assertNull(first[0].continuesId)
        assertEquals(first[0].id, first[1].continuesId)
        assertEquals(p(500, 850), first[1].path.last())

        val second = w.wheel(p(500, 1000), 0f, -150f, nowMs = 40)
        assertEquals(1, second.size)
        assertEquals(first[1].id, second[0].continuesId)
        assertEquals(p(500, 700), second[0].path.last())

        // Too soon: the finger keeps resting, so Android sees no fling.
        assertNull(w.settle(100))
        val lift = w.settle(170)
        assertNotNull(lift)
        assertFalse(lift!!.willContinue)
        assertEquals(p(500, 700), lift.path.last())
        assertNull(w.settle(400))
    }

    @Test
    fun wheelStartsInsideTheSafeAreaAndRestartsBeforeLeavingTheScreen() {
        val strokes = StrokePlanner()
        val w = WheelPlanner(strokes, width = 1000f, height = 2000f, edgeInset = 0.1f)
        // Pointer at the very bottom edge (where a swipe up means Home): the finger starts inside.
        val start = w.wheel(p(500, 1999), 0f, -100f, 0)
        assertEquals(p(500, 1800), start[0].path.first())
        // Keep scrolling down until the finger would leave the top of the screen.
        val all = ArrayList<StrokePlanner.Segment>()
        var restart: List<StrokePlanner.Segment>? = null
        var t = 10L
        for (i in 0 until 30) {
            val segs = w.wheel(p(500, 1999), 0f, -100f, t)
            all += segs
            t += 10
            if (segs.size > 1) {
                restart = segs
                break
            }
        }
        val r = restart
        assertNotNull("a lift and a fresh down before leaving the screen", r)
        assertEquals(3, r!!.size)
        assertFalse(r[0].willContinue)
        assertNull(r[1].continuesId)
        assertEquals(p(500, 1800), r[1].path.first())
        assertTrue(all.all { seg -> seg.path.all { it.y >= 0f && it.y <= 1999f } })
    }

    @Test
    fun aLivePointerTakesOverFromTheWheel() {
        val strokes = StrokePlanner()
        val w = WheelPlanner(strokes, 1000f, 2000f)
        w.wheel(p(500, 1000), 0f, -100f, 0)
        w.abandon()
        val down = strokes.down(p(10, 10), 20)
        assertNull(down.continuesId)
        assertNull(w.settle(1_000))
    }
}

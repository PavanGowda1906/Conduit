package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class BitrateGovernorTest {
    private var now = 0L
    private val clock = { now }

    @Test
    fun cutsQuicklyUnderPressureAndClimbsBackInSmallSteps() {
        val g = BitrateGovernor(10_000_000, clock)
        assertNull(g.onFrameQueued(1, dropped = false))
        assertEquals(7_000_000, g.onFrameQueued(BitrateGovernor.PRESSURE_FRAMES, dropped = false))
        assertNull("one cut per interval", g.onFrameQueued(9, dropped = true))
        now += BitrateGovernor.CUT_INTERVAL_MS
        assertEquals(4_900_000, g.onFrameQueued(1, dropped = true))

        now += BitrateGovernor.CALM_MS - 1
        assertNull(g.onFrameQueued(0, dropped = false))
        now += 1
        assertEquals(5_900_000, g.onFrameQueued(0, dropped = false))
        assertNull(g.onFrameQueued(0, dropped = false))
        repeat(20) {
            now += BitrateGovernor.RAISE_INTERVAL_MS
            g.onFrameQueued(0, dropped = false)
        }
        assertEquals(10_000_000, g.current)
        now += BitrateGovernor.RAISE_INTERVAL_MS
        assertNull(g.onFrameQueued(0, dropped = false))
    }

    @Test
    fun neverLeavesTheFloorOrTheProtocolLimits() {
        val g = BitrateGovernor(10_000_000, clock)
        repeat(30) {
            now += BitrateGovernor.CUT_INTERVAL_MS
            g.onFrameQueued(10, dropped = true)
        }
        assertEquals(2_000_000, g.current)
        val small = BitrateGovernor(MediaWire.MIN_BITRATE, clock)
        assertNull(small.onFrameQueued(10, dropped = true))
        assertEquals(MediaWire.MIN_BITRATE, small.current)
    }

    @Test
    fun aNewRequestMovesTheTargetButNotAroundACut() {
        val g = BitrateGovernor(8_000_000, clock)
        assertEquals(4_000_000, g.retarget(4_000_000))
        assertEquals(8_000_000, g.retarget(8_000_000))
        val cut = g.onFrameQueued(9, dropped = true)!!
        assertEquals("the same request (a zoom change) keeps the cut", cut, g.retarget(8_000_000))
        assertEquals(cut, g.retarget(12_000_000))
        assertEquals(3_000_000, g.retarget(3_000_000))
    }

    @Test
    fun keyframeRequestsAreMerged() {
        val t = KeyframeThrottle(clock, minGapMs = 250)
        assertEquals(0L, t.request())
        now += 100
        assertEquals(150L, t.request())
        assertNull(t.request())
        now += 150
        t.served()
        now += 249
        assertEquals(1L, t.request())
        now += 1
        t.served()
        now += 250
        assertEquals(0L, t.request())
    }

    @Test
    fun parameterSetsAreFoundWithoutScanningThePicture() {
        val sps = byteArrayOf(0, 0, 0, 1, 0x67, 1, 2)
        val aud = byteArrayOf(0, 0, 0, 1, 0x09, 0x10)
        val idr = byteArrayOf(0, 0, 0, 1, 0x65, 9, 9)
        val p = byteArrayOf(0, 0, 1, 0x41, 9, 9)
        assertTrue(MediaWire.leadsWithSps(sps + idr))
        assertTrue(MediaWire.leadsWithSps(aud + sps + idr))
        assertFalse(MediaWire.leadsWithSps(idr))
        assertFalse(MediaWire.leadsWithSps(p + sps))
        assertFalse(MediaWire.leadsWithSps(ByteArray(3)))
    }
}

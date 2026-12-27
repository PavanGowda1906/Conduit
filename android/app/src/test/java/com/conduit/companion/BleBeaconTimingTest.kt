package com.conduit.companion

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class BleBeaconTimingTest {
    @Test
    fun rotatesOneSecondAfterTheNextSlotBoundary() {
        val slotMs = BleWire.SLOT_SECONDS * 1000
        assertEquals(slotMs + 1000, BleBeaconTiming.untilNextSlotMs(0))
        assertEquals(1000 + 1000L, BleBeaconTiming.untilNextSlotMs(slotMs * 5 - 1000))
        // The token changes with the slot, so the advert restarts after the boundary, never before.
        val now = slotMs * 7 + 123
        val next = now + BleBeaconTiming.untilNextSlotMs(now)
        assertEquals(BleWire.slot(now / 1000) + 1, BleWire.slot(next / 1000))
    }

    @Test
    fun longReadsReturnTheRestFromTheOffset() {
        val answer = ByteArray(144) { it.toByte() }
        assertArrayEquals(answer, BleBeaconTiming.readSlice(answer, 0))
        assertArrayEquals(answer.copyOfRange(22, 144), BleBeaconTiming.readSlice(answer, 22))
        assertEquals(0, BleBeaconTiming.readSlice(answer, 144)?.size)
        assertNull(BleBeaconTiming.readSlice(answer, 145))
        assertNull(BleBeaconTiming.readSlice(answer, -1))
    }
}

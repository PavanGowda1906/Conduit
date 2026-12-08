package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class TelemetryStateTest {
    @Test
    fun batteryBroadcastValuesMapToWireState() {
        val s = BatteryReader.fromValues(level = 42, scale = 100, status = 2, plugged = 4, tempTenthsC = 315)
        assertEquals(BatteryState(42, true, ChargeSource.Wireless, 315), s)
        assertEquals(ChargeSource.Usb, BatteryReader.fromValues(1, 2, 5, 2, 0).chargeSource)
        assertEquals(50, BatteryReader.fromValues(1, 2, 5, 2, 0).levelPct)
        assertEquals(ChargeSource.Ac, BatteryReader.fromValues(10, 100, 2, 1, 0).chargeSource)
        assertEquals(ChargeSource.None, BatteryReader.fromValues(10, 100, 3, 0, 0).chargeSource)
        assertFalse(BatteryReader.fromValues(10, 100, 3, 0, 0).isCharging)
        assertEquals(0, BatteryReader.fromValues(-1, 100, 3, 0, 0).levelPct)
        assertEquals(100, BatteryReader.fromValues(500, 100, 3, 0, 0).levelPct)
        assertEquals(Short.MAX_VALUE.toInt(), BatteryReader.fromValues(1, 100, 3, 0, 99_999).tempTenthsC)
    }

    @Test
    fun batteryGateThrottlesAndIgnoresTemperatureOnlyChanges() {
        val gate = BatteryPushGate(2_000)
        val a = BatteryState(80, false, ChargeSource.None, 300)
        assertEquals(0L, gate.offer(a, 10_000)) // first value pushes immediately
        assertEquals(-1L, gate.offer(a.copy(tempTenthsC = 350), 10_100)) // temperature only
        val b = a.copy(levelPct = 79)
        assertEquals(1_500L, gate.offer(b, 10_500)) // too soon: re-offer later
        assertEquals(0L, gate.offer(b, 12_000)) // trailing push
        assertEquals(-1L, gate.offer(b, 12_001))
        assertEquals(0L, gate.offer(b.copy(isCharging = true, chargeSource = ChargeSource.Usb), 20_000))
    }

    @Test
    fun callTrackerRemembersDirectionWithoutNumbers() {
        val t = CallTracker()
        assertFalse(t.update(CallPhase.Idle, 1))
        assertTrue(t.update(CallPhase.Ringing, 100))
        assertTrue(t.isIncoming)
        assertEquals(100L, t.sinceMs)
        assertTrue(t.update(CallPhase.OffHook, 200)) // answered: still incoming
        assertTrue(t.isIncoming)
        assertTrue(t.update(CallPhase.Idle, 300))
        assertFalse(t.isIncoming)
        assertEquals(0L, t.sinceMs)
        assertTrue(t.update(CallPhase.OffHook, 400)) // outgoing call
        assertFalse(t.isIncoming)
        t.reset()
        assertEquals(CallPhase.Idle, t.phase)
    }

    @Test
    fun callTrackerPublishesOneImmutableSnapshot() {
        // R-66: readers take one value; an update replaces it, never mutates it.
        val t = CallTracker()
        t.update(CallPhase.Ringing, 100)
        val seen = t.current
        t.update(CallPhase.OffHook, 200)
        assertEquals(CallTracker.Call(CallPhase.Ringing, true, 100), seen)
        assertEquals(CallTracker.Call(CallPhase.OffHook, true, 200), t.current)
    }

    @Test
    fun mediaStyleDetection() {
        assertTrue(NotificationFilter.isMediaStyle("android.app.Notification\$MediaStyle", false))
        assertTrue(NotificationFilter.isMediaStyle(null, true))
        assertFalse(NotificationFilter.isMediaStyle("android.app.Notification\$MessagingStyle", false))
        assertFalse(NotificationFilter.isMediaStyle(null, false))
    }

    @Test
    fun callStateOffByDefaultShape() {
        val off = CallState.OFF
        assertFalse(off.enabled)
        assertFalse(off.canControl)
        assertEquals(CallPhase.Idle, off.phase)
    }
}

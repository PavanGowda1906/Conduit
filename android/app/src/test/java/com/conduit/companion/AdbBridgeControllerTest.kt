package com.conduit.companion

import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class AdbBridgeControllerTest {
    private val pushes = mutableListOf<AdbBridgeStatus>()

    private fun controller(
        store: AdbBridgeStore = InMemoryAdbBridgeStore(),
        maxSessions: Int = 2,
    ) = AdbBridgeController(store, maxSessions) { pushes += it }

    /** A real session over dummy streams; only its lifecycle matters here. */
    private fun session(): AdbBridgeSession {
        val key = ByteArray(32) { 1 }
        val shared = ByteArray(32) { 2 }
        val aead = AeadSession.derive(key, shared, ByteArray(16) { 3 }, ByteArray(16) { 4 }, AeadRole.SERVER)
        return AdbBridgeSession(
            aead, ByteArrayInputStream(ByteArray(0)), ByteArrayOutputStream(),
            policy = { AdbBridgeStatus.DISABLED },
            connect = { throw AssertionError("must not connect") },
        )
    }

    @Test
    fun `starts off and needs the switch before arming`() {
        val c = controller()
        assertEquals(AdbBridgeStatus.DISABLED, c.status())
        val e = assertThrows(DeviceException::class.java) { c.arm(50000) }
        assertEquals(Rpc.STATUS_CONFLICT, e.status)
        assertEquals(AdbBridgeStatus.DISABLED, c.status())
        assertTrue(pushes.isEmpty())
    }

    @Test
    fun `enable then arm stores the port and pushes each change once`() {
        val store = InMemoryAdbBridgeStore()
        val c = controller(store)
        assertEquals(AdbBridgeStatus(enabled = true), c.setEnabled(true))
        assertEquals(AdbBridgeStatus(true, 64946), c.arm(64946))
        assertEquals(AdbBridgeStatus(true, 64946), store.load())
        // Repeating an unchanged state is not a change.
        c.setEnabled(true)
        c.arm(64946)
        assertEquals(listOf(AdbBridgeStatus(enabled = true), AdbBridgeStatus(true, 64946)), pushes)
    }

    /** 5555 is shared with Shizuku: the Mac arms it so one plug-in after a reboot serves both. */
    @Test
    fun `the shared Shizuku port can be armed`() {
        val c = controller()
        c.setEnabled(true)
        assertEquals(AdbBridgeStatus(true, AdbBridgeWire.SHARED_ADB_PORT), c.arm(AdbBridgeWire.SHARED_ADB_PORT))
    }

    @Test
    fun `a port outside the dynamic range is a bad request`() {
        val c = controller()
        c.setEnabled(true)
        for (p in intArrayOf(5037, 5554, 5556, 27777, 49151, 0, 70000)) {
            val e = assertThrows(DeviceException::class.java) { c.arm(p) }
            assertEquals(Rpc.STATUS_BAD_REQUEST, e.status)
        }
        assertFalse(c.status().hasArmedPort)
    }

    @Test
    fun `switching off forgets the port and closes every session`() {
        val c = controller()
        c.setEnabled(true)
        c.arm(50000)
        val a = session().also(c::register)
        val off = c.setEnabled(false)
        assertEquals(AdbBridgeStatus.DISABLED, off)
        assertTrue(a.isClosed)
        assertEquals(0, c.sessionCount)
    }

    @Test
    fun `disarm keeps the switch on, forgets the port and closes sessions`() {
        val c = controller()
        c.setEnabled(true)
        c.arm(50000)
        val a = session().also(c::register)
        assertEquals(AdbBridgeStatus(enabled = true), c.disarm())
        assertTrue(a.isClosed)
    }

    @Test
    fun `re-arming to a different port closes sessions forwarding to the old one`() {
        val c = controller()
        c.setEnabled(true)
        c.arm(50000)
        val a = session().also(c::register)
        c.arm(50000)
        assertFalse("same port keeps sessions", a.isClosed)
        c.arm(50001)
        assertTrue(a.isClosed)
    }

    /** Unpair / re-pair: sessions close, the port is forgotten and the switch goes off, on disk. */
    @Test
    fun `revoke closes sessions, clears the port and turns the switch off`() {
        val store = InMemoryAdbBridgeStore()
        val c = controller(store)
        c.setEnabled(true)
        c.arm(64946)
        val a = session().also(c::register)
        val b = session().also(c::register)
        assertEquals(AdbBridgeStatus.DISABLED, c.revoke())
        assertTrue(a.isClosed)
        assertTrue(b.isClosed)
        assertEquals(0, c.sessionCount)
        assertEquals(AdbBridgeStatus.DISABLED, store.load())
        assertEquals(AdbBridgeStatus.DISABLED, pushes.last())
    }

    @Test
    fun `pause closes sessions but keeps settings`() {
        val c = controller()
        c.setEnabled(true)
        c.arm(50000)
        val a = session().also(c::register)
        c.closeAllSessions()
        assertTrue(a.isClosed)
        assertEquals(AdbBridgeStatus(true, 50000), c.status())
    }

    @Test
    fun `the oldest session is evicted at the cap`() {
        val c = controller(maxSessions = 2)
        val a = session().also(c::register)
        val b = session().also(c::register)
        val d = session().also(c::register)
        assertTrue(a.isClosed)
        assertFalse(b.isClosed)
        assertFalse(d.isClosed)
        assertEquals(2, c.sessionCount)
    }

    @Test
    fun `closed sessions are pruned and unregister removes`() {
        val c = controller(maxSessions = 2)
        val a = session().also(c::register)
        a.close()
        c.unregister(a)
        assertEquals(0, c.sessionCount)
    }

    /** A hand-edited or corrupt store must never become a forwarding target. */
    @Test
    fun `a store that throws on load reads as off`() {
        val broken = object : AdbBridgeStore {
            override fun load(): AdbBridgeStatus = AdbBridgeStatus(false, 5555)
            override fun save(status: AdbBridgeStatus) = Unit
            override fun loadUserRevoked() = false
            override fun saveUserRevoked(revoked: Boolean) = Unit
        }
        assertEquals(AdbBridgeStatus.DISABLED, controller(broken).status())
    }

    @Test
    fun `unavailable backend answers 503`() {
        val e = assertThrows(DeviceException::class.java) { AdbBridgeBackend.Unavailable.setEnabled(true) }
        assertEquals(Rpc.STATUS_UNAVAILABLE, e.status)
        assertEquals(AdbBridgeStatus.DISABLED, AdbBridgeBackend.Unavailable.status())
    }

    // MARK: Reboot

    /** adbd's TCP port is gone after a reboot: the phone must stop claiming it is armed. */
    @Test
    fun `a port armed during an earlier boot is dropped`() {
        val armed = AdbBridgeStatus(true, 64946)
        assertEquals(AdbBridgeStatus(enabled = true), AdbBridgeBoot.reconcile(armed, armedBoot = 41, currentBoot = 42))
        assertEquals(armed, AdbBridgeBoot.reconcile(armed, armedBoot = 42, currentBoot = 42))
    }

    @Test
    fun `the switch survives a reboot, only the port goes`() {
        val after = AdbBridgeBoot.reconcile(AdbBridgeStatus(true, 50000), armedBoot = 1, currentBoot = 2)
        assertTrue(after.enabled)
        assertFalse(after.hasArmedPort)
    }

    @Test
    fun `an unknown boot count keeps the port`() {
        val armed = AdbBridgeStatus(true, 50000)
        assertEquals(armed, AdbBridgeBoot.reconcile(armed, armedBoot = null, currentBoot = 7))
        assertEquals(armed, AdbBridgeBoot.reconcile(armed, armedBoot = 7, currentBoot = null))
    }

    @Test
    fun `nothing to drop when not armed`() {
        assertEquals(AdbBridgeStatus.DISABLED, AdbBridgeBoot.reconcile(AdbBridgeStatus.DISABLED, 1, 2))
        assertEquals(AdbBridgeStatus(enabled = true), AdbBridgeBoot.reconcile(AdbBridgeStatus(enabled = true), 1, 2))
    }

    /** The phone's kill switch is revoke(): sessions close and the Mac is told, in one call. */
    @Test
    fun `the phone kill switch drops sessions and notifies the Mac`() {
        val c = controller()
        c.setEnabled(true)
        c.arm(64946)
        val live = session().also(c::register)
        pushes.clear()
        c.revoke()
        assertTrue(live.isClosed)
        assertEquals(listOf(AdbBridgeStatus.DISABLED), pushes)
    }

    // ---- R-57

    @Test
    fun `status reads do not wait on a slow store write`() {
        val saving = java.util.concurrent.CountDownLatch(1)
        val release = java.util.concurrent.CountDownLatch(1)
        val store = object : AdbBridgeStore {
            override fun load() = AdbBridgeStatus.DISABLED
            override fun save(status: AdbBridgeStatus) {
                saving.countDown()
                release.await(5, java.util.concurrent.TimeUnit.SECONDS)
            }
            override fun loadUserRevoked() = false
            override fun saveUserRevoked(revoked: Boolean) = Unit
        }
        val c = controller(store)
        val writer = Thread { c.setEnabled(true) }.apply { start() }
        assertTrue(saving.await(2, java.util.concurrent.TimeUnit.SECONDS))
        val t0 = System.nanoTime()
        val seen = c.status()
        val ms = (System.nanoTime() - t0) / 1_000_000
        assertTrue("status() waited $ms ms", ms < 500)
        assertTrue(seen.enabled)
        assertEquals(0, c.sessionCount)
        release.countDown()
        writer.join(2_000)
    }

    @Test
    fun `session count changes are announced`() {
        var announced = 0
        val c = AdbBridgeController(InMemoryAdbBridgeStore(), 2, onSessionsChanged = { announced++ })
        val s = session()
        c.register(s)
        assertEquals(1, announced)
        c.unregister(s)
        assertEquals(2, announced)
        c.unregister(s) // already gone: no announcement
        assertEquals(2, announced)
    }

    @Test
    fun `phone kill switch latches until the user allows it again (F-18)`() {
        val store = InMemoryAdbBridgeStore(AdbBridgeStatus(true, 50000))
        val c = controller(store)
        val s = session()
        c.register(s)
        assertEquals(AdbBridgeStatus.DISABLED, c.userTurnOff())
        assertTrue(s.isClosed)
        assertTrue(c.isUserRevoked)
        assertTrue(store.loadUserRevoked())
        // The Mac can neither switch it on nor arm, on any route.
        assertEquals(Rpc.STATUS_CONFLICT, assertThrows(DeviceException::class.java) { c.setEnabled(true) }.status)
        assertEquals(Rpc.STATUS_CONFLICT, assertThrows(DeviceException::class.java) { c.arm(50001) }.status)
        assertEquals(AdbBridgeStatus.DISABLED, c.status())
        // Turning it off again from the Mac is still fine.
        assertEquals(AdbBridgeStatus.DISABLED, c.setEnabled(false))
        // The latch survives a restart (a new controller over the same store).
        val restarted = controller(store)
        assertTrue(restarted.isUserRevoked)
        assertThrows(DeviceException::class.java) { restarted.setEnabled(true) }
        // Only the phone clears it; arming still comes from the Mac.
        assertEquals(AdbBridgeStatus(true, null), restarted.userAllow())
        assertFalse(store.loadUserRevoked())
        assertEquals(AdbBridgeStatus(true, 50002), restarted.arm(50002))
    }

    @Test
    fun `unpair and re-pair revoke without latching`() {
        val store = InMemoryAdbBridgeStore(AdbBridgeStatus(true, 50000))
        val c = controller(store)
        c.revoke()
        assertFalse(c.isUserRevoked)
        assertEquals(AdbBridgeStatus(true, null), c.setEnabled(true))
    }
}

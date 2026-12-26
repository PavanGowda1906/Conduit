package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.EOFException
import java.net.InetAddress
import java.net.SocketException
import java.net.SocketTimeoutException

/** Coming back to the same computer quickly: what is announced, counted, revived and shown. */
class LinkResilienceTest {
    @Test
    fun onlyRealAddressChangesAreAnnouncedAgain() {
        val t = LanChangeTracker()
        t.start(setOf("wlan0|10.0.0.5"))
        assertFalse("a renewed lease is not news", t.settle(setOf("wlan0|10.0.0.5")))
        assertTrue(t.settle(setOf("wlan0|10.0.0.9")))
        assertTrue("hotspot came up", t.settle(setOf("wlan0|10.0.0.9", "ap0|192.168.43.1")))
        assertFalse(t.settle(setOf("wlan0|10.0.0.9", "ap0|192.168.43.1")))
        // Wi-Fi dropped and came back with the same lease within one burst of callbacks.
        t.networkLost()
        assertTrue(t.settle(setOf("wlan0|10.0.0.9", "ap0|192.168.43.1")))
        assertFalse(t.settle(setOf("wlan0|10.0.0.9", "ap0|192.168.43.1")))
    }

    @Test
    fun lanAddressKeysIgnoreCellularAndRotatingIpv6() {
        fun iface(name: String, vararg ips: String, up: Boolean = true) =
            NetworkAddressHelper.InterfaceSnapshot(name, up, false, ips.map { InetAddress.getByName(it) })
        val keys = NetworkAddressHelper.lanAddressKeys(
            listOf(
                iface("wlan0", "192.168.1.4", "fd00::1"),
                iface("rmnet0", "10.9.9.9"),
                iface("tun0", "10.8.0.2"),
                iface("eth0", "fd00::2", "fd00::3"),
                iface("ap0", "192.168.43.1", up = false),
            ),
        )
        assertEquals(setOf("wlan0|192.168.1.4", "eth0|v6"), keys)
    }

    @Test
    fun aComputerThatWentAwayIsNotAWrongKey() {
        assertFalse(HandshakeFailure.counts(EOFException("connection closed")))
        assertFalse(HandshakeFailure.counts(SocketTimeoutException("read timed out")))
        assertFalse(HandshakeFailure.counts(SocketException("reset")))
        assertTrue(HandshakeFailure.counts(AuthException(Auth.ERR_BAD_PROOF, "bad proof")))
        assertTrue(HandshakeFailure.counts(ProtocolException("bad magic")))
    }

    @Test
    fun aSilentPeerCostsNoKeyPair() {
        // The handshake is only set up after a hello arrived: its nonce check is not even reached.
        assertThrows(EOFException::class.java) {
            SessionAuth.accept(ByteArray(32), ByteArrayInputStream(ByteArray(0)), ByteArrayOutputStream(), ByteArray(0))
        }
    }

    @Test
    fun revivalRespectsTheUser() {
        assertTrue(RevivalPolicy.shouldRevive(running = false, userDisabled = false, paired = true))
        assertFalse(RevivalPolicy.shouldRevive(running = true, userDisabled = false, paired = true))
        assertFalse(RevivalPolicy.shouldRevive(running = false, userDisabled = true, paired = true))
        assertFalse(RevivalPolicy.shouldRevive(running = false, userDisabled = false, paired = false))

        assertTrue(RevivalPolicy.shouldStartOnBoot(userDisabled = false, paired = true, wireless = true))
        assertFalse(RevivalPolicy.shouldStartOnBoot(userDisabled = false, paired = true, wireless = false))
        assertFalse(RevivalPolicy.shouldStartOnBoot(userDisabled = true, paired = true, wireless = true))

        // startForegroundService() promised a foreground start: never serve on without it.
        assertFalse(RevivalPolicy.mayServeUnpromoted(startedForForeground = true, listenerBound = true))
        assertFalse(RevivalPolicy.mayServeUnpromoted(startedForForeground = false, listenerBound = false))
        assertTrue(RevivalPolicy.mayServeUnpromoted(startedForForeground = false, listenerBound = true))
    }

    private fun session() = CompanionSession(
        ByteArrayInputStream(ByteArray(0)), ByteArrayOutputStream(), authenticate = { error("unused") },
    )

    @Test
    fun aRouteChangeNeverShowsDisconnected() {
        var now = 0L
        val reg = SessionRegistry { now }
        assertNull(reg.shownRouteIsLan())
        val usb = session()
        reg.install(usb, isLan = false, token = reg.token(), paused = false, running = true)
        assertEquals(false, reg.shownRouteIsLan())

        reg.clear(usb) // cable out
        assertFalse(reg.isClientConnected)
        now += 900
        assertEquals("still the last route while the computer dials", false, reg.shownRouteIsLan())
        val lan = session()
        reg.install(lan, isLan = true, token = reg.token(), paused = false, running = true)
        assertEquals(true, reg.shownRouteIsLan())

        reg.clear(lan) // nobody came back
        now += SessionRegistry.RECONNECT_GRACE_MS
        assertNull(reg.shownRouteIsLan())
    }

    @Test
    fun endingItOnPurposeShowsAtOnce() {
        val reg = SessionRegistry { 0L }
        val s = session()
        reg.install(s, isLan = true, token = reg.token(), paused = false, running = true)
        reg.revokeAndDetach()
        assertNull(reg.shownRouteIsLan())
        // The session's own thread cleans up later and must not bring the route back.
        reg.clear(s)
        assertNull(reg.shownRouteIsLan())

        val lan = session()
        reg.install(lan, isLan = true, token = reg.token(), paused = false, running = true)
        reg.clear(lan)
        reg.detachLan() // Wireless Mode turned off within the grace
        assertNull(reg.shownRouteIsLan())
    }

    @Test
    fun aReplacedSessionLeavesNoTrace() {
        val reg = SessionRegistry { 0L }
        val stale = session()
        val next = session()
        reg.install(stale, isLan = false, token = reg.token(), paused = false, running = true)
        reg.install(next, isLan = true, token = reg.token(), paused = false, running = true)
        reg.clear(stale)
        assertEquals(true, reg.shownRouteIsLan())
        assertTrue(reg.current === next)
    }
}

package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.net.InetAddress

class LanAccessGuardTest {
    @Test
    fun acceptsOnlyPrivateLinkLocalAndLoopbackSources() {
        val allowed = listOf(
            "127.0.0.1",
            "127.0.1.5",
            "10.0.0.2",
            "172.16.0.1",
            "172.31.255.254",
            "192.168.43.15",
            "169.254.10.20",
            "::1",
            "fc00::1",
            "fd12:3456:789a::1",
            "fe80::1",
        )
        for (ip in allowed) {
            assertTrue("expected allowed: $ip", LanAccessGuard.isAllowedSource(InetAddress.getByName(ip)))
        }

        val rejected = listOf(
            "0.0.0.0",
            "8.8.8.8",
            "1.1.1.1",
            "172.15.255.255",
            "172.32.0.1",
            "100.64.0.1",
            "224.0.0.1",
            "::",
            "2001:4860:4860::8888",
            "ff02::1",
        )
        for (ip in rejected) {
            assertFalse("expected rejected: $ip", LanAccessGuard.isAllowedSource(InetAddress.getByName(ip)))
        }
        assertFalse(LanAccessGuard.isAllowedSource(null))
    }

    /** Admits and releases at once (a finished handshake). */
    private fun LanAccessGuard.once(a: InetAddress) = admit(a).also { releaseUnauthSlot(it.second) }.first

    @Test
    fun capsUnauthHandshakesPerSourceAndOverallWhileLoopbackRemainsUnaffected() {
        // F-09: one peer can hold at most two slots, so it can never take all of them.
        val guard = LanAccessGuard(maxConcurrentUnauth = 4)
        val peer = InetAddress.getByName("192.168.1.10")
        val mac = InetAddress.getByName("192.168.1.20")
        val loopback = InetAddress.getByName("127.0.0.1")

        val p1 = guard.admit(peer)
        val p2 = guard.admit(peer)
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, p1.first)
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, p2.first)
        assertEquals(LanAccessGuard.AdmitResult.REJECT_TOO_MANY_CONCURRENT, guard.tryAdmit(peer))
        // The paired Mac still gets in (control and bridge at once).
        val m1 = guard.admit(mac)
        val m2 = guard.admit(mac)
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, m1.first)
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, m2.first)
        assertEquals(4, guard.inFlightCountForTest())
        // Global cap.
        assertEquals(LanAccessGuard.AdmitResult.REJECT_TOO_MANY_CONCURRENT, guard.tryAdmit(InetAddress.getByName("192.168.1.30")))
        assertEquals(LanAccessGuard.AdmitResult.LOOPBACK, guard.tryAdmit(loopback))

        guard.releaseUnauthSlot(p1.second)
        guard.releaseUnauthSlot(p1.second) // released twice: counted once
        assertEquals(3, guard.inFlightCountForTest())
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.once(peer))
    }

    @Test
    fun aReleaseFromBeforeClearIsIgnored() {
        val guard = LanAccessGuard()
        val peer = InetAddress.getByName("192.168.1.10")
        val stale = guard.admit(peer).second
        guard.clear()
        val fresh = guard.admit(peer)
        guard.releaseUnauthSlot(stale)
        assertEquals(1, guard.inFlightCountForTest())
        guard.releaseUnauthSlot(fresh.second)
        assertEquals(0, guard.inFlightCountForTest())
    }

    @Test
    fun perIpExponentialLockoutDoublesUpToFifteenMinutesAndResetsOnAuthSuccess() {
        var now = 1_000L
        val guard = LanAccessGuard(clockMs = { now })
        val attacker = InetAddress.getByName("192.168.43.88")
        val bystander = InetAddress.getByName("192.168.43.99")

        repeat(4) {
            assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.once(attacker))
            guard.recordFailure(attacker)
        }
        // Still permitted before 5th failure.
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.once(attacker))

        // 5th failure triggers 30s lockout.
        guard.recordFailure(attacker)
        assertEquals(LanAccessGuard.AdmitResult.REJECT_LOCKED_OUT, guard.tryAdmit(attacker))
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.once(bystander))

        now += 29_999L
        assertEquals(LanAccessGuard.AdmitResult.REJECT_LOCKED_OUT, guard.tryAdmit(attacker))
        now += 1L
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.once(attacker))

        // 6th failure -> 60s lockout.
        guard.recordFailure(attacker)
        now += 59_000L
        assertEquals(LanAccessGuard.AdmitResult.REJECT_LOCKED_OUT, guard.tryAdmit(attacker))
        now += 1_000L
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.once(attacker))

        // Multiple further failures cap at 15 min (900_000 ms).
        repeat(10) { guard.recordFailure(attacker) }
        now += 899_999L
        assertEquals(LanAccessGuard.AdmitResult.REJECT_LOCKED_OUT, guard.tryAdmit(attacker))
        now += 1L
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.once(attacker))

        // Successful auth clears backoff completely.
        guard.recordSuccess(attacker)
        repeat(4) { guard.recordFailure(attacker) }
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.once(attacker))
    }

    private fun ip(s: String) = InetAddress.getByName(s)

    /** A handshake that ends without a proof. */
    private fun LanAccessGuard.silent(a: InetAddress) = once(a).also { recordIncomplete(a) }

    @Test
    fun silentPeersCannotTakeTheSlotsOfTheComputerThatWasHereLast() {
        val guard = LanAccessGuard(clockMs = { 0L })
        val computer = ip("192.168.1.20")
        guard.recordSuccess(computer)
        // One machine with many link-local addresses opens as many silent connections as it can.
        val held = (1..8).flatMap { n -> List(2) { guard.admit(ip("fe80::$n")) } }.mapNotNull { it.second }
        assertEquals(LanAccessGuard.DEFAULT_MAX_CONCURRENT_UNAUTH - 2, held.size)
        // Control and bridge both get in, and no more than that.
        val first = guard.admit(computer)
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, first.first)
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.tryAdmit(computer))
        assertEquals(LanAccessGuard.AdmitResult.REJECT_TOO_MANY_CONCURRENT, guard.tryAdmit(computer))
        assertEquals(LanAccessGuard.DEFAULT_MAX_CONCURRENT_UNAUTH, guard.inFlightCountForTest())
        // The freed slot stays the computer's.
        guard.releaseUnauthSlot(first.second)
        assertEquals(LanAccessGuard.AdmitResult.REJECT_TOO_MANY_CONCURRENT, guard.tryAdmit(ip("fe80::9")))
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.tryAdmit(computer))
        // Unpairing forgets the address.
        guard.clear()
        assertEquals(8, (1..8).flatMap { n -> List(2) { guard.tryAdmit(ip("fe80::$n")) } }
            .count { it == LanAccessGuard.AdmitResult.LAN_PERMIT })
        assertEquals(LanAccessGuard.AdmitResult.REJECT_TOO_MANY_CONCURRENT, guard.tryAdmit(computer))
    }

    @Test
    fun theReservedSlotIsNoWayAroundTheLockout() {
        var now = 0L
        val guard = LanAccessGuard(maxTrackedIps = 2, clockMs = { now })
        val computer = ip("192.168.1.20")
        guard.recordSuccess(computer)
        // Lockouts of other addresses fill the table; the computer still gets in.
        for (n in 1..2) repeat(5) { guard.recordFailure(ip("10.0.0.$n")) }
        assertEquals(LanAccessGuard.AdmitResult.REJECT_LOCKED_OUT, guard.once(ip("10.0.0.3")))
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.once(computer))
        // Whoever has that address now guesses keys: locked out like anyone else, and for longer each time.
        repeat(5) { guard.recordFailure(computer) }
        assertEquals(LanAccessGuard.AdmitResult.REJECT_LOCKED_OUT, guard.once(computer))
        now += 30_000L
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.once(computer))
        guard.recordFailure(computer)
        now += 59_999L
        assertEquals(LanAccessGuard.AdmitResult.REJECT_LOCKED_OUT, guard.once(computer))
        // The computer comes back at another address: the old one's lockout stays.
        guard.recordSuccess(ip("192.168.1.21"))
        assertEquals(LanAccessGuard.AdmitResult.REJECT_LOCKED_OUT, guard.once(computer))
        assertEquals(2, guard.trackedIpCountForTest())
    }

    @Test
    fun unfinishedHandshakesAreRateLimitedButNeverLockedOut() {
        var now = 1_000L
        val guard = LanAccessGuard(clockMs = { now })
        val peer = ip("192.168.1.10")
        repeat(LanAccessGuard.INCOMPLETE_BURST) {
            assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.silent(peer))
        }
        assertEquals(LanAccessGuard.AdmitResult.REJECT_TOO_MANY_INCOMPLETE, guard.once(peer))
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.once(ip("192.168.1.11")))
        // However long it went on, the wait is seconds and does not grow.
        repeat(50) {
            now += LanAccessGuard.INCOMPLETE_REFILL_MS
            assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.silent(peer))
            assertEquals(LanAccessGuard.AdmitResult.REJECT_TOO_MANY_INCOMPLETE, guard.once(peer))
        }
        // The right key clears it.
        guard.recordSuccess(peer)
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.once(peer))
    }

    @Test
    fun aComputerThatKeepsLosingItsNetworkIsNotRefused() {
        var now = 0L
        val guard = LanAccessGuard(clockMs = { now })
        val computer = ip("192.168.1.20")
        // A dial every four seconds that always dies, for an hour.
        repeat(900) {
            now += 4_000L
            assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.silent(computer))
        }
    }

    @Test
    fun changingAddressesDoesNotBuyMoreHandshakes() {
        val guard = LanAccessGuard(maxTrackedIps = 16, clockMs = { 0L })
        val computer = ip("192.168.1.20")
        guard.recordSuccess(computer)
        val admitted = (0 until 1_000).count {
            guard.silent(ip("fe80::${Integer.toHexString(it + 1)}")) == LanAccessGuard.AdmitResult.LAN_PERMIT
        }
        assertEquals(LanAccessGuard.STRANGER_BURST, admitted)
        assertTrue(guard.trackedIncompleteCountForTest() <= 16)
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.silent(computer))
    }

    @Test
    fun lockoutTableIsBoundedButNeverEvictsALiveLockout() {
        // F-09: more sources than the table holds cannot evict their own lockouts.
        var now = 0L
        val guard = LanAccessGuard(maxTrackedIps = 2, failureThreshold = 1, clockMs = { now })
        val ip1 = InetAddress.getByName("10.0.0.1")
        val ip2 = InetAddress.getByName("10.0.0.2")
        val ip3 = InetAddress.getByName("10.0.0.3")

        guard.recordFailure(ip1)
        guard.recordFailure(ip2)
        assertEquals(2, guard.trackedIpCountForTest())
        guard.recordFailure(ip3)
        assertEquals(2, guard.trackedIpCountForTest())
        // ip1 is still locked out; the full table refuses the untracked ip3 instead.
        assertEquals(LanAccessGuard.AdmitResult.REJECT_LOCKED_OUT, guard.tryAdmit(ip1))
        assertEquals(LanAccessGuard.AdmitResult.REJECT_LOCKED_OUT, guard.tryAdmit(ip3))

        // Once lockouts expire their records can make room again (least recently seen first).
        now += LanAccessGuard.DEFAULT_BASE_LOCKOUT_MS
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.once(ip3))
        guard.recordFailure(ip3)
        assertEquals(2, guard.trackedIpCountForTest())
        assertEquals(LanAccessGuard.AdmitResult.REJECT_LOCKED_OUT, guard.tryAdmit(ip3))
    }
}

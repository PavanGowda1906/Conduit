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

    @Test
    fun capsConcurrentUnauthLanHandshakesAtTwoWhileLoopbackRemainsUnaffected() {
        val guard = LanAccessGuard()
        val lan1 = InetAddress.getByName("192.168.1.10")
        val lan2 = InetAddress.getByName("192.168.1.11")
        val lan3 = InetAddress.getByName("192.168.1.12")
        val loopback = InetAddress.getByName("127.0.0.1")

        val s1 = guard.tryAdmit(lan1)
        val s2 = guard.tryAdmit(lan2)
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, s1)
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, s2)
        assertEquals(2, guard.inFlightCountForTest())

        // Third concurrent unauthenticated LAN peer is rejected.
        assertEquals(LanAccessGuard.AdmitResult.REJECT_TOO_MANY_CONCURRENT, guard.tryAdmit(lan3))
        // Loopback USB peer is unaffected.
        assertEquals(LanAccessGuard.AdmitResult.LOOPBACK, guard.tryAdmit(loopback))

        // Releasing slot allows another LAN attempt.
        guard.releaseUnauthSlot(s1)
        assertEquals(1, guard.inFlightCountForTest())
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.tryAdmit(lan3))
    }

    @Test
    fun perIpExponentialLockoutDoublesUpToFifteenMinutesAndResetsOnAuthSuccess() {
        var now = 1_000L
        val guard = LanAccessGuard(clockMs = { now })
        val attacker = InetAddress.getByName("192.168.43.88")
        val bystander = InetAddress.getByName("192.168.43.99")

        repeat(4) {
            assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.tryAdmit(attacker).also { guard.releaseUnauthSlot(it) })
            guard.recordFailure(attacker)
        }
        // Still permitted before 5th failure.
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.tryAdmit(attacker).also { guard.releaseUnauthSlot(it) })

        // 5th failure triggers 30s lockout.
        guard.recordFailure(attacker)
        assertEquals(LanAccessGuard.AdmitResult.REJECT_LOCKED_OUT, guard.tryAdmit(attacker))
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.tryAdmit(bystander).also { guard.releaseUnauthSlot(it) })

        now += 29_999L
        assertEquals(LanAccessGuard.AdmitResult.REJECT_LOCKED_OUT, guard.tryAdmit(attacker))
        now += 1L
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.tryAdmit(attacker).also { guard.releaseUnauthSlot(it) })

        // 6th failure -> 60s lockout.
        guard.recordFailure(attacker)
        now += 59_000L
        assertEquals(LanAccessGuard.AdmitResult.REJECT_LOCKED_OUT, guard.tryAdmit(attacker))
        now += 1_000L
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.tryAdmit(attacker).also { guard.releaseUnauthSlot(it) })

        // Multiple further failures cap at 15 min (900_000 ms).
        repeat(10) { guard.recordFailure(attacker) }
        now += 899_999L
        assertEquals(LanAccessGuard.AdmitResult.REJECT_LOCKED_OUT, guard.tryAdmit(attacker))
        now += 1L
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.tryAdmit(attacker).also { guard.releaseUnauthSlot(it) })

        // Successful auth clears backoff completely.
        guard.recordSuccess(attacker)
        repeat(4) { guard.recordFailure(attacker) }
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.tryAdmit(attacker).also { guard.releaseUnauthSlot(it) })
    }

    @Test
    fun lockoutMapIsBoundedLru() {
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
        // Oldest LRU entry (ip1) was evicted.
        assertEquals(LanAccessGuard.AdmitResult.LAN_PERMIT, guard.tryAdmit(ip1).also { guard.releaseUnauthSlot(it) })
    }
}

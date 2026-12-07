package com.conduit.companion

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream

/** R-50 admission epoch, F-07 loopback cap and secret cache, F-06 paused refusal, F-29 guard. */
class AdmissionGateTest {
    @Test
    fun tokenTakenBeforeRevokeCannotInstall() {
        val gate = AdmissionGate()
        val token = gate.token()
        assertTrue(gate.mayInstall(token, paused = false, running = true))
        // Unpair / Pause / new credentials / stop while the handshake is in flight.
        gate.revoke()
        assertFalse(gate.mayInstall(token, paused = false, running = true))
        // A connection that starts after the revoke is admitted normally.
        assertTrue(gate.mayInstall(gate.token(), paused = false, running = true))
    }

    @Test
    fun pausedOrStoppedNeverInstalls() {
        val gate = AdmissionGate()
        val token = gate.token()
        assertFalse(gate.mayInstall(token, paused = true, running = true))
        assertFalse(gate.mayInstall(token, paused = false, running = false))
    }

    @Test
    fun loopbackLimiterCapsAtFourAndFreesOnRelease() {
        val limiter = HandshakeLimiter()
        repeat(HandshakeLimiter.DEFAULT_MAX) { assertTrue(limiter.tryAcquire()) }
        assertFalse(limiter.tryAcquire())
        assertEquals(4, limiter.inFlightCount)
        limiter.release()
        assertTrue(limiter.tryAcquire())
        repeat(10) { limiter.release() }
        assertEquals(0, limiter.inFlightCount)
    }

    @Test
    fun secretCacheLoadsOncePerTokenAndHandsOutCopies() {
        var loads = 0
        val cache = SecretCache {
            loads += 1
            ByteArray(32) { 7 }
        }
        val a = cache.copyFor(1)!!
        val b = cache.copyFor(1)!!
        assertEquals(1, loads)
        assertTrue(a !== b)
        java.util.Arrays.fill(a, 0)
        // Wiping a caller's copy never touches the cache.
        assertArrayEquals(ByteArray(32) { 7 }, cache.copyFor(1))
        assertEquals(1, loads)
        // A new epoch reloads.
        cache.copyFor(2)
        assertEquals(2, loads)
    }

    @Test
    fun secretCacheWipeZeroesTheCachedBytesAndReloads() {
        val loaded = mutableListOf<ByteArray>()
        val cache = SecretCache { ByteArray(32) { 9 }.also { loaded += it } }
        cache.copyFor(1)
        cache.wipe()
        assertTrue(loaded[0].all { it == 0.toByte() })
        cache.copyFor(1)
        assertEquals(2, loaded.size)
        // Replacing on a new epoch wipes the previous bytes too.
        cache.copyFor(2)
        assertTrue(loaded[1].all { it == 0.toByte() })
    }

    @Test
    fun secretCacheDoesNotCacheMissingKey() {
        var key: ByteArray? = null
        var loads = 0
        val cache = SecretCache {
            loads += 1
            key?.copyOf()
        }
        assertNull(cache.copyFor(1))
        key = ByteArray(32) { 3 }
        assertArrayEquals(key, cache.copyFor(1))
        assertEquals(2, loads)
    }

    private fun hello(payloadLen: Int): ByteArray {
        val out = ByteArrayOutputStream()
        ProtocolCodec.writeFrame(out, Frame(FrameKind.AuthHello, 0, ByteArray(payloadLen)))
        return out.toByteArray()
    }

    @Test
    fun pausedRefusalAnswersAHandshakeSizedHello() {
        val out = ByteArrayOutputStream()
        assertTrue(PreAuthRefusal.answerPaused(ByteArrayInputStream(hello(66)), out))
        val reply = ProtocolCodec.readFrame(ByteArrayInputStream(out.toByteArray()))
        assertEquals(FrameKind.AuthErr, reply.kind)
        assertEquals(Auth.ERR_PAUSED, reply.payload[0].toInt())
    }

    @Test
    fun pausedRefusalRejectsAnOversizedPreAuthFrame() {
        val out = ByteArrayOutputStream()
        // Over SessionAuth.HANDSHAKE_MAX_PAYLOAD (256): rejected before the body is allocated.
        assertFalse(PreAuthRefusal.answerPaused(ByteArrayInputStream(hello(SessionAuth.HANDSHAKE_MAX_PAYLOAD + 1)), out))
        assertEquals(0, out.size())
        // A header that claims the 9 MiB maximum with no body: refused from the header alone.
        val bigHeader = ProtocolCodec.headerBytes(0, FrameKind.AuthHello, 0, ProtocolCodec.MAX_PAYLOAD)
        assertFalse(PreAuthRefusal.answerPaused(ByteArrayInputStream(bigHeader), out))
        assertEquals(0, out.size())
    }

    @Test
    fun pausedRefusalIgnoresNonHello() {
        val bytes = ByteArrayOutputStream().also {
            ProtocolCodec.writeFrame(it, Frame(FrameKind.Ping, 0, ByteArray(0)))
        }.toByteArray()
        val out = ByteArrayOutputStream()
        assertFalse(PreAuthRefusal.answerPaused(ByteArrayInputStream(bytes), out))
        assertEquals(0, out.size())
    }

    @Test
    fun foregroundStartRefusalIsReportedNotThrown() {
        assertTrue(ForegroundStart.attempt { })
        // ForegroundServiceStartNotAllowedException extends IllegalStateException.
        assertFalse(ForegroundStart.attempt { throw IllegalStateException("not allowed") })
        assertFalse(ForegroundStart.attempt { throw SecurityException("missing type permission") })
    }
}

package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.net.InetAddress
import java.net.Socket
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

class ReversePairingListenerTest {
    private val loopback: InetAddress = InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1))
    private val token = ByteArray(32) { (it * 7).toByte() }

    /** The Mac's half: dial, answer the knock with [knockToken], then respond as the QR's owner. */
    private fun macDial(responder: PairingResponder, port: Int, knockToken: ByteArray): PairedCredentials? {
        Socket(loopback, port).use { s ->
            s.soTimeout = 3_000
            val input = s.getInputStream()
            val hello = ByteArray(4 + PairKnock.NONCE_LEN)
            var n = 0
            while (n < hello.size) n += input.read(hello, n, hello.size - n).also { if (it < 0) return null }
            assertEquals("CPK1", String(hello, 0, 4))
            PairKnock.derive(knockToken).use { s.getOutputStream().write(it.answer(hello.copyOfRange(4, hello.size))) }
            return try {
                val attempt = responder.accept()
                val challenge = attempt.onHello(ProtocolCodec.readFrame(input, PairingProtocol.MAX_PAYLOAD))
                ProtocolCodec.writeFrame(s.getOutputStream(), challenge)
                val (ok, creds) = attempt.onConfirm(ProtocolCodec.readFrame(input, PairingProtocol.MAX_PAYLOAD))
                ProtocolCodec.writeFrame(s.getOutputStream(), ok)
                creds
            } catch (_: Exception) {
                null
            }
        }
    }

    private fun listener(uri: String, ttlMs: Long = 10_000, lan: Boolean = true) =
        ReversePairingListener(uri, "V2437", bindAddress = loopback, ttlMs = ttlMs, readTimeoutMs = 1_000) { _, _ -> lan }

    @Test
    fun theMacDialsInAndBothSidesDeriveTheSameKey() {
        PairingResponder(loopback, 1, "MacBook Air", token).use { responder ->
            val phone = listener(responder.uriString())
            val pool = Executors.newSingleThreadExecutor()
            val result = pool.submit<PairedCredentials> { phone.awaitPairing() }
            val mac = macDial(responder, phone.port, token)!!
            val creds = result.get(5, TimeUnit.SECONDS)
            assertTrue(creds.sessionKey.contentEquals(mac.sessionKey))
            assertEquals(creds.peerId, mac.peerId)
            pool.shutdownNow()
        }
    }

    @Test
    fun probesCostNothingButWrongKnocksLockItOut() {
        PairingResponder(loopback, 1, "MacBook Air", token).use { responder ->
            val phone = listener(responder.uriString())
            val pool = Executors.newSingleThreadExecutor()
            val result = pool.submit<Result<PairedCredentials>> { runCatching { phone.awaitPairing() } }
            // Five silent scanners: none counts.
            repeat(5) { Socket(loopback, phone.port).close() }
            // Two wrong knocks, then the real Mac still gets in.
            repeat(2) { macDial(responder, phone.port, ByteArray(32) { 1 }) }
            assertTrue(macDial(responder, phone.port, token) != null)
            assertTrue(result.get(5, TimeUnit.SECONDS).isSuccess)
            pool.shutdownNow()
        }
        PairingResponder(loopback, 1, "MacBook Air", token).use { responder ->
            val phone = listener(responder.uriString())
            val pool = Executors.newSingleThreadExecutor()
            val result = pool.submit<Result<PairedCredentials>> { runCatching { phone.awaitPairing() } }
            repeat(3) { macDial(responder, phone.port, ByteArray(32) { 1 }) }
            assertTrue(result.get(5, TimeUnit.SECONDS).isFailure)
            pool.shutdownNow()
        }
    }

    @Test
    fun nonLanPeersAndTheDeadlineEndNothingButTheWindow() {
        PairingResponder(loopback, 1, "MacBook Air", token).use { responder ->
            // Not a LAN peer: closed before any knock, and the window still runs out.
            val phone = listener(responder.uriString(), ttlMs = 600, lan = false)
            val pool = Executors.newSingleThreadExecutor()
            val result = pool.submit<Result<PairedCredentials>> { runCatching { phone.awaitPairing() } }
            assertEquals(null, runCatching { macDial(responder, phone.port, token) }.getOrNull())
            assertTrue(result.get(5, TimeUnit.SECONDS).isFailure)
            pool.shutdownNow()
        }
    }
}

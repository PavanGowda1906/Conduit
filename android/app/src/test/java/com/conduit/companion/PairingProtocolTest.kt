package com.conduit.companion

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.net.InetAddress
import java.net.Socket
import java.util.concurrent.atomic.AtomicReference

class PairingProtocolTest {
    private val token = ByteArray(32) { 0xAB.toByte() }
    private val initNonce = ByteArray(16) { 0x12 }
    private val respNonce = ByteArray(16) { 0x34 }
    private val loopback = InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1))

    @Test
    fun pairingUriRoundTripAndRedactedToString() {
        PairingResponder(loopback, 54321, "Pixel 9 Pro+", token).use { responder ->
            val encoded = responder.uriString()
            assertTrue(encoded.startsWith("conduit://pair?v=1&host=127.0.0.1&port=54321&tok="))
            assertTrue(encoded.endsWith("&name=Pixel%209%20Pro%2B"))

            val parsed = PairingUri.parse(encoded)
            assertEquals(1, parsed.version)
            assertEquals(loopback, parsed.host)
            assertEquals(54321, parsed.port)
            assertArrayEquals(token, parsed.token)
            assertArrayEquals(responder.uri.fingerprint, parsed.fingerprint)
            assertEquals("Pixel 9 Pro+", parsed.name)

            val str = parsed.toString()
            assertTrue(str.contains("<redacted>"))
            assertFalse(str.contains("abababab"))
        }
    }

    @Test
    fun pairingUriRejectsMalformedInputs() {
        val valid = PairingResponder(loopback, 5000, "Phone", token).use { it.uriString() }

        assertThrows(ProtocolException::class.java) { PairingUri.parse("http://pair?v=1") }
        assertThrows(ProtocolException::class.java) { PairingUri.parse("conduit://pair?") }
        assertThrows(AuthException::class.java) { PairingUri.parse(valid.replace("v=1", "v=2")) }
        assertThrows(ProtocolException::class.java) {
            PairingUri.parse(valid.replace("host=127.0.0.1", "host=evil.example"))
        }
        assertThrows(ProtocolException::class.java) {
            PairingUri.parse(valid.replace("host=127.0.0.1", "host=0.0.0.0"))
        }
        assertThrows(ProtocolException::class.java) {
            PairingUri.parse(valid.replace("port=5000", "port=0"))
        }
        assertThrows(ProtocolException::class.java) {
            PairingUri.parse(valid.replace("tok=", "tok=zz"))
        }
        assertThrows(ProtocolException::class.java) {
            PairingUri.parse(valid.replace("name=Phone", "name="))
        }
        assertThrows(ProtocolException::class.java) { PairingUri.parse("$valid&extra=1") }
        assertThrows(ProtocolException::class.java) { PairingUri.parse("$valid&v=1") }
    }

    @Test
    fun validPairingDerivesMatchingSessionKeyPeerIdAndSas() {
        PairingResponder(loopback, 54321, "Pixel 9", token).use { responder ->
            val parsed = PairingUri.parse(responder.uriString())
            val (init, hello) = PairingInitiator.start(parsed, "MacBook Pro", initNonce)
            init.use {
                val attempt = responder.accept(respNonce)
                val challenge = attempt.onHello(hello)
                val confirm = init.onChallenge(challenge)
                val (ok, respCreds) = attempt.onConfirm(confirm)
                val initCreds = init.onOk(ok)

                assertArrayEquals(initCreds.sessionKey, respCreds.sessionKey)
                assertEquals(initCreds.peerId, respCreds.peerId)
                assertEquals(32, initCreds.peerId.length)
                assertEquals(initCreds.sasCode, respCreds.sasCode)
                assertEquals(6, initCreds.sasCode.length)
                assertTrue(initCreds.sasCode.all { it in '0'..'9' })
                assertEquals("Pixel 9", initCreds.deviceName)
                assertEquals("MacBook Pro", respCreds.deviceName)
                assertFalse(initCreds.sessionKey.contentEquals(token))
                assertTrue(initCreds.toString().contains("<redacted>"))
                initCreds.wipe()
                respCreds.wipe()
            }
        }
    }

    @Test
    fun tamperedResponderPubRejectedByFingerprintPinning() {
        PairingResponder(loopback, 54321, "Pixel 9", token).use { responder ->
            val parsed = PairingUri.parse(responder.uriString())
            val (init, hello) = PairingInitiator.start(parsed, "Mac", initNonce)
            init.use {
                PairingResponder(loopback, 54321, "Pixel 9", token).use { attacker ->
                    val fakeChallenge = attacker.accept(respNonce).onHello(hello)
                    val err = assertThrows(AuthException::class.java) { init.onChallenge(fakeChallenge) }
                    assertEquals(PairingProtocol.ERR_BAD_PROOF, err.code)
                }
            }
        }
    }

    @Test
    fun wrongPairingTokenIsRejected() {
        PairingResponder(loopback, 54321, "Pixel 9", token).use { responder ->
            val parsed = PairingUri.parse(responder.uriString())
            val badToken = token.copyOf().also { it[0] = (it[0].toInt() xor 0xFF).toByte() }
            val badUri = PairingUri(1, parsed.host, parsed.port, badToken, parsed.fingerprint, parsed.name)
            val (init, hello) = PairingInitiator.start(badUri, "Mac", initNonce)
            init.use {
                val attempt = responder.accept(respNonce)
                val ch = attempt.onHello(hello)
                val confirm = init.onChallenge(ch)
                val err = assertThrows(AuthException::class.java) { attempt.onConfirm(confirm) }
                assertEquals(PairingProtocol.ERR_BAD_PROOF, err.code)
            }
        }
    }

    @Test
    fun mitmKeySubstitutionIsRejected() {
        PairingResponder(loopback, 54321, "Pixel 9", token).use { responder ->
            val parsed = PairingUri.parse(responder.uriString())
            val (init, hello) = PairingInitiator.start(parsed, "Mac", initNonce)
            init.use {
                val mitmKp = EcdhP256.generateKeyPair()
                val tamperedPayload = hello.payload.copyOf()
                System.arraycopy(mitmKp.publicBytes, 0, tamperedPayload, 1, EcdhP256.PUB_KEY_LEN)
                mitmKp.destroy()

                val attempt = responder.accept(respNonce)
                val ch = attempt.onHello(Frame(FrameKind.PairHello, 0, tamperedPayload))
                val confirm = init.onChallenge(ch)
                val err = assertThrows(AuthException::class.java) { attempt.onConfirm(confirm) }
                assertEquals(PairingProtocol.ERR_BAD_PROOF, err.code)
            }
        }
    }

    @Test
    fun pairingServerPersistsBeforeOkAndClosesAfterOneSuccess() {
        val persisted = AtomicReference<ByteArray?>()
        val server = PairingServer(
            deviceName = "Pixel 9",
            bindAddress = loopback,
            ttlMs = 10_000,
            readTimeoutMs = 2_000,
            onPersist = { creds -> persisted.set(creds.sessionKey.copyOf()) },
        ).start()
        try {
            val uri = PairingUri.parse(server.uriString)
            val (init, hello) = PairingInitiator.start(uri, "MacBook", initNonce)
            init.use {
                Socket(uri.host, uri.port).use { sock ->
                    sock.soTimeout = 3_000
                    ProtocolCodec.writeFrame(sock.getOutputStream(), hello)
                    val ch = ProtocolCodec.readFrame(sock.getInputStream(), PairingProtocol.MAX_PAYLOAD)
                    val confirm = init.onChallenge(ch)
                    ProtocolCodec.writeFrame(sock.getOutputStream(), confirm)
                    val ok = ProtocolCodec.readFrame(sock.getInputStream(), PairingProtocol.MAX_PAYLOAD)
                    val creds = init.onOk(ok)
                    assertArrayEquals(persisted.get(), creds.sessionKey)
                    assertNotEquals(0, creds.peerId.length)
                    creds.wipe()
                }
            }
            server.join(2_000)
            assertTrue(server.state is PairingServerState.Completed)
            assertThrows(java.io.IOException::class.java) { Socket(uri.host, uri.port).close() }
        } finally {
            server.close()
        }
    }

    @Test
    fun pairingServerShutsDownAfterThreeFailedAttempts() {
        val server = PairingServer(
            deviceName = "Pixel 9",
            bindAddress = loopback,
            ttlMs = 10_000,
            readTimeoutMs = 1_000,
            onPersist = {},
        ).start()
        try {
            val uri = PairingUri.parse(server.uriString)
            val badToken = token.copyOf().also { it[0] = (it[0].toInt() xor 0xFF).toByte() }
            val badUri = PairingUri(1, uri.host, uri.port, badToken, uri.fingerprint, uri.name)

            repeat(3) {
                val (init, hello) = PairingInitiator.start(badUri, "Attacker")
                init.use {
                    Socket(uri.host, uri.port).use { sock ->
                        sock.soTimeout = 2_000
                        ProtocolCodec.writeFrame(sock.getOutputStream(), hello)
                        val ch = ProtocolCodec.readFrame(sock.getInputStream(), PairingProtocol.MAX_PAYLOAD)
                        val confirm = init.onChallenge(ch)
                        ProtocolCodec.writeFrame(sock.getOutputStream(), confirm)
                        val err = ProtocolCodec.readFrame(sock.getInputStream(), PairingProtocol.MAX_PAYLOAD)
                        assertEquals(FrameKind.PairErr, err.kind)
                        assertEquals(PairingProtocol.ERR_BAD_PROOF, err.payload[0].toInt())
                    }
                }
            }

            server.join(2_000)
            assertEquals(PairingServerState.FailedLocked, server.state)
            assertThrows(java.io.IOException::class.java) { Socket(uri.host, uri.port).close() }
        } finally {
            server.close()
        }
    }

    @Test
    fun pairingServerExpiresAtTtlAndHandlesReadTimeout() {
        val server = PairingServer(
            deviceName = "Pixel 9",
            bindAddress = loopback,
            ttlMs = 250,
            readTimeoutMs = 80,
            onPersist = {},
        ).start()
        try {
            val uri = PairingUri.parse(server.uriString)
            // Stall on a connection -> read timeout triggers failed attempt 1, then TTL expires.
            Socket(uri.host, uri.port).use { _ ->
                server.join(3_000)
            }
            assertEquals(PairingServerState.Expired, server.state)
        } finally {
            server.close()
        }
    }
}

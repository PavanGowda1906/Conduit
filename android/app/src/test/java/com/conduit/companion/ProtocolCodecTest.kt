package com.conduit.companion

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.EOFException
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder

class ProtocolCodecTest {
    private val secret = "0123456789abcdef0123456789abcdef".toByteArray()
    private val cn = ByteArray(16) { 1 }
    private val sn = ByteArray(16) { 2 }

    private fun hex(b: ByteArray) = b.joinToString("") { "%02x".format(it) }

    private fun unhex(s: String): ByteArray =
        ByteArray(s.length / 2) { i -> s.substring(i * 2, i * 2 + 2).toInt(16).toByte() }

    @Test
    fun goldenPingBytesMatchRust() {
        val bytes = ProtocolCodec.encode(Frame(FrameKind.Ping, 7))
        assertArrayEquals(byteArrayOf(0x32, 0x43, 0, 5, 7, 0, 0, 0, 0, 0, 0, 0), bytes)
    }

    @Test
    fun roundTripKeepsUnsignedStreamIdAndFlags() {
        val f = Frame(FrameKind.Push, 0xDEADBEEFL, byteArrayOf(1, 2, 3), flags = 0x80)
        val d = ProtocolCodec.readFrame(ByteArrayInputStream(ProtocolCodec.encode(f)))
        assertEquals(FrameKind.Push, d.kind)
        assertEquals(0xDEADBEEFL, d.streamId)
        assertEquals(0x80, d.flags)
        assertArrayEquals(f.payload, d.payload)
    }

    @Test
    fun rejectsBadMagicKindOversizeAndTruncation() {
        val good = ProtocolCodec.encode(Frame(FrameKind.Ping, 1))
        assertThrows(ProtocolException::class.java) {
            ProtocolCodec.readFrame(ByteArrayInputStream(good.copyOf().also { it[0] = 0 }))
        }
        assertThrows(ProtocolException::class.java) {
            ProtocolCodec.readFrame(ByteArrayInputStream(good.copyOf().also { it[3] = 99 }))
        }
        val big = ProtocolCodec.encode(Frame(FrameKind.Push, 1, ByteArray(512)))
        assertThrows(ProtocolException::class.java) {
            ProtocolCodec.readFrame(ByteArrayInputStream(big), maxPayload = 256)
        }
        assertThrows(EOFException::class.java) {
            ProtocolCodec.readFrame(ByteArrayInputStream(good.copyOf(5)))
        }
    }

    @Test
    fun authProofsMatchRustGoldenVectors() {
        val raw = unhex(File("../../crates/conduit-protocol/testdata/pfs_v3_session.hex").readText().trim())
        val key = raw.copyOfRange(0, 32)
        val cNonce = raw.copyOfRange(32, 48)
        val sNonce = raw.copyOfRange(48, 64)
        val clientPub = raw.copyOfRange(64, 129)
        val serverPub = raw.copyOfRange(129, 194)
        val plaintextLen = ByteBuffer.wrap(raw).order(ByteOrder.LITTLE_ENDIAN).getInt(238)
        val off = 242 + plaintextLen
        val expectedCp = raw.copyOfRange(off, off + 32)
        val expectedSp = raw.copyOfRange(off + 32, off + 64)

        assertEquals(hex(expectedCp), hex(Auth.clientProof(key, cNonce, sNonce, clientPub, serverPub)))
        assertEquals(hex(expectedSp), hex(Auth.serverProof(key, cNonce, sNonce, clientPub, serverPub)))
    }

    private fun hello(version: Int = Auth.VERSION, pubKey: ByteArray = EcdhP256.generateKeyPair().publicBytes) =
        Frame(FrameKind.AuthHello, 0, byteArrayOf(version.toByte()) + cn + pubKey)

    @Test
    fun handshakeSucceedsAndProvesServerToClient() {
        val clientKp = EcdhP256.generateKeyPair()
        val hs = ServerHandshake(secret, sn)
        val challenge = hs.onHello(hello(pubKey = clientKp.publicBytes))
        assertEquals(FrameKind.AuthChallenge, challenge.kind)
        assertEquals(Auth.NONCE_LEN + EcdhP256.PUB_KEY_LEN, challenge.payload.size)
        val srvNonce = challenge.payload.copyOfRange(0, Auth.NONCE_LEN)
        val srvPub = challenge.payload.copyOfRange(Auth.NONCE_LEN, Auth.NONCE_LEN + EcdhP256.PUB_KEY_LEN)
        assertArrayEquals(sn, srvNonce)

        val proof = Frame(
            FrameKind.AuthHello,
            0,
            Auth.clientProof(secret, cn, sn, clientKp.publicBytes, srvPub),
            Auth.FLAG_PROOF,
        )
        val result = hs.onProof(proof)
        assertEquals(FrameKind.AuthOk, result.reply.kind)
        assertArrayEquals(Auth.serverProof(secret, cn, sn, clientKp.publicBytes, srvPub), result.reply.payload)
        result.aead.close()
        clientKp.destroy()
    }

    @Test
    fun handshakeRejectsWrongSecretBadVersionAndInvalidPublicKeys() {
        val clientKp = EcdhP256.generateKeyPair()
        val hs = ServerHandshake(secret, sn)
        val ch = hs.onHello(hello(pubKey = clientKp.publicBytes))
        val srvPub = ch.payload.copyOfRange(Auth.NONCE_LEN, ch.payload.size)
        val bad = Frame(
            FrameKind.AuthHello,
            0,
            Auth.clientProof("x".repeat(32).toByteArray(), cn, sn, clientKp.publicBytes, srvPub),
            Auth.FLAG_PROOF,
        )
        assertEquals(Auth.ERR_BAD_PROOF, assertThrows(AuthException::class.java) { hs.onProof(bad) }.code)

        // Old v1/v2 clients send 17-byte AUTH_HELLO and must still receive ERR_BAD_VERSION.
        for (oldVer in intArrayOf(1, 2, 9)) {
            val v = assertThrows(AuthException::class.java) {
                ServerHandshake(secret, sn).onHello(Frame(FrameKind.AuthHello, 0, byteArrayOf(oldVer.toByte()) + cn))
            }
            assertEquals(Auth.ERR_BAD_VERSION, v.code)
        }

        // Invalid public keys: wrong prefix, off-curve, zero point, truncated.
        val badPrefix = clientKp.publicBytes.copyOf().also { it[0] = 0x02 }
        val offCurve = ByteArray(65).also { it[0] = 0x04; it[32] = 1; it[64] = 1 }
        val zeroPoint = ByteArray(65).also { it[0] = 0x04 }
        for (badPub in listOf(badPrefix, offCurve, zeroPoint, clientKp.publicBytes.copyOf(33))) {
            val e = assertThrows(AuthException::class.java) {
                ServerHandshake(secret, sn).onHello(hello(pubKey = badPub))
            }
            assertEquals(Auth.ERR_MALFORMED, e.code)
        }
        assertThrows(AuthException::class.java) { ServerHandshake(secret, sn).onProof(bad) }
        clientKp.destroy()
    }

    /** Absent role byte: wire-identical to the pre-role v3 hello, and means Control. */
    @Test
    fun absentRoleByteKeepsTheOldHelloAndMeansControl() {
        val clientKp = EcdhP256.generateKeyPair()
        val plain = hello(pubKey = clientKp.publicBytes)
        assertEquals(1 + Auth.NONCE_LEN + EcdhP256.PUB_KEY_LEN, plain.payload.size)
        val hs = ServerHandshake(secret, sn)
        val ch = hs.onHello(plain)
        assertEquals(SessionRole.Control, hs.role)
        val srvPub = ch.payload.copyOfRange(Auth.NONCE_LEN, ch.payload.size)
        // A proof with no role byte folded in still verifies.
        val proof = Frame(
            FrameKind.AuthHello,
            0,
            Auth.clientProof(secret, cn, sn, clientKp.publicBytes, srvPub),
            Auth.FLAG_PROOF,
        )
        hs.onProof(proof).aead.close()
        clientKp.destroy()
    }

    @Test
    fun declaredRoleRoundTripsAndIsBoundIntoBothProofs() {
        for (role in SessionRole.entries) {
            val clientKp = EcdhP256.generateKeyPair()
            val withRole = Frame(
                FrameKind.AuthHello,
                0,
                byteArrayOf(Auth.VERSION.toByte()) + cn + clientKp.publicBytes + byteArrayOf(role.code.toByte()),
            )
            val hs = ServerHandshake(secret, sn)
            val ch = hs.onHello(withRole)
            assertEquals(role, hs.role)
            val srvPub = ch.payload.copyOfRange(Auth.NONCE_LEN, ch.payload.size)
            val proof = Frame(
                FrameKind.AuthHello,
                0,
                Auth.clientProof(secret, cn, sn, clientKp.publicBytes, srvPub, role),
                Auth.FLAG_PROOF,
            )
            val result = hs.onProof(proof)
            assertArrayEquals(
                Auth.serverProof(secret, cn, sn, clientKp.publicBytes, srvPub, role),
                result.reply.payload,
            )
            result.aead.close()
            clientKp.destroy()
        }
    }

    /**
     * An explicit Control byte and an absent byte are different transcripts, so a stripped or
     * injected role byte fails authentication instead of silently changing the session's purpose.
     */
    @Test
    fun roleByteCannotBeStrippedOrInjected() {
        val clientKp = EcdhP256.generateKeyPair()

        // Mac declared AdbBridge; an attacker strips the byte. The server then expects the
        // no-role transcript and the bridge's proof no longer verifies.
        val hs = ServerHandshake(secret, sn)
        val ch = hs.onHello(hello(pubKey = clientKp.publicBytes))
        val srvPub = ch.payload.copyOfRange(Auth.NONCE_LEN, ch.payload.size)
        val bridgeProof = Frame(
            FrameKind.AuthHello,
            0,
            Auth.clientProof(secret, cn, sn, clientKp.publicBytes, srvPub, SessionRole.AdbBridge),
            Auth.FLAG_PROOF,
        )
        assertEquals(Auth.ERR_BAD_PROOF, assertThrows(AuthException::class.java) { hs.onProof(bridgeProof) }.code)

        // Mac sent no role; an attacker injects AdbBridge. The control proof no longer verifies.
        val injected = Frame(
            FrameKind.AuthHello,
            0,
            byteArrayOf(Auth.VERSION.toByte()) + cn + clientKp.publicBytes +
                byteArrayOf(SessionRole.AdbBridge.code.toByte()),
        )
        val hs2 = ServerHandshake(secret, sn)
        val ch2 = hs2.onHello(injected)
        val srvPub2 = ch2.payload.copyOfRange(Auth.NONCE_LEN, ch2.payload.size)
        val controlProof = Frame(
            FrameKind.AuthHello,
            0,
            Auth.clientProof(secret, cn, sn, clientKp.publicBytes, srvPub2),
            Auth.FLAG_PROOF,
        )
        assertEquals(Auth.ERR_BAD_PROOF, assertThrows(AuthException::class.java) { hs2.onProof(controlProof) }.code)
        clientKp.destroy()
    }

    @Test
    fun unknownRoleByteIsRejectedNotDefaulted() {
        val clientKp = EcdhP256.generateKeyPair()
        for (code in intArrayOf(2, 3, 0x7F, 0xFF)) {
            val tampered = Frame(
                FrameKind.AuthHello,
                0,
                byteArrayOf(Auth.VERSION.toByte()) + cn + clientKp.publicBytes + byteArrayOf(code.toByte()),
            )
            val e = assertThrows(AuthException::class.java) { ServerHandshake(secret, sn).onHello(tampered) }
            assertEquals(Auth.ERR_MALFORMED, e.code)
        }
        // More than one trailing byte is malformed too.
        val long = Frame(
            FrameKind.AuthHello,
            0,
            byteArrayOf(Auth.VERSION.toByte()) + cn + clientKp.publicBytes + byteArrayOf(0, 0),
        )
        assertEquals(
            Auth.ERR_MALFORMED,
            assertThrows(AuthException::class.java) { ServerHandshake(secret, sn).onHello(long) }.code,
        )
        clientKp.destroy()
    }

    @Test
    fun sessionRoleCodesMatchRust() {
        assertEquals(0, SessionRole.Control.code)
        assertEquals(1, SessionRole.AdbBridge.code)
        assertEquals(SessionRole.Control, SessionRole.fromCode(0))
        assertEquals(SessionRole.AdbBridge, SessionRole.fromCode(1))
        assertThrows(AuthException::class.java) { SessionRole.fromCode(2) }
    }

    @Test
    fun helloBodyMatchesRustGolden() {
        val body = Rpc.encodeHello(35, "0.1.0", "V2401")
        assertArrayEquals(
            byteArrayOf(3, 35, 0, 0, 0, 5, 0, '0'.code.toByte(), '.'.code.toByte(), '1'.code.toByte(), '.'.code.toByte(),
                '0'.code.toByte(), 5, 0, 'V'.code.toByte(), '2'.code.toByte(), '4'.code.toByte(), '0'.code.toByte(), '1'.code.toByte()),
            body,
        )
    }

    @Test
    fun rpcRequestParsesAndMalformedIsRejected() {
        val payload = byteArrayOf(9, 0) + "sys.hello".toByteArray() + byteArrayOf(5)
        val req = Rpc.parseRequest(Frame(FrameKind.RpcRequest, 42, payload))
        assertEquals("sys.hello", req.method)
        assertEquals(42L, req.id)
        assertArrayEquals(byteArrayOf(5), req.body)
        assertThrows(ProtocolException::class.java) {
            Rpc.parseRequest(Frame(FrameKind.RpcRequest, 1, byteArrayOf(-1, -1)))
        }
        val resp = Rpc.response(7, 404)
        assertTrue(resp.payload.contentEquals(byteArrayOf(0x94.toByte(), 0x01)))
    }
}

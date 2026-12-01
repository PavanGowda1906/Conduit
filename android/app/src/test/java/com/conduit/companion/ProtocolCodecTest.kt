package com.conduit.companion

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.EOFException

class ProtocolCodecTest {
    private val secret = "0123456789abcdef0123456789abcdef".toByteArray()
    private val cn = ByteArray(16) { 1 }
    private val sn = ByteArray(16) { 2 }

    private fun hex(b: ByteArray) = b.joinToString("") { "%02x".format(it) }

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
        assertEquals(
            "c4b8d61df421a7b1375d6b25e832617dfe2d738fb9eba5bd3d8cc265f2c819e9",
            hex(Auth.clientProof(secret, cn, sn)),
        )
        assertEquals(
            "4e111e07fcec1f8b092160b6290303a394ce253432a7c6efbb15a140ee02a06d",
            hex(Auth.serverProof(secret, cn, sn)),
        )
    }

    private fun hello(version: Int = Auth.VERSION) =
        Frame(FrameKind.AuthHello, 0, byteArrayOf(version.toByte()) + cn)

    @Test
    fun handshakeSucceedsAndProvesServerToClient() {
        val hs = ServerHandshake(secret, sn)
        val challenge = hs.onHello(hello())
        assertEquals(FrameKind.AuthChallenge, challenge.kind)
        assertArrayEquals(sn, challenge.payload)
        val proof = Frame(FrameKind.AuthHello, 0, Auth.clientProof(secret, cn, sn), Auth.FLAG_PROOF)
        val result = hs.onProof(proof)
        assertEquals(FrameKind.AuthOk, result.reply.kind)
        assertArrayEquals(Auth.serverProof(secret, cn, sn), result.reply.payload)
        result.aead.close()
    }

    @Test
    fun handshakeRejectsWrongSecretAndBadVersion() {
        val hs = ServerHandshake(secret, sn)
        hs.onHello(hello())
        val bad = Frame(FrameKind.AuthHello, 0, Auth.clientProof("x".repeat(32).toByteArray(), cn, sn), Auth.FLAG_PROOF)
        assertEquals(Auth.ERR_BAD_PROOF, assertThrows(AuthException::class.java) { hs.onProof(bad) }.code)
        val v = assertThrows(AuthException::class.java) { ServerHandshake(secret, sn).onHello(hello(9)) }
        assertEquals(Auth.ERR_BAD_VERSION, v.code)
        assertThrows(AuthException::class.java) { ServerHandshake(secret, sn).onProof(bad) }
    }

    @Test
    fun helloBodyMatchesRustGolden() {
        val body = Rpc.encodeHello(35, "0.1.0", "V2401")
        assertArrayEquals(
            byteArrayOf(2, 35, 0, 0, 0, 5, 0, '0'.code.toByte(), '.'.code.toByte(), '1'.code.toByte(), '.'.code.toByte(),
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

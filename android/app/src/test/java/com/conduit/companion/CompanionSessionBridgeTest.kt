package com.conduit.companion

import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.nio.ByteBuffer
import java.nio.ByteOrder
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** Control-session side of the bridge: role checks, the adb.bridge.* calls and the live hello. */
class CompanionSessionBridgeTest {
    private val secret = ByteArray(32) { it.toByte() }
    private val cn = ByteArray(16) { 5 }
    private val sn = ByteArray(16) { 6 }
    private val lo: InetAddress = InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1))

    private lateinit var server: ServerSocket
    private lateinit var client: Socket
    private lateinit var serverSide: Socket
    private var clientAead: AeadSession? = null
    private var nextId = 1L

    private fun start(
        bridge: AdbBridgeBackend = AdbBridgeBackend.Unavailable,
        hello: () -> ByteArray = { Rpc.encodeHello(35, "0.1.0", "Test") },
    ): CompanionSession {
        server = ServerSocket(0, 1, lo)
        client = Socket(lo, server.localPort).apply { soTimeout = 5_000 }
        serverSide = server.accept()
        val session = CompanionSession(serverSide.getInputStream(), serverSide.getOutputStream(), controlAuth(secret, serverSide, sn),
            helloProvider = hello,
            bridge = bridge,
        )
        Thread { runCatching { session.run() } }.apply { isDaemon = true; start() }
        return session
    }

    @After
    fun tearDown() {
        runCatching { clientAead?.close() }
        runCatching { client.close() }
        runCatching { serverSide.close() }
        runCatching { server.close() }
    }

    private fun send(f: Frame) {
        val a = clientAead
        if (a == null) ProtocolCodec.writeFrame(client.getOutputStream(), f)
        else ProtocolCodec.writeEncrypted(client.getOutputStream(), a, f)
    }

    private fun recv(): Frame {
        val a = clientAead
        return if (a == null) ProtocolCodec.readFrame(client.getInputStream())
        else ProtocolCodec.readEncrypted(client.getInputStream(), a)
    }

    private fun hello(role: SessionRole?): Frame {
        val kp = EcdhP256.generateKeyPair()
        val tail = role?.let { byteArrayOf(it.code.toByte()) } ?: ByteArray(0)
        send(Frame(FrameKind.AuthHello, 0, byteArrayOf(Auth.VERSION.toByte()) + cn + kp.publicBytes + tail))
        val reply = recv()
        if (reply.kind == FrameKind.AuthChallenge) {
            val srvNonce = reply.payload.copyOfRange(0, Auth.NONCE_LEN)
            val srvPub = reply.payload.copyOfRange(Auth.NONCE_LEN, reply.payload.size)
            send(Frame(FrameKind.AuthHello, 0, Auth.clientProof(secret, cn, srvNonce, kp.publicBytes, srvPub, role), Auth.FLAG_PROOF))
            val ok = recv()
            assertEquals(FrameKind.AuthOk, ok.kind)
            val shared = EcdhP256.agree(kp.privateKey, srvPub)
            clientAead = AeadSession.derive(secret, shared, cn, srvNonce, AeadRole.CLIENT)
        }
        kp.destroy()
        return reply
    }

    private fun call(method: String, body: ByteArray = ByteArray(0)): Pair<Int, ByteArray> {
        val id = nextId++
        val m = method.toByteArray()
        val payload = ByteBuffer.allocate(2 + m.size + body.size).order(ByteOrder.LITTLE_ENDIAN)
            .putShort(m.size.toShort()).put(m).put(body).array()
        send(Frame(FrameKind.RpcRequest, id, payload))
        while (true) {
            val f = recv()
            if (f.kind != FrameKind.RpcResponse || f.streamId != id) continue
            val status = (f.payload[0].toInt() and 0xFF) or ((f.payload[1].toInt() and 0xFF) shl 8)
            return status to f.payload.copyOfRange(2, f.payload.size)
        }
    }

    /** A bridge role must never get the RPC surface, even if it reaches a CompanionSession. */
    @Test
    fun `companion session refuses the bridge role before the challenge`() {
        start()
        val reply = hello(SessionRole.AdbBridge)
        assertEquals(FrameKind.AuthErr, reply.kind)
        assertEquals(Auth.ERR_MALFORMED, reply.payload[0].toInt())
    }

    @Test
    fun `explicit control role and absent role are both served`() {
        start()
        hello(SessionRole.Control)
        assertEquals(Rpc.STATUS_OK, call(Rpc.METHOD_SYS_HELLO).first)
        tearDown()
        clientAead = null
        start()
        hello(null)
        assertEquals(Rpc.STATUS_OK, call(Rpc.METHOD_SYS_HELLO).first)
    }

    @Test
    fun `bridge calls go to the backend and return its status`() {
        val c = AdbBridgeController(InMemoryAdbBridgeStore())
        start(bridge = c)
        hello(null)

        val (s0, b0) = call(AdbBridgeWire.METHOD_ARM, byteArrayOf(0xB2.toByte(), 0xFD.toByte()))
        assertEquals("arming needs the switch", Rpc.STATUS_CONFLICT, s0)
        assertEquals(0, b0.size)

        val (s1, b1) = call(AdbBridgeWire.METHOD_SET_ENABLED, byteArrayOf(1))
        assertEquals(Rpc.STATUS_OK, s1)
        assertEquals(AdbBridgeStatus(enabled = true), AdbBridgeWire.decodeStatus(b1))

        val (s2, b2) = call(AdbBridgeWire.METHOD_ARM, byteArrayOf(0xB2.toByte(), 0xFD.toByte()))
        assertEquals(Rpc.STATUS_OK, s2)
        assertEquals(AdbBridgeStatus(true, 64946), AdbBridgeWire.decodeStatus(b2))

        val (s3, b3) = call(AdbBridgeWire.METHOD_DISARM)
        assertEquals(Rpc.STATUS_OK, s3)
        assertEquals(AdbBridgeStatus(enabled = true), AdbBridgeWire.decodeStatus(b3))

        val (s4, b4) = call(AdbBridgeWire.METHOD_SET_ENABLED, byteArrayOf(0))
        assertEquals(Rpc.STATUS_OK, s4)
        assertEquals(AdbBridgeStatus.DISABLED, AdbBridgeWire.decodeStatus(b4))
    }

    @Test
    fun `malformed bridge requests are bad requests`() {
        start(bridge = AdbBridgeController(InMemoryAdbBridgeStore()))
        hello(null)
        // 5037 (adb's server port) is never an armed port.
        assertEquals(Rpc.STATUS_BAD_REQUEST, call(AdbBridgeWire.METHOD_ARM, byteArrayOf(0xAD.toByte(), 0x13)).first)
        assertEquals(Rpc.STATUS_BAD_REQUEST, call(AdbBridgeWire.METHOD_SET_ENABLED, byteArrayOf(2)).first)
        assertEquals(Rpc.STATUS_BAD_REQUEST, call(AdbBridgeWire.METHOD_DISARM, byteArrayOf(0)).first)
    }

    @Test
    fun `without a backend the bridge calls answer 503`() {
        start()
        hello(null)
        assertEquals(Rpc.STATUS_UNAVAILABLE, call(AdbBridgeWire.METHOD_SET_ENABLED, byteArrayOf(1)).first)
    }

    /** sys.hello is rebuilt per call, so the Mac always sees the current switch and port. */
    @Test
    fun `hello reflects the live bridge status`() {
        val c = AdbBridgeController(InMemoryAdbBridgeStore())
        start(bridge = c, hello = {
            Rpc.encodeHello(36, "0.1.0", "V2437", Rpc.CAP_SESSION_ROLES or Rpc.CAP_ADB_BRIDGE, c.status())
        })
        hello(null)
        val before = call(Rpc.METHOD_SYS_HELLO).second
        c.setEnabled(true)
        c.arm(64946)
        val after = call(Rpc.METHOD_SYS_HELLO).second
        val tail = AdbBridgeWire.STATUS_WIRE_LEN
        assertArrayEquals(byteArrayOf(0, 0, 0), before.copyOfRange(before.size - tail, before.size))
        assertArrayEquals(
            byteArrayOf(1, 0xB2.toByte(), 0xFD.toByte()),
            after.copyOfRange(after.size - tail, after.size),
        )
        assertTrue(after.size == before.size)
    }
}

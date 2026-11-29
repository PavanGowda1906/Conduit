package com.conduit.companion

import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.nio.ByteBuffer
import java.nio.ByteOrder

class CompanionSessionTest {
    private val secret = ByteArray(32) { it.toByte() }
    private val cn = ByteArray(16) { 5 }
    private val sn = ByteArray(16) { 6 }
    private val helloBody = Rpc.encodeHello(35, "0.1.0", "Test")

    private lateinit var server: ServerSocket
    private lateinit var client: Socket
    private lateinit var serverSide: Socket
    private lateinit var session: CompanionSession
    private lateinit var thread: Thread

    @Before
    fun setUp() {
        val lo = InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1))
        server = ServerSocket(0, 1, lo)
        client = Socket(lo, server.localPort).apply { soTimeout = 5_000 }
        serverSide = server.accept()
        session = CompanionSession(
            secret, serverSide.getInputStream(), serverSide.getOutputStream(), helloBody, { sn },
        )
        thread = Thread { runCatching { session.run() } }.apply { isDaemon = true; start() }
    }

    @After
    fun tearDown() {
        runCatching { client.close() }
        runCatching { serverSide.close() }
        runCatching { server.close() }
    }

    private fun send(f: Frame) = ProtocolCodec.writeFrame(client.getOutputStream(), f)
    private fun recv() = ProtocolCodec.readFrame(client.getInputStream())

    private fun authenticate() {
        send(Frame(FrameKind.AuthHello, 0, byteArrayOf(Auth.VERSION.toByte()) + cn))
        assertEquals(FrameKind.AuthChallenge, recv().kind)
        send(Frame(FrameKind.AuthHello, 0, Auth.clientProof(secret, cn, sn), Auth.FLAG_PROOF))
        val ok = recv()
        assertEquals(FrameKind.AuthOk, ok.kind)
        assertArrayEquals(Auth.serverProof(secret, cn, sn), ok.payload)
    }

    @Test
    fun pingGetsPongWithSameStreamId() {
        authenticate()
        send(Frame(FrameKind.Ping, 1234))
        val pong = recv()
        assertEquals(FrameKind.Pong, pong.kind)
        assertEquals(1234L, pong.streamId)
    }

    @Test
    fun sysHelloReturnsDeviceInfoAndUnknownMethodIs404() {
        authenticate()
        send(Frame(FrameKind.RpcRequest, 1, byteArrayOf(9, 0) + "sys.hello".toByteArray()))
        val r = recv()
        assertEquals(FrameKind.RpcResponse, r.kind)
        val buf = ByteBuffer.wrap(r.payload).order(ByteOrder.LITTLE_ENDIAN)
        assertEquals(200, buf.short.toInt())
        val body = ByteArray(buf.remaining()).also { buf.get(it) }
        assertArrayEquals(helloBody, body)

        send(Frame(FrameKind.RpcRequest, 2, byteArrayOf(4, 0) + "nope".toByteArray()))
        val nf = recv()
        assertEquals(2L, nf.streamId)
        assertEquals(404, ByteBuffer.wrap(nf.payload).order(ByteOrder.LITTLE_ENDIAN).short.toInt())
    }

    @Test
    fun wrongSecretGetsAuthErrAndClose() {
        send(Frame(FrameKind.AuthHello, 0, byteArrayOf(Auth.VERSION.toByte()) + cn))
        recv()
        send(Frame(FrameKind.AuthHello, 0, Auth.clientProof(ByteArray(32) { 9 }, cn, sn), Auth.FLAG_PROOF))
        val err = recv()
        assertEquals(FrameKind.AuthErr, err.kind)
        assertEquals(Auth.ERR_BAD_PROOF, err.payload[0].toInt())
        thread.join(2_000)
        assertFalse(thread.isAlive)
        assertFalse(session.authenticated)
    }

    @Test
    fun requestsBeforeAuthAreRejected() {
        send(Frame(FrameKind.Ping, 1))
        assertEquals(FrameKind.AuthErr, recv().kind)
    }

    @Test
    fun pushIsDeliveredOnlyAfterAuth() {
        assertFalse(session.sendPush("early"))
        authenticate()
        var waited = 0
        while (!session.authenticated && waited++ < 100) Thread.sleep(10)
        assertTrue(session.sendPush("notif.test", byteArrayOf(1)))
        val p = recv()
        assertEquals(FrameKind.Push, p.kind)
        assertEquals(0L, p.streamId)
    }
}

package com.conduit.companion

import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.nio.ByteBuffer
import java.nio.ByteOrder

/** `handoff.set_screenshot_watch` RPC and `handoff.screenshot` pushes over a loopback socket pair. */
class ScreenshotHandoffSessionTest {
    private val secret = ByteArray(32) { it.toByte() }
    private val cn = ByteArray(16) { 5 }
    private val sn = ByteArray(16) { 6 }
    private val jpeg = byteArrayOf(0xFF.toByte(), 0xD8.toByte(), 0xFF.toByte(), 0xE0.toByte(), 0xFF.toByte(), 0xD9.toByte())

    private class FakeHandoff : ScreenshotHandoffBackend {
        val calls = mutableListOf<String>()
        @Volatile var owner: Any? = null

        @Synchronized
        override fun setScreenshotWatch(owner: Any, enabled: Boolean) {
            calls += "watch:$enabled"
            this.owner = if (enabled) owner else null
        }

        @Synchronized
        override fun sessionClosed(owner: Any) {
            if (this.owner !== owner) return
            calls += "closed"
            this.owner = null
        }
    }

    private val handoff = FakeHandoff()
    private lateinit var server: ServerSocket
    private lateinit var client: Socket
    private lateinit var serverSide: Socket
    private lateinit var session: CompanionSession
    private lateinit var thread: Thread
    private var clientAead: AeadSession? = null

    @Before
    fun setUp() {
        val lo = InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1))
        server = ServerSocket(0, 1, lo)
        client = Socket(lo, server.localPort).apply { soTimeout = 5_000 }
        serverSide = server.accept()
        session = CompanionSession(
            secret.copyOf(), serverSide.getInputStream(), serverSide.getOutputStream(),
            Rpc.encodeHello(35, "0.1.0", "Test"), { sn }, handoff = handoff,
        )
        thread = Thread { runCatching { session.run() } }.apply { isDaemon = true; start() }
        val kp = EcdhP256.generateKeyPair()
        send(Frame(FrameKind.AuthHello, 0, byteArrayOf(Auth.VERSION.toByte()) + cn + kp.publicBytes))
        val ch = recv()
        assertEquals(FrameKind.AuthChallenge, ch.kind)
        val srvPub = ch.payload.copyOfRange(Auth.NONCE_LEN, ch.payload.size)
        send(Frame(FrameKind.AuthHello, 0, Auth.clientProof(secret, cn, sn, kp.publicBytes, srvPub), Auth.FLAG_PROOF))
        assertEquals(FrameKind.AuthOk, recv().kind)
        val shared = EcdhP256.agree(kp.privateKey, srvPub)
        clientAead = AeadSession.derive(secret, shared, cn, sn, AeadRole.CLIENT)
        java.util.Arrays.fill(shared, 0)
        kp.destroy()
        var waited = 0
        while (!session.authenticated && waited++ < 100) Thread.sleep(10)
    }

    @After
    fun tearDown() {
        runCatching { clientAead?.close() }
        runCatching { client.close() }
        runCatching { serverSide.close() }
        runCatching { server.close() }
    }

    private fun send(f: Frame) {
        val session = clientAead
        if (session == null) ProtocolCodec.writeFrame(client.getOutputStream(), f)
        else ProtocolCodec.writeEncrypted(client.getOutputStream(), session, f)
    }

    private fun recv(): Frame {
        val session = clientAead
        return if (session == null) ProtocolCodec.readFrame(client.getInputStream())
        else ProtocolCodec.readEncrypted(client.getInputStream(), session)
    }

    private fun call(id: Long, method: String, body: ByteArray = ByteArray(0)): Pair<Int, ByteArray> {
        send(Frame(FrameKind.RpcRequest, id, WireWriter().string(method, 128).bytes() + body))
        val r = recv()
        assertEquals(FrameKind.RpcResponse, r.kind)
        assertEquals(id, r.streamId)
        val buf = ByteBuffer.wrap(r.payload).order(ByteOrder.LITTLE_ENDIAN)
        val status = buf.short.toInt() and 0xFFFF
        return status to ByteArray(buf.remaining()).also { buf.get(it) }
    }

    private fun topicAndBody(f: Frame): Pair<String, ByteArray> {
        val len = (f.payload[0].toInt() and 0xFF) or ((f.payload[1].toInt() and 0xFF) shl 8)
        return String(f.payload, 2, len) to f.payload.copyOfRange(2 + len, f.payload.size)
    }

    @Test
    fun watchTogglesAndScreenshotPushUsesTheSharedCodec() {
        assertEquals(200, call(1, "handoff.set_screenshot_watch", byteArrayOf(1)).first)
        assertSame(session, handoff.owner)

        val event = ScreenshotEvent(
            mediaId = 77,
            vfsPath = "/Pictures/Screenshots/shot.png",
            name = "shot.png",
            mime = "image/png",
            sizeBytes = 4_096,
            width = 1080,
            height = 2400,
            takenMs = 1_700_000_000_000,
            previewJpeg = jpeg,
        )
        assertTrue(session.pushScreenshot(event))
        val push = recv()
        assertEquals(FrameKind.Push, push.kind)
        val (topic, body) = topicAndBody(push)
        assertEquals("handoff.screenshot", topic)
        assertEquals(event, HandoffCodec.decodeEvent(body))

        assertEquals(200, call(2, "handoff.set_screenshot_watch", byteArrayOf(0)).first)
        assertNull(handoff.owner)
        assertEquals(listOf("watch:true", "watch:false"), handoff.calls)

        assertEquals(400, call(3, "handoff.set_screenshot_watch", ByteArray(0)).first)
        assertEquals(400, call(4, "handoff.set_screenshot_watch", byteArrayOf(2)).first)
    }

    @Test
    fun disconnectClosesTheWatcher() {
        assertEquals(200, call(1, "handoff.set_screenshot_watch", byteArrayOf(1)).first)
        assertSame(session, handoff.owner)
        client.close()
        thread.join(5_000)
        assertTrue(!thread.isAlive)
        assertNull(handoff.owner)
        assertEquals(listOf("watch:true", "closed"), handoff.calls)
    }

    @Test
    fun unavailableBackendAnswers503() {
        val lo = InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1))
        val srv = ServerSocket(0, 1, lo)
        val cl = Socket(lo, srv.localPort).apply { soTimeout = 5_000 }
        val sv = srv.accept()
        val s = CompanionSession(secret.copyOf(), sv.getInputStream(), sv.getOutputStream(), ByteArray(0), { sn })
        val t = Thread { runCatching { s.run() } }.apply { isDaemon = true; start() }
        try {
            val kp = EcdhP256.generateKeyPair()
            ProtocolCodec.writeFrame(cl.getOutputStream(), Frame(FrameKind.AuthHello, 0, byteArrayOf(Auth.VERSION.toByte()) + cn + kp.publicBytes))
            val ch = ProtocolCodec.readFrame(cl.getInputStream())
            val srvPub = ch.payload.copyOfRange(Auth.NONCE_LEN, ch.payload.size)
            ProtocolCodec.writeFrame(cl.getOutputStream(), Frame(FrameKind.AuthHello, 0, Auth.clientProof(secret, cn, sn, kp.publicBytes, srvPub), Auth.FLAG_PROOF))
            ProtocolCodec.readFrame(cl.getInputStream())
            val shared = EcdhP256.agree(kp.privateKey, srvPub)
            AeadSession.derive(secret, shared, cn, sn, AeadRole.CLIENT).use { aead ->
                java.util.Arrays.fill(shared, 0)
                kp.destroy()
                ProtocolCodec.writeEncrypted(
                    cl.getOutputStream(), aead,
                    Frame(FrameKind.RpcRequest, 1, WireWriter().string("handoff.set_screenshot_watch", 128).bytes() + byteArrayOf(1)),
                )
                val r = ProtocolCodec.readEncrypted(cl.getInputStream(), aead)
                assertEquals(503, ByteBuffer.wrap(r.payload).order(ByteOrder.LITTLE_ENDIAN).short.toInt())
            }
        } finally {
            cl.close(); sv.close(); srv.close(); t.join(2_000)
        }
    }
}

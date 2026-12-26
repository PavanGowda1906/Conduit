package com.conduit.companion

import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.nio.ByteBuffer
import java.nio.ByteOrder

/** `media.*` RPC dispatch and sealed `Media` frames from a real `CompanionSession`. */
class MediaSessionTest {
    private val secret = ByteArray(32) { it.toByte() }
    private val cn = ByteArray(16) { 5 }
    private val sn = ByteArray(16) { 6 }

    private class FakeMedia : MediaBackend {
        val calls = mutableListOf<String>()
        @Volatile var sink: MediaSink? = null
        @Volatile var closedOwner: Any? = null

        override fun cameraStart(owner: Any, config: CameraConfig, sink: MediaSink): ByteArray {
            calls += "camera:${config.maxEdge}"
            this.sink = sink
            return MediaWire.encodeStartReply(11, MediaPhase.Starting)
        }
        override fun cameraUpdate(owner: Any, update: CameraUpdate) { calls += "update" }
        override fun cameraStop(owner: Any) { calls += "camera-stop" }
        override fun mirrorStart(owner: Any, config: MirrorConfig, sink: MediaSink): ByteArray {
            calls += "mirror"
            return MediaWire.encodeStartReply(12, MediaPhase.AwaitingConsent)
        }
        override fun mirrorStop(owner: Any) { calls += "mirror-stop" }
        override fun input(owner: Any, event: InputEvent) {
            throw DeviceException(Rpc.STATUS_UNAVAILABLE, "view-only")
        }
        override fun touch(owner: Any, event: TouchEvent) { calls += "touch:${event.action}" }
        override fun scroll(owner: Any, event: ScrollEvent) { calls += "scroll:${event.dy}" }
        override fun key(owner: Any, key: KeyPress) { calls += "key:${key.keycode}" }
        override fun text(owner: Any, text: String) { calls += "text:${text.length}" }
        override fun edit(owner: Any, action: EditAction) { calls += "edit:$action" }
        override fun requestKeyframe(owner: Any, streamId: Int) { calls += "kf:$streamId" }
        override fun sessionClosed(owner: Any) { closedOwner = owner }
    }

    private val media = FakeMedia()
    private lateinit var server: ServerSocket
    private lateinit var client: Socket
    private lateinit var serverSide: Socket
    private lateinit var session: CompanionSession
    private var clientAead: AeadSession? = null

    @Before
    fun setUp() {
        val lo = InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1))
        server = ServerSocket(0, 1, lo)
        client = Socket(lo, server.localPort).apply { soTimeout = 5_000 }
        serverSide = server.accept()
        session = CompanionSession(serverSide.getInputStream(), serverSide.getOutputStream(), controlAuth(secret, serverSide, sn), helloProvider = { Rpc.encodeHello(35, "0.1.0", "Test") }, media = media,
        )
        Thread { runCatching { session.run() } }.apply { isDaemon = true; start() }
        val kp = EcdhP256.generateKeyPair()
        send(Frame(FrameKind.AuthHello, 0, byteArrayOf(Auth.VERSION.toByte()) + cn + kp.publicBytes))
        val ch = recv()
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
        val s = clientAead
        if (s == null) ProtocolCodec.writeFrame(client.getOutputStream(), f)
        else ProtocolCodec.writeEncrypted(client.getOutputStream(), s, f)
    }

    private fun recv(): Frame {
        val s = clientAead
        return if (s == null) ProtocolCodec.readFrame(client.getInputStream())
        else ProtocolCodec.readEncrypted(client.getInputStream(), s)
    }

    private fun call(id: Long, method: String, body: ByteArray = ByteArray(0)): Pair<Int, ByteArray> {
        send(Frame(FrameKind.RpcRequest, id, WireWriter().string(method, 128).bytes() + body))
        val r = recv()
        assertEquals(FrameKind.RpcResponse, r.kind)
        val buf = ByteBuffer.wrap(r.payload).order(ByteOrder.LITTLE_ENDIAN)
        val status = buf.short.toInt() and 0xFFFF
        return status to ByteArray(buf.remaining()).also { buf.get(it) }
    }

    @Test
    fun mediaRpcsDispatchAndSealedVideoDecodesOnTheMac() {
        val camBody = WireWriter().u8(0).u16(1280).u8(30).u32(6_000_000).u16(100).bool(false).u16(0xFFFF).bytes()
        val (status, body) = call(1, MediaWire.METHOD_CAMERA_START, camBody)
        assertEquals(200, status)
        assertEquals(11, MediaWire.decodeStreamId(body.copyOf(4)))
        assertEquals(200, call(2, MediaWire.METHOD_MIRROR_START, WireWriter().u16(1600).u8(60).u32(8_000_000).bytes()).first)
        assertEquals(400, call(3, MediaWire.METHOD_MIRROR_START, WireWriter().u16(1).u8(60).u32(8_000_000).bytes()).first)
        assertEquals(503, call(4, MediaWire.METHOD_INPUT, WireWriter().u8(1).u16(0).u16(0).u16(0).u16(0).u16(40).bytes()).first)
        assertEquals(200, call(5, MediaWire.METHOD_REQUEST_KEYFRAME, WireWriter().u32(11).bytes()).first)
        assertEquals(400, call(6, MediaWire.METHOD_CAMERA_STOP, byteArrayOf(1)).first)
        assertEquals(200, call(7, MediaWire.METHOD_CAMERA_STOP).first)
        // Live pointer and wheel steps reach the backend; malformed ones are a 400.
        assertEquals(200, call(8, MediaWire.METHOD_TOUCH, WireWriter().u8(1).u8(0).u8(1).u16(9).u16(9).u16(0).bytes()).first)
        assertEquals(400, call(9, MediaWire.METHOD_TOUCH, WireWriter().u8(3).u8(0).u8(0).bytes()).first)
        assertEquals(200, call(10, MediaWire.METHOD_SCROLL, WireWriter().u16(1).u16(2).i16(0).i16(-300).bytes()).first)
        assertEquals(200, call(11, MediaWire.METHOD_KEY, WireWriter().u16(66).u32(1).bytes()).first)
        assertEquals(200, call(12, MediaWire.METHOD_TEXT, "hi ✓".toByteArray()).first)
        assertEquals(400, call(13, MediaWire.METHOD_TEXT, byteArrayOf(0xFF.toByte())).first)
        assertEquals(200, call(14, MediaWire.METHOD_EDIT, byteArrayOf(4)).first)
        assertEquals(
            listOf("camera:1280", "mirror", "kf:11", "camera-stop", "touch:Down", "scroll:-300", "key:66", "text:4", "edit:Paste"),
            media.calls,
        )

        val au = byteArrayOf(0, 0, 0, 1, 0x65, 1, 2, 3)
        assertTrue(media.sink!!.sendChunk(EncodedChunk(11, MediaWire.FLAG_KEY, 99, 1280, 720, 90, au)))
        val f = recv()
        assertEquals(FrameKind.Media, f.kind)
        assertEquals(11L, f.streamId)
        val h = ByteBuffer.wrap(f.payload).order(ByteOrder.LITTLE_ENDIAN)
        assertEquals(11, h.int)
        assertEquals(MediaWire.FLAG_KEY, h.get().toInt())
        assertEquals(99L, h.long)
        assertEquals(1280, h.short.toInt())
        assertEquals(720, h.short.toInt())
        assertEquals(90, h.short.toInt())
        assertArrayEquals(au, f.payload.copyOfRange(MediaWire.HEADER_LEN, f.payload.size))

        assertTrue(media.sink!!.sendState(StreamState(11, MediaKind.Camera, MediaPhase.Streaming)))
        val push = recv()
        assertEquals(FrameKind.Push, push.kind)

        session.close()
        assertTrue(media.closedOwner === session)
        assertTrue(!media.sink!!.sendChunk(EncodedChunk(11, MediaWire.FLAG_KEY, 100, 1280, 720, 90, au)))
    }
}

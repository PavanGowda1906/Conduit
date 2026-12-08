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

/** `handoff.read_shared`/`release_shared`/`open_url`/`open_file` RPCs and `handoff.share` pushes. */
class ShareSessionTest {
    private val secret = ByteArray(32) { it.toByte() }
    private val cn = ByteArray(16) { 5 }
    private val sn = ByteArray(16) { 6 }
    private val file = ByteArray(20) { (it + 1).toByte() }

    private class FakeShare(val file: ByteArray) : ShareBackend {
        val urls = mutableListOf<String>()
        val files = mutableListOf<String>()
        val released = mutableListOf<Long>()

        override fun readShared(shareId: Long, index: Int, offset: Long, length: Int): ByteArray {
            if (shareId != 77L || index != 0) throw VfsException(Rpc.STATUS_NOT_FOUND, "unknown")
            val start = offset.toInt().coerceAtMost(file.size)
            return file.copyOfRange(start, (start + length).coerceAtMost(file.size))
        }

        override fun releaseShared(shareId: Long) { released += shareId }
        override fun openUrl(url: String) { urls += url }
        override fun openFile(vfsPath: String) { files += vfsPath }
    }

    private val share = FakeShare(file)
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
        session = CompanionSession(serverSide.getInputStream(), serverSide.getOutputStream(), controlAuth(secret, serverSide, sn), helloProvider = { Rpc.encodeHello(35, "0.1.0", "Test") }, share = share,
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

    private fun readReq(id: Long, index: Int, offset: Long, len: Long) =
        WireWriter().u64(id).u16(index).u64(offset).u32(len).bytes()

    @Test
    fun pullsSharedBytesInChunksAndReleases() {
        val a = call(1, ShareCodec.METHOD_READ_SHARED, readReq(77, 0, 0, 12))
        val b = call(2, ShareCodec.METHOD_READ_SHARED, readReq(77, 0, 12, 12))
        val eof = call(3, ShareCodec.METHOD_READ_SHARED, readReq(77, 0, 20, 12))
        assertEquals(200, a.first)
        assertArrayEquals(file, a.second + b.second)
        assertEquals(0, eof.second.size)
        assertEquals(404, call(4, ShareCodec.METHOD_READ_SHARED, readReq(78, 0, 0, 1)).first)
        assertEquals(400, call(5, ShareCodec.METHOD_READ_SHARED, readReq(77, 0, 0, 0)).first)
        assertEquals(200, call(6, ShareCodec.METHOD_RELEASE_SHARED, WireWriter().u64(77).bytes()).first)
        assertEquals(listOf(77L), share.released)
    }

    @Test
    fun openRequestsAreValidatedBeforeReachingTheBackend() {
        assertEquals(200, call(1, ShareCodec.METHOD_OPEN_URL, WireWriter().string("https://example.com/x", 2048).bytes()).first)
        assertEquals(400, call(2, ShareCodec.METHOD_OPEN_URL, WireWriter().string("javascript:alert(1)", 2048).bytes()).first)
        assertEquals(400, call(3, ShareCodec.METHOD_OPEN_URL, WireWriter().string("file:///etc/hosts", 2048).bytes()).first)
        assertEquals(200, call(4, ShareCodec.METHOD_OPEN_FILE, WireWriter().string("/Download/Conduit/a.pdf", 4096).bytes()).first)
        assertEquals(400, call(5, ShareCodec.METHOD_OPEN_FILE, WireWriter().string("/Download/Conduit/../x", 4096).bytes()).first)
        assertEquals(listOf("https://example.com/x"), share.urls)
        assertEquals(listOf("/Download/Conduit/a.pdf"), share.files)
    }

    @Test
    fun sharePushUsesTheSharedCodec() {
        val event = ShareEvent(9, ShareContent.Clipboard("hello"))
        assertTrue(session.pushShare(event))
        val push = recv()
        assertEquals(FrameKind.Push, push.kind)
        val len = (push.payload[0].toInt() and 0xFF) or ((push.payload[1].toInt() and 0xFF) shl 8)
        assertEquals(ShareCodec.TOPIC_SHARE, String(push.payload, 2, len))
        assertEquals(event, ShareCodec.decodeEvent(push.payload.copyOfRange(2 + len, push.payload.size)))
    }
}

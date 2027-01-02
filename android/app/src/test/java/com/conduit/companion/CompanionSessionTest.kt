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
    private val backend = FakeBackend()
    private val vfsPlatform = FakePlatform()
    private lateinit var vfsRoot: java.io.File
    private lateinit var vfsStaging: java.io.File
    private lateinit var vfs: AndroidVfsBackend
    private var clientAead: AeadSession? = null
    @Volatile private var lanBody: ByteArray? = null

    private class FakeBackend : NotificationBackend {
        var snapshot = NotificationSnapshot(false, emptyList())
        val calls = mutableListOf<String>()
        val pictures = mutableMapOf<String, ByteArray>()
        var missingMethod = false
        override fun snapshot() = if (missingMethod) throw NoSuchMethodError("not on this Android") else snapshot
        override fun reply(key: String, text: String): Int {
            calls += "reply:$key:$text"
            return if (key == "gone") Rpc.STATUS_NOT_FOUND else Rpc.STATUS_OK
        }
        override fun action(key: String, index: Int): Int {
            calls += "action:$key:$index"
            return Rpc.STATUS_OK
        }
        override fun dismiss(key: String): Int {
            calls += "dismiss:$key"
            return Rpc.STATUS_CONFLICT
        }
        override fun open(key: String): Int {
            calls += "open:$key"
            return Rpc.STATUS_OK
        }
        override fun picture(key: String): ByteArray? {
            calls += "picture:$key"
            return pictures[key]
        }
        override fun clearAll(): Int {
            calls += "clear"
            return Rpc.STATUS_OK
        }
        override fun permissions() = PermissionsState(true, true, false, false)
    }

    @Before
    fun setUp() {
        vfsRoot = java.nio.file.Files.createTempDirectory("vfsroot").toFile()
        vfsStaging = java.nio.file.Files.createTempDirectory("vfsstage").toFile()
        java.io.File(vfsRoot, "Download").mkdirs()
        java.io.File(vfsRoot, "Download/a.txt").writeText("hello world")
        vfs = AndroidVfsBackend(vfsRoot, vfsStaging, vfsPlatform)
        val lo = InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1))
        server = ServerSocket(0, 1, lo)
        client = Socket(lo, server.localPort).apply { soTimeout = 5_000 }
        serverSide = server.accept()
        session = CompanionSession(serverSide.getInputStream(), serverSide.getOutputStream(), controlAuth(secret, serverSide, sn), helloProvider = { helloBody },
            backend = backend,
            vfs = vfs,
            lanStatus = { lanBody },
        )
        thread = Thread { runCatching { session.run() } }.apply { isDaemon = true; start() }
    }

    @After
    fun tearDown() {
        runCatching { clientAead?.close() }
        runCatching { client.close() }
        runCatching { serverSide.close() }
        runCatching { server.close() }
        vfsRoot.deleteRecursively()
        vfsStaging.deleteRecursively()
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

    private fun authenticate() {
        val kp = EcdhP256.generateKeyPair()
        send(Frame(FrameKind.AuthHello, 0, byteArrayOf(Auth.VERSION.toByte()) + cn + kp.publicBytes))
        val ch = recv()
        assertEquals(FrameKind.AuthChallenge, ch.kind)
        val srvNonce = ch.payload.copyOfRange(0, Auth.NONCE_LEN)
        val srvPub = ch.payload.copyOfRange(Auth.NONCE_LEN, ch.payload.size)
        send(Frame(FrameKind.AuthHello, 0, Auth.clientProof(secret, cn, srvNonce, kp.publicBytes, srvPub), Auth.FLAG_PROOF))
        val ok = recv()
        assertEquals(FrameKind.AuthOk, ok.kind)
        assertArrayEquals(Auth.serverProof(secret, cn, srvNonce, kp.publicBytes, srvPub), ok.payload)
        val shared = EcdhP256.agree(kp.privateKey, srvPub)
        clientAead = AeadSession.derive(secret, shared, cn, srvNonce, AeadRole.CLIENT)
        java.util.Arrays.fill(shared, 0)
        kp.destroy()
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
        val kp = EcdhP256.generateKeyPair()
        send(Frame(FrameKind.AuthHello, 0, byteArrayOf(Auth.VERSION.toByte()) + cn + kp.publicBytes))
        val ch = recv()
        val srvPub = ch.payload.copyOfRange(Auth.NONCE_LEN, ch.payload.size)
        send(Frame(FrameKind.AuthHello, 0, Auth.clientProof(ByteArray(32) { 9 }, cn, sn, kp.publicBytes, srvPub), Auth.FLAG_PROOF))
        kp.destroy()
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

    private fun str(s: String): ByteArray {
        val b = s.toByteArray()
        return byteArrayOf((b.size and 0xFF).toByte(), (b.size shr 8).toByte()) + b
    }

    /** Sends an RPC and returns (status, body). */
    private fun call(id: Long, method: String, body: ByteArray = ByteArray(0)): Pair<Int, ByteArray> {
        send(Frame(FrameKind.RpcRequest, id, str(method) + body))
        val r = recv()
        assertEquals(FrameKind.RpcResponse, r.kind)
        assertEquals(id, r.streamId)
        val buf = ByteBuffer.wrap(r.payload).order(ByteOrder.LITTLE_ENDIAN)
        val status = buf.short.toInt() and 0xFFFF
        return status to ByteArray(buf.remaining()).also { buf.get(it) }
    }

    private fun record(id: Int) = NotificationCodec.record(
        "0|com.chat|$id|null|1", "com.chat", "Chat", id, null, 1L, false, false, "T", "Body", emptyList(),
    )

    @Test
    fun notifListReportsSnapshotAndListenerState() {
        authenticate()
        val (s1, b1) = call(1, "notif.list")
        assertEquals(200, s1)
        assertArrayEquals(byteArrayOf(0, 0, 0), b1) // unbound, empty
        backend.snapshot = NotificationSnapshot(true, listOf(record(1)))
        val (s2, b2) = call(2, "notif.list")
        assertEquals(200, s2)
        assertArrayEquals(NotificationCodec.encodeSnapshot(backend.snapshot), b2)
    }

    /** Samsung J6, Android 11 (2026-12-25): a call newer than the phone took the whole app down. */
    @Test
    fun aCallThisAndroidDoesNotHaveFailsOnlyThatRequest() {
        authenticate()
        backend.missingMethod = true
        assertEquals(Rpc.STATUS_INTERNAL, call(1, "notif.list").first)
        backend.missingMethod = false
        assertEquals(200, call(2, "notif.list").first)
    }

    @Test
    fun notificationCommandsForwardToBackend() {
        authenticate()
        assertEquals(200, call(1, "notif.reply", str("k1") + str("hello")).first)
        assertEquals(404, call(2, "notif.reply", str("gone") + str("hi")).first)
        assertEquals(200, call(3, "notif.action", str("k1") + byteArrayOf(2)).first)
        assertEquals(409, call(4, "notif.dismiss", str("k1")).first)
        assertEquals(200, call(5, "notif.clear").first)
        assertEquals(200, call(7, "notif.open", str("k1")).first)
        assertEquals(listOf("reply:k1:hello", "reply:gone:hi", "action:k1:2", "dismiss:k1", "clear", "open:k1"), backend.calls)
        val (s, perms) = call(6, "sys.permissions")
        assertEquals(200, s)
        assertArrayEquals(byteArrayOf(1, 1, 0, 0), perms)
    }

    @Test
    fun `an alert's picture is a small PNG or not there`() {
        authenticate()
        val png = byteArrayOf(0x89.toByte(), 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 1)
        backend.pictures["k1"] = png
        backend.pictures["jpeg"] = byteArrayOf(0xFF.toByte(), 0xD8.toByte(), 0xFF.toByte())
        backend.pictures["large"] = png.copyOf(NotificationCodec.MAX_PICTURE_LEN + 1)
        val (status, body) = call(1, "notif.picture", str("k1"))
        assertEquals(200, status)
        assertArrayEquals(png, body)
        listOf("none", "jpeg", "large").forEachIndexed { i, key ->
            assertEquals(key, 404, call(2L + i, "notif.picture", str(key)).first)
        }
        assertEquals(400, call(9, "notif.picture", str("")).first)
    }

    @Test
    fun sysLanReturnsTheCurrentStatusAndRejectsABody() {
        authenticate()
        assertEquals(404, call(1, "sys.lan").first)
        lanBody = LanStatusCodec.encode(
            LanStatusCodec.LanStatus(true, true, 27777, listOf(java.net.InetAddress.getByName("10.20.30.175") as java.net.Inet4Address)),
        )
        val (s, body) = call(2, "sys.lan")
        assertEquals(200, s)
        assertArrayEquals(lanBody, body)
        assertEquals(400, call(3, "sys.lan", byteArrayOf(1)).first)
    }

    @Test
    fun malformedNotificationRequestsAre400() {
        authenticate()
        assertEquals(400, call(1, "notif.reply", str("k1")).first)
        assertEquals(400, call(2, "notif.action", str("k1")).first)
        assertEquals(400, call(3, "notif.dismiss", str("")).first)
        assertEquals(400, call(4, "notif.clear", byteArrayOf(1)).first)
        assertEquals(400, call(5, "notif.open", str("")).first)
        assertTrue(backend.calls.isEmpty())
    }

    @Test
    fun unavailableBackendIs503() {
        // A session without a listener backend reports it honestly.
        val lo = InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1))
        ServerSocket(0, 1, lo).use { srv ->
            Socket(lo, srv.localPort).use { c ->
                c.soTimeout = 5_000
                srv.accept().use { s ->
                    val plain = CompanionSession(s.getInputStream(), s.getOutputStream(), controlAuth(secret, s, sn), helloProvider = { helloBody })
                    Thread { runCatching { plain.run() } }.apply { isDaemon = true; start() }
                    val kp = EcdhP256.generateKeyPair()
                    ProtocolCodec.writeFrame(c.getOutputStream(), Frame(FrameKind.AuthHello, 0, byteArrayOf(Auth.VERSION.toByte()) + cn + kp.publicBytes))
                    val ch = ProtocolCodec.readFrame(c.getInputStream())
                    val srvPub = ch.payload.copyOfRange(Auth.NONCE_LEN, ch.payload.size)
                    ProtocolCodec.writeFrame(c.getOutputStream(), Frame(FrameKind.AuthHello, 0, Auth.clientProof(secret, cn, sn, kp.publicBytes, srvPub), Auth.FLAG_PROOF))
                    ProtocolCodec.readFrame(c.getInputStream())
                    val shared = EcdhP256.agree(kp.privateKey, srvPub)
                    AeadSession.derive(secret, shared, cn, sn, AeadRole.CLIENT).use { aead ->
                        java.util.Arrays.fill(shared, 0)
                        kp.destroy()
                        ProtocolCodec.writeEncrypted(
                            c.getOutputStream(), aead,
                            Frame(FrameKind.RpcRequest, 9, str("notif.dismiss") + str("k")),
                        )
                        val r = ProtocolCodec.readEncrypted(c.getInputStream(), aead)
                        assertEquals(503, ByteBuffer.wrap(r.payload).order(ByteOrder.LITTLE_ENDIAN).short.toInt())
                    }
                }
            }
        }
    }

    @Test
    fun notificationEventsArePushedImmediately() {
        assertFalse(session.pushNotification(NotificationEvent.Added(record(1))))
        authenticate()
        var waited = 0
        while (!session.authenticated && waited++ < 100) Thread.sleep(10)

        val events = listOf(
            NotificationEvent.Added(record(1)),
            NotificationEvent.Updated(record(1)),
            NotificationEvent.Removed(record(1).ref),
            NotificationEvent.ListenerState(false),
        )
        for (ev in events) assertTrue(session.pushNotification(ev))
        for (ev in events) {
            val p = recv()
            assertEquals(FrameKind.Push, p.kind)
            assertEquals(0L, p.streamId)
            val topic = str(ev.topic)
            assertArrayEquals(topic, p.payload.copyOfRange(0, topic.size))
            assertArrayEquals(NotificationCodec.encodeEvent(ev), p.payload.copyOfRange(topic.size, p.payload.size))
        }
    }

    private fun u32(v: Long) = WireWriter().u32(v).bytes()
    private fun u64(v: Long) = WireWriter().u64(v).bytes()

    @Test
    fun vfsReadAndStatOverTheWire() {
        authenticate()
        val (s, body) = call(1, "vfs.read", str("/sdcard/Download/a.txt") + u64(6) + u32(100))
        assertEquals(200, s)
        assertArrayEquals(VfsCodec.encodeReadHeader(ReadChunk(11, true, ByteArray(5))) + "world".toByteArray(), body)
        val (s2, stat) = call(2, "vfs.stat", str("/Download/a.txt"))
        assertEquals(200, s2)
        assertArrayEquals(VfsCodec.encodeEntry(vfs.stat("/Download/a.txt")), stat)
        assertEquals(404, call(3, "vfs.stat", str("/Download/none")).first)
        assertEquals(403, call(4, "vfs.stat", str("/Download/../../etc")).first)
        assertEquals(403, call(5, "vfs.delete", str("/sdcard") + byteArrayOf(1)).first)
        assertEquals(400, call(6, "vfs.read", str("/Download/a.txt") + u64(0) + u32(VfsCodec.MAX_CHUNK + 1L)).first)
        assertEquals(416, call(7, "vfs.read", str("/Download/a.txt") + u64(99) + u32(1)).first)
    }

    @Test
    fun vfsUploadOverTheWireAndCleanupOnDisconnect() {
        authenticate()
        val (s, idBytes) = call(1, "vfs.write_open", str("/Download/up.bin") + u64(3) + byteArrayOf(0))
        assertEquals(200, s)
        val id = WireReader(idBytes).u32()
        assertEquals(200, call(2, "vfs.write_chunk", u32(id) + u64(0) + WireWriter().blob(byteArrayOf(1, 2, 3), 10).bytes()).first)
        val (s3, entry) = call(3, "vfs.write_commit", u32(id))
        assertEquals(200, s3)
        assertEquals("/Download/up.bin", VfsCodec.readEntry(WireReader(entry)).path)
        assertArrayEquals(byteArrayOf(1, 2, 3), java.io.File(vfsRoot, "Download/up.bin").readBytes())

        // A staged upload left open is discarded when the session ends.
        assertEquals(200, call(4, "vfs.write_open", str("/Download/left.bin") + u64(0) + byteArrayOf(0)).first)
        assertEquals(1, vfs.openWrites())
        client.close()
        thread.join(3_000)
        assertEquals(0, vfs.openWrites())
        assertEquals(0, vfsStaging.listFiles()!!.size)
    }

    @Test
    fun vfsWithoutPermissionIs403AndPingsStayResponsive() {
        vfsPlatform.access = false
        authenticate()
        assertEquals(403, call(1, "vfs.list", str("/") + u32(0) + u32(10)).first)
        val (s, summary) = call(2, "vfs.storage_summary")
        assertEquals(200, s)
        assertEquals("summary reports all_files_access = false", 0, summary[24].toInt())
        send(Frame(FrameKind.Ping, 77))
        assertEquals(77L, recv().streamId)
    }
}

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

/** `CompanionSession` app catalog / icon / camera RPCs and orientation pushes over a loopback socket pair. */
class AppsCameraSessionTest {
    private val secret = ByteArray(32) { it.toByte() }
    private val cn = ByteArray(16) { 5 }
    private val sn = ByteArray(16) { 6 }
    private val png = byteArrayOf(0x89.toByte(), 'P'.code.toByte(), 'N'.code.toByte(), 'G'.code.toByte(), 0x0D, 0x0A, 0x1A, 0x0A, 1)

    private class FakeApps(private val png: ByteArray) : AppsBackend {
        val iconRequests = mutableListOf<List<String>>()
        var lastIncludeSystem: Boolean? = null

        override fun list(includeSystem: Boolean): List<AppEntry> {
            lastIncludeSystem = includeSystem
            // Deliberately unsorted: the session must still answer sorted by label.
            return listOf(
                AppEntry("com.spotify.music", "Spotify", "9", false, 2),
                AppEntry("com.android.camera", "Camera", "1", true, 1),
            ).filter { includeSystem || !it.isSystem }
        }

        override fun icons(packages: List<String>): List<AppIcon> {
            iconRequests += packages
            return packages.filter { it != "com.missing.app" }.map { AppIcon(it, png) }
        }
    }

    /** Records watch / unwatch calls; [emit] simulates a physical rotation. */
    private class FakeCamera : CameraBackend {
        val calls = mutableListOf<String>()
        @Volatile var owner: Any? = null
        @Volatile var sink: ((OrientationEvent) -> Unit)? = null

        override fun sensors() = CameraSensorResolver.resolve(listOf(CameraSensorResolver.FACING_BACK to 90))

        @Synchronized
        override fun watch(owner: Any, onChange: (OrientationEvent) -> Unit): OrientationEvent {
            calls += "watch"
            this.owner = owner
            sink = onChange
            return OrientationEvent(90, 3)
        }

        @Synchronized
        override fun unwatch(owner: Any) {
            if (this.owner !== owner) return
            calls += "unwatch"
            this.owner = null
            sink = null
        }

        fun emit(e: OrientationEvent) = sink?.invoke(e)
        val watching get() = owner != null

        @Volatile var torchOwner: Any? = null
        @Volatile var torchOn = false
        @Volatile var inUse = false

        @Synchronized
        override fun torch(owner: Any, action: TorchAction): TorchState {
            if (action != TorchAction.Query) {
                if (inUse) throw DeviceException(Rpc.STATUS_CONFLICT, "camera in use")
                torchOn = action == TorchAction.On
                torchOwner = if (torchOn) owner else null
                calls += "torch:${action.name}"
            }
            return TorchState(available = true, on = torchOn)
        }

        @Synchronized
        override fun releaseTorch(owner: Any) {
            if (torchOwner !== owner) return
            calls += "releaseTorch"
            torchOwner = null
            torchOn = false
        }
    }

    private val apps = FakeApps(png)
    private val camera = FakeCamera()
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
            Rpc.encodeHello(35, "0.1.0", "Test"), { sn }, apps = apps, camera = camera,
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
    fun appsListIsSortedAndHonoursSystemFlag() {
        val (s, body) = call(1, "apps.list", byteArrayOf(1))
        assertEquals(200, s)
        assertEquals(true, apps.lastIncludeSystem)
        assertEquals(listOf("Camera", "Spotify"), AppsCameraCodec.decodeAppList(body).map { it.label })
        val (_, userOnly) = call(2, "apps.list", byteArrayOf(0))
        assertEquals(listOf("com.spotify.music"), AppsCameraCodec.decodeAppList(userOnly).map { it.packageName })
        assertEquals(400, call(3, "apps.list", byteArrayOf(2)).first)
    }

    @Test
    fun iconsSkipMissingPackagesAndRejectBadNames() {
        val req = AppsCameraCodec.encodeIconsRequest(listOf("com.spotify.music", "com.missing.app"))
        val (s, body) = call(1, "apps.icons", req)
        assertEquals(200, s)
        assertEquals(listOf(AppIcon("com.spotify.music", png)), AppsCameraCodec.decodeIcons(body))
        val evil = WireWriter().u16(1).string("com.x;reboot", 255).bytes()
        assertEquals(400, call(2, "apps.icons", evil).first)
        val tooMany = WireWriter().u16(65).bytes()
        assertEquals(400, call(3, "apps.icons", tooMany).first)
        assertEquals(1, apps.iconRequests.size)
    }

    @Test
    fun sensorsAnswerWithFallbackFront() {
        val (s, body) = call(1, "camera.sensors")
        assertEquals(200, s)
        assertEquals(CameraSensorInfo(90, 270, hasBack = true, hasFront = false), AppsCameraCodec.decodeSensors(body))
        assertEquals(400, call(2, "camera.sensors", byteArrayOf(0)).first)
    }

    @Test
    fun watchPushesOnlyWhileWatchedAndStopsOnFalse() {
        val (s, body) = call(1, "camera.watch_orientation", byteArrayOf(1))
        assertEquals(200, s)
        assertEquals(OrientationEvent(90, 3), AppsCameraCodec.decodeOrientation(body))
        assertSame(session, camera.owner)

        camera.emit(OrientationEvent(180, 3))
        val push = recv()
        assertEquals(FrameKind.Push, push.kind)
        val (topic, pBody) = topicAndBody(push)
        assertEquals("camera.orientation", topic)
        assertEquals(OrientationEvent(180, 3), AppsCameraCodec.decodeOrientation(pBody))

        val (off, offBody) = call(2, "camera.watch_orientation", byteArrayOf(0))
        assertEquals(200, off)
        assertEquals(0, offBody.size)
        assertNull(camera.sink)
        assertEquals(listOf("watch", "unwatch"), camera.calls)
        assertEquals(400, call(3, "camera.watch_orientation", ByteArray(0)).first)
    }

    @Test
    fun torchSwitchesReadsAndReportsCameraInUse() {
        val (s, body) = call(1, "camera.torch", byteArrayOf(1))
        assertEquals(200, s)
        assertEquals(TorchState(available = true, on = true), AppsCameraCodec.decodeTorch(body))
        assertSame(session, camera.torchOwner)
        assertEquals(TorchState(true, true), AppsCameraCodec.decodeTorch(call(2, "camera.torch", byteArrayOf(2)).second))
        assertEquals(TorchState(true, false), AppsCameraCodec.decodeTorch(call(3, "camera.torch", byteArrayOf(0)).second))
        camera.inUse = true
        assertEquals(409, call(4, "camera.torch", byteArrayOf(1)).first)
        assertEquals(400, call(5, "camera.torch", byteArrayOf(7)).first)
        assertEquals(listOf("torch:On", "torch:Off"), camera.calls)
    }

    @Test
    fun disconnectTurnsOffTheTorchItSwitchedOn() {
        assertEquals(200, call(1, "camera.torch", byteArrayOf(1)).first)
        client.close()
        thread.join(5_000)
        assertTrue(!camera.torchOn)
        assertEquals(listOf("torch:On", "releaseTorch"), camera.calls)
    }

    @Test
    fun disconnectStopsTheListener() {
        assertEquals(200, call(1, "camera.watch_orientation", byteArrayOf(1)).first)
        assertTrue(camera.watching)
        client.close()
        thread.join(5_000)
        assertTrue(!camera.watching)
        assertEquals(listOf("watch", "unwatch"), camera.calls)
    }

    @Test
    fun staleSessionCloseDoesNotStopNewerWatcher() {
        val newer = Any()
        camera.watch(newer) {}
        session.close()
        thread.join(5_000)
        assertSame(newer, camera.owner)
        assertEquals(listOf("watch"), camera.calls)
    }

    @Test
    fun unavailableBackendsAnswer503() {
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
                for ((id, m) in listOf(1L to "apps.list", 2L to "camera.watch_orientation")) {
                    ProtocolCodec.writeEncrypted(
                        cl.getOutputStream(), aead,
                        Frame(FrameKind.RpcRequest, id, WireWriter().string(m, 128).bytes() + byteArrayOf(1)),
                    )
                    val r = ProtocolCodec.readEncrypted(cl.getInputStream(), aead)
                    assertEquals(503, ByteBuffer.wrap(r.payload).order(ByteOrder.LITTLE_ENDIAN).short.toInt())
                }
            }
        } finally {
            cl.close(); sv.close(); srv.close(); t.join(2_000)
        }
    }
}

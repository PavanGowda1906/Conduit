package com.conduit.companion

import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.nio.ByteBuffer
import java.nio.ByteOrder

/** `CompanionSession` clipboard / telemetry / ring RPCs and live pushes over a loopback socket pair. */
class DeviceSessionTest {
    private val secret = ByteArray(32) { it.toByte() }
    private val cn = ByteArray(16) { 5 }
    private val sn = ByteArray(16) { 6 }
    private val png = byteArrayOf(0x89.toByte(), 'P'.code.toByte(), 'N'.code.toByte(), 'G'.code.toByte(), 0x0D, 0x0A, 0x1A, 0x0A, 9)

    private class FakeDevice : DeviceBackend {
        val calls = mutableListOf<String>()
        var focus = true
        var clip = "from phone"
        var image: ClipImage? = null
        var snapshot = TelemetrySnapshot(
            BatteryState(55, false, ChargeSource.None, 280),
            MediaState(true, "app", "Song", "Artist", "Album", true, true, true, null),
            CallState.OFF, false,
        )
        var lastIncludeArtwork: Boolean? = null

        override fun setClipText(text: String) { calls += "set_text:${text.length}"; clip = text }
        override fun getClipText(): String {
            if (!focus) throw DeviceException(403, "focus_required", "focus_required".toByteArray())
            return clip
        }
        override fun setClipImage(mime: String, bytes: ByteArray) { calls += "set_image:$mime:${bytes.size}"; image = ClipImage(mime, bytes) }
        override fun getClipImage() = image ?: throw DeviceException(404, "empty")
        override fun telemetry(includeArtwork: Boolean): TelemetrySnapshot {
            lastIncludeArtwork = includeArtwork
            return if (includeArtwork) snapshot.copy(media = snapshot.media.copy(artworkJpeg = byteArrayOf(1, 2, 3))) else snapshot
        }
        override fun mediaControl(action: Int) { calls += "media:$action" }
        override fun callControl(action: Int) { throw DeviceException(409, "no ringing call") }
        override fun callControls() = CallControls(canMute = true, isMuted = true)
        override fun callCommand(command: CallCommand) { calls += "$command" }
        override fun findContacts(text: String, limit: Int): ContactsFound {
            calls += "contacts:${text.length}:$limit"
            return ContactsFound(listOf(PhoneContact("Ana", "555 0102", "Mobile", true)))
        }
        override fun ringStart(durationMs: Long): Long { calls += "ring:$durationMs"; return durationMs }
        override fun ringStop() { calls += "ring_stop" }
        var phoneTheme = PhoneTheme.UNAVAILABLE
        override fun theme() = phoneTheme
        var receivedMacTheme: MacTheme? = null
        override fun setMacTheme(theme: MacTheme) { receivedMacTheme = theme }

        val commands = mutableListOf<PlayerCommand>()
        val icons = mutableListOf<Pair<String, Int>>()
        var artworkEdge = 0
        var playerError: DeviceException? = null
        override fun player() = playing
        override fun playerCommand(command: PlayerCommand) {
            playerError?.let { throw it }
            commands += command
        }
        override fun playerIcon(packageName: String, icon: Int): ByteArray {
            playerError?.let { throw it }
            icons += packageName to icon
            return PNG
        }
        override fun playerArtwork(maxEdgePx: Int): PlayerArtwork {
            playerError?.let { throw it }
            artworkEdge = maxEdgePx
            return PlayerArtwork(0xCAFEF00D.toInt(), JPEG)
        }
    }

    private companion object {
        val PNG = byteArrayOf(0x89.toByte(), 'P'.code.toByte(), 'N'.code.toByte(), 'G'.code.toByte(), 1)
        val JPEG = byteArrayOf(0xFF.toByte(), 0xD8.toByte(), 0xFF.toByte(), 0xD9.toByte())
        val playing = PlayerState.NONE.copy(
            available = true, packageName = "app", isAdvancing = true, positionMs = 1_000, durationMs = 60_000, speedMilli = 1_000,
            canSeek = true, buttons = listOf(PlayerButton("LIKE", "Like", 7)),
        )
    }

    private val device = FakeDevice()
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
        session = CompanionSession(serverSide.getInputStream(), serverSide.getOutputStream(), controlAuth(secret, serverSide, sn), helloProvider = { Rpc.encodeHello(35, "0.1.0", "Test") }, device = device,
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

    @Test
    fun themeRpcReportsMaterialYouPalette() {
        val (s0, unavailable) = call(1, "theme.get")
        assertEquals(200, s0)
        assertEquals(PhoneTheme.UNAVAILABLE, DeviceCodec.decodeTheme(unavailable))

        device.phoneTheme = PhoneTheme.of(IntArray(PhoneTheme.COLORS) { 0x102030 + it })
        val (s1, body) = call(2, "theme.get")
        assertEquals(200, s1)
        assertEquals(device.phoneTheme, DeviceCodec.decodeTheme(body))
        assertEquals(400, call(3, "theme.get", byteArrayOf(1)).first)

        val mac = MacTheme("Nord", true, IntArray(20) { 0x2E3440 })
        assertEquals(200, call(4, "theme.set", DeviceCodec.encodeMacTheme(mac)).first)
        assertEquals(mac, device.receivedMacTheme)
        assertEquals(400, call(5, "theme.set", byteArrayOf(1, 2)).first)
    }

    @Test
    fun clipboardTextRpcs() {
        assertEquals(200, call(1, "clip.set_text", DeviceCodec.encodeClipText("héllo")).first)
        assertEquals(listOf("set_text:5"), device.calls)
        val (s, body) = call(2, "clip.get_text")
        assertEquals(200, s)
        assertEquals("héllo", DeviceCodec.decodeClipText(body))

        device.focus = false
        val (blocked, reason) = call(3, "clip.get_text")
        assertEquals(403, blocked)
        assertEquals("focus_required", String(reason))

        val over = WireWriter().u32((DeviceCodec.MAX_CLIP_TEXT_BYTES + 1).toLong()).bytes()
        assertEquals(413, call(4, "clip.set_text", over).first)
        assertEquals(400, call(5, "clip.set_text", byteArrayOf(1, 2)).first)
    }

    @Test
    fun clipboardImageRpcsValidateMagicBytes() {
        assertEquals(404, call(1, "clip.get_image").first)
        assertEquals(200, call(2, "clip.set_image", DeviceCodec.encodeClipImage(ClipImage("image/png", png))).first)
        assertEquals("set_image:image/png:${png.size}", device.calls.last())
        val (s, body) = call(3, "clip.get_image")
        assertEquals(200, s)
        assertArrayEquals(png, DeviceCodec.decodeClipImage(body).bytes)

        val bad = WireWriter().string("image/png", 64).blob("plain text".toByteArray(), 100).bytes()
        assertEquals(400, call(4, "clip.set_image", bad).first)
        assertEquals(1, device.calls.count { it.startsWith("set_image") })
    }

    @Test
    fun telemetryGetHonoursArtworkFlag() {
        val (s, body) = call(1, "telemetry.get", byteArrayOf(0))
        assertEquals(200, s)
        assertEquals(false, device.lastIncludeArtwork)
        assertEquals(55, DeviceCodec.decodeSnapshot(body).battery.levelPct)
        assertEquals(null, DeviceCodec.decodeSnapshot(body).media.artworkJpeg)

        val (_, withArt) = call(2, "telemetry.get", byteArrayOf(1))
        assertEquals(true, device.lastIncludeArtwork)
        assertArrayEquals(byteArrayOf(1, 2, 3), DeviceCodec.decodeSnapshot(withArt).media.artworkJpeg)
        assertEquals(400, call(3, "telemetry.get", byteArrayOf(7)).first)
    }

    @Test
    fun mediaCallAndRingControl() {
        assertEquals(200, call(1, "media.control", byteArrayOf(2)).first)
        assertEquals(409, call(2, "call.control", byteArrayOf(0)).first)
        assertEquals(200, call(3, "ring.start", DeviceCodec.encodeRingStart(999_999)).first)
        assertEquals(200, call(4, "ring.stop").first)
        assertEquals(400, call(5, "ring.start", byteArrayOf(1)).first)
        assertEquals(listOf("media:2", "ring:30000", "ring_stop"), device.calls)
    }

    @Test
    fun playerRpcs() {
        val (s0, state) = call(1, "player.get")
        assertEquals(200, s0)
        assertEquals(playing, PlayerCodec.decodeState(state))
        assertEquals(400, call(2, "player.get", byteArrayOf(1)).first)

        val like = PlayerCommand("app", PlayerAction.Button("LIKE"))
        val (s1, empty) = call(3, "player.command", PlayerCodec.encodeCommand(like))
        assertEquals(200, s1)
        assertEquals(0, empty.size)
        assertEquals(listOf(like), device.commands)
        assertEquals(400, call(4, "player.command", byteArrayOf(0, 0, 9)).first)

        val (s2, icon) = call(5, "player.icon", PlayerCodec.encodeIconRequest("app", 0x7F080011))
        assertEquals(200, s2)
        assertArrayEquals(PNG, PlayerCodec.decodeIcon(icon))
        assertEquals(listOf("app" to 0x7F080011), device.icons)
        assertEquals(400, call(6, "player.icon", byteArrayOf(1)).first)

        val (s3, art) = call(7, "player.artwork", PlayerCodec.encodeArtworkRequest(1024))
        assertEquals(200, s3)
        assertEquals(1024, device.artworkEdge)
        assertEquals(0xCAFEF00D.toInt(), PlayerCodec.decodeArtwork(art).id)
        assertArrayEquals(JPEG, PlayerCodec.decodeArtwork(art).jpeg)
        assertEquals(400, call(8, "player.artwork").first)
    }

    @Test
    fun playerErrorsReachTheMac() {
        var id = 1L
        for (status in listOf(404, 409, 503)) {
            device.playerError = DeviceException(status, "refused")
            val seek = PlayerCodec.encodeCommand(PlayerCommand("app", PlayerAction.Seek(5_000)))
            assertEquals(status, call(id++, "player.command", seek).first)
            assertEquals(status, call(id++, "player.icon", PlayerCodec.encodeIconRequest("app", 7)).first)
            assertEquals(status, call(id++, "player.artwork", PlayerCodec.encodeArtworkRequest(512)).first)
        }
        assertTrue(device.commands.isEmpty())
        for (call in listOf<(DeviceBackend) -> Any>(
            { it.player() }, { it.playerCommand(PlayerCommand("app", PlayerAction.Seek(0))) },
            { it.playerIcon("app", 7) }, { it.playerArtwork(512) },
        )) assertEquals(503, assertThrows(DeviceException::class.java) { call(DeviceBackend.Unavailable) }.status)
    }

    @Test
    fun playerPushFollowsTheMediaPush() {
        fun next(): String {
            val p = recv()
            assertEquals(FrameKind.Push, p.kind)
            return WireReader(p.payload).string(128)
        }
        var now = 0L
        val pushes = PlaybackPushes({ session.pushTelemetry(it) }, { now })
        val song = device.snapshot.media
        pushes.changed(song) { playing }
        assertEquals("telemetry.media", next())
        assertEquals("telemetry.player", next())
        // Only time went by: the media push alone, as ever.
        now = 3_000
        pushes.changed(song) { playing.copy(positionMs = 4_000) }
        pushes.changed(song) { playing.copy(positionMs = 40_000) }
        assertEquals(listOf("telemetry.media", "telemetry.media", "telemetry.player"), List(3) { next() })
    }

    @Test
    fun unavailableBackendAnswers503() {
        // A separate session whose device is the default stub.
        val lo = InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1))
        val srv = ServerSocket(0, 1, lo)
        val cl = Socket(lo, srv.localPort).apply { soTimeout = 5_000 }
        val sv = srv.accept()
        val s = CompanionSession(sv.getInputStream(), sv.getOutputStream(), controlAuth(secret, sv, sn))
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
                    Frame(FrameKind.RpcRequest, 1, WireWriter().string("ring.stop", 128).bytes()),
                )
                val r = ProtocolCodec.readEncrypted(cl.getInputStream(), aead)
                assertEquals(503, ByteBuffer.wrap(r.payload).order(ByteOrder.LITTLE_ENDIAN).short.toInt())
            }
        } finally {
            cl.close(); sv.close(); srv.close(); t.join(2_000)
        }
    }

    @Test
    fun telemetryPushesAreEncodedAndMediaHasNoArtwork() {
        assertTrue(session.pushTelemetry(TelemetryPush.Battery(BatteryState(54, true, ChargeSource.Usb, 290))))
        val b = recv()
        assertEquals(FrameKind.Push, b.kind)
        assertEquals(0L, b.streamId)
        val topicLen = (b.payload[0].toInt() and 0xFF) or ((b.payload[1].toInt() and 0xFF) shl 8)
        assertEquals("telemetry.battery", String(b.payload, 2, topicLen))
        assertEquals(54, DeviceCodec.decodeBattery(b.payload.copyOfRange(2 + topicLen, b.payload.size)).levelPct)

        val art = MediaState(true, "app", "Song", "Artist", "Album", true, false, false, byteArrayOf(9, 9))
        assertTrue(session.pushTelemetry(TelemetryPush.Media(art)))
        val m = recv()
        val mLen = (m.payload[0].toInt() and 0xFF) or ((m.payload[1].toInt() and 0xFF) shl 8)
        assertEquals("telemetry.media", String(m.payload, 2, mLen))
        assertEquals(null, DeviceCodec.decodeMedia(m.payload.copyOfRange(2 + mLen, m.payload.size)).artworkJpeg)

        assertTrue(session.pushTelemetry(TelemetryPush.Ring(true)))
        val r = recv()
        assertEquals(1, r.payload.last().toInt())
        assertTrue(session.pushTelemetry(TelemetryPush.Call(CallState.OFF)))
        assertEquals(FrameKind.Push, recv().kind)
    }
}

package com.conduit.companion

import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.Collections
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/** F-15 (InterruptedException on the RPC worker) and F-16 (stream starts racing close()). */
class SessionLifetimeTest {
    private val secret = ByteArray(32) { it.toByte() }
    private val cn = ByteArray(16) { 5 }
    private val sn = ByteArray(16) { 6 }
    private val events: MutableList<String> = Collections.synchronizedList(mutableListOf())
    private val closes = mutableListOf<AutoCloseable>()
    private var clientAead: AeadSession? = null
    private lateinit var client: Socket

    /** Starts that close the session themselves, as if close() raced the call. */
    private inner class RacingMedia(private val interruptInput: Boolean = false) : MediaBackend {
        override fun cameraStart(owner: Any, config: CameraConfig, sink: MediaSink): ByteArray {
            events += "camera-start"
            (owner as CompanionSession).close()
            events += "camera-installed"
            return MediaWire.encodeStartReply(11, MediaPhase.Starting)
        }
        override fun cameraUpdate(owner: Any, update: CameraUpdate) = Unit
        override fun cameraStop(owner: Any) = Unit
        override fun mirrorStart(owner: Any, config: MirrorConfig, sink: MediaSink): ByteArray {
            events += "mirror-start"
            (owner as CompanionSession).close()
            events += "mirror-installed"
            return MediaWire.encodeStartReply(12, MediaPhase.AwaitingConsent)
        }
        override fun mirrorStop(owner: Any) = Unit
        override fun touch(owner: Any, event: TouchEvent) = Unit
        override fun scroll(owner: Any, event: ScrollEvent) = Unit
        override fun key(owner: Any, key: KeyPress) = Unit
        override fun text(owner: Any, text: String) = Unit
        override fun edit(owner: Any, action: EditAction) = Unit
        override fun input(owner: Any, event: InputEvent) {
            if (interruptInput) {
                // What latch.await throws when close() interrupts the worker mid-dispatch.
                throw InterruptedException()
            }
        }
        override fun requestKeyframe(owner: Any, streamId: Int) = Unit
        override fun sessionClosed(owner: Any) { events += "media-closed@${Thread.currentThread().name}" }
    }

    private inner class RacingHandoff : ScreenshotHandoffBackend {
        override fun setScreenshotWatch(owner: Any, enabled: Boolean) {
            events += "watch-start"
            (owner as CompanionSession).close()
            events += "watch-installed"
        }
        override fun sessionClosed(owner: Any) { events += "handoff-closed@${Thread.currentThread().name}" }
    }

    private fun open(media: MediaBackend, handoff: ScreenshotHandoffBackend = ScreenshotHandoffBackend.Unavailable): CompanionSession {
        val lo = InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1))
        val server = ServerSocket(0, 1, lo).also { closes += it }
        client = Socket(lo, server.localPort).apply { soTimeout = 5_000 }.also { closes += it }
        val serverSide = server.accept().also { closes += it }
        val session = CompanionSession(serverSide.getInputStream(), serverSide.getOutputStream(), controlAuth(secret, serverSide, sn), helloProvider = { Rpc.encodeHello(35, "0.1.0", "Test") }, media = media, handoff = handoff,
        )
        Thread { runCatching { session.run() } }.apply { isDaemon = true; start() }
        val kp = EcdhP256.generateKeyPair()
        ProtocolCodec.writeFrame(client.getOutputStream(), Frame(FrameKind.AuthHello, 0, byteArrayOf(Auth.VERSION.toByte()) + cn + kp.publicBytes))
        val ch = ProtocolCodec.readFrame(client.getInputStream())
        val srvPub = ch.payload.copyOfRange(Auth.NONCE_LEN, ch.payload.size)
        ProtocolCodec.writeFrame(
            client.getOutputStream(),
            Frame(FrameKind.AuthHello, 0, Auth.clientProof(secret, cn, sn, kp.publicBytes, srvPub), Auth.FLAG_PROOF),
        )
        assertEquals(FrameKind.AuthOk, ProtocolCodec.readFrame(client.getInputStream()).kind)
        val shared = EcdhP256.agree(kp.privateKey, srvPub)
        clientAead = AeadSession.derive(secret, shared, cn, sn, AeadRole.CLIENT)
        java.util.Arrays.fill(shared, 0)
        kp.destroy()
        var waited = 0
        while (!session.authenticated && waited++ < 100) Thread.sleep(10)
        return session
    }

    private fun sendRpc(method: String, body: ByteArray) {
        ProtocolCodec.writeEncrypted(
            client.getOutputStream(), clientAead!!,
            Frame(FrameKind.RpcRequest, 1, WireWriter().string(method, 128).bytes() + body),
        )
    }

    /**
     * close() itself and run()'s own finally also call sessionClosed, so only a call on the RPC
     * worker made after the start returned proves the post-start re-check (F-16).
     */
    private fun assertStoppedOnWorkerAfter(installed: String, closedEvent: String) {
        val onWorker = "$closedEvent@conduit-rpc"
        var waited = 0
        while (waited++ < 300) {
            val i = events.indexOf(installed)
            if (i >= 0 && events.subList(i + 1, events.size).contains(onWorker)) return
            Thread.sleep(10)
        }
        throw AssertionError("no $onWorker after $installed: ${events.toList()}")
    }

    @After
    fun tearDown() {
        runCatching { clientAead?.close() }
        closes.forEach { runCatching { it.close() } }
    }

    @Test
    fun cameraStartRacingCloseIsStoppedAfterItInstalls() {
        open(RacingMedia())
        sendRpc(MediaWire.METHOD_CAMERA_START, WireWriter().u8(0).u16(1280).u8(30).u32(6_000_000).u16(100).bool(false).u16(0xFFFF).bytes())
        assertStoppedOnWorkerAfter("camera-installed", "media-closed")
    }

    @Test
    fun mirrorStartRacingCloseIsStoppedAfterItInstalls() {
        open(RacingMedia())
        sendRpc(MediaWire.METHOD_MIRROR_START, WireWriter().u16(1600).u8(60).u32(8_000_000).bytes())
        assertStoppedOnWorkerAfter("mirror-installed", "media-closed")
    }

    @Test
    fun screenshotWatchRacingCloseIsStoppedAfterItInstalls() {
        open(RacingMedia(), RacingHandoff())
        sendRpc(HandoffCodec.METHOD_SET_SCREENSHOT_WATCH, WireWriter().bool(true).bytes())
        assertStoppedOnWorkerAfter("watch-installed", "handoff-closed")
    }

    @Test
    fun interruptedRpcWorkerEndsQuietly() {
        val uncaught = arrayOfNulls<Throwable>(1)
        val previous = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { _, e -> synchronized(uncaught) { uncaught[0] = e } }
        try {
            open(RacingMedia(interruptInput = true))
            sendRpc(MediaWire.METHOD_INPUT, WireWriter().u8(1).u16(0).u16(0).u16(0).u16(0).u16(40).bytes())
            Thread.sleep(300)
            assertNull("InterruptedException escaped the RPC worker", synchronized(uncaught) { uncaught[0] })
        } finally {
            Thread.setDefaultUncaughtExceptionHandler(previous)
        }
    }

    @Test
    fun accessibilityDispatchWaitReturnsFalseWhenInterrupted() {
        val latch = CountDownLatch(1)
        Thread.currentThread().interrupt()
        assertFalse(AccessibilityInputPlatform.awaitDispatch(latch, 1_000))
        // The interrupt flag is kept for the caller (and cleared here so JUnit's thread is clean).
        assertTrue(Thread.interrupted())
        latch.countDown()
        assertTrue(AccessibilityInputPlatform.awaitDispatch(latch, 1_000))
        assertTrue(latch.await(0, TimeUnit.MILLISECONDS))
    }
}

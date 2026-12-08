package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.CopyOnWriteArrayList

class WirelessMediaCoordinatorTest {
    private class Sink : MediaSink {
        val chunks = CopyOnWriteArrayList<EncodedChunk>()
        val states = CopyOnWriteArrayList<StreamState>()
        override fun sendChunk(chunk: EncodedChunk): Boolean = chunks.add(chunk)
        override fun sendState(state: StreamState): Boolean = states.add(state)

        fun await(n: Int) {
            val deadline = System.currentTimeMillis() + 2_000
            while (chunks.size < n && System.currentTimeMillis() < deadline) Thread.sleep(5)
        }
    }

    private class FakeCamera : CameraStreamPlatform {
        val calls = CopyOnWriteArrayList<String>()
        var cb: StreamCallbacks? = null
        override fun start(config: CameraConfig, callbacks: StreamCallbacks) {
            calls += "start:${config.lens}"
            cb = callbacks
        }
        override fun update(update: CameraUpdate) { calls += "update:${update.zoomX100}" }
        override fun requestKeyframe() { calls += "keyframe" }
        override fun stop(streamId: Int) {
            calls += "stop"
            stoppedIds += streamId
        }
        val stoppedIds = CopyOnWriteArrayList<Int>()
    }

    private class FakeMirror : MirrorStreamPlatform {
        val calls = CopyOnWriteArrayList<String>()
        var cb: StreamCallbacks? = null
        override fun start(config: MirrorConfig, callbacks: StreamCallbacks): MediaPhase {
            calls += "start"
            cb = callbacks
            return MediaPhase.AwaitingConsent
        }
        override fun requestKeyframe() { calls += "keyframe" }
        override fun stop() { calls += "stop" }
    }

    private class FakeInput(var on: Boolean) : InputPlatform {
        val events = CopyOnWriteArrayList<InputEvent>()
        override val available: Boolean get() = on
        override fun dispatch(event: InputEvent): Boolean = events.add(event)
    }

    private val camera = FakeCamera()
    private val mirror = FakeMirror()
    private val input = FakeInput(on = false)
    private val media = WirelessMediaCoordinator(camera, mirror, input)
    private val owner = Any()
    private val sink = Sink()
    private val cam = CameraConfig(CameraLens.Back, 1280, 30, 6_000_000, 100, false, MediaWire.ROTATION_FOLLOW_GRAVITY)
    private val tap = InputEvent(InputKind.Tap, 100, 200, 100, 200, 40)

    private fun replyId(reply: ByteArray): Int = MediaWire.decodeStreamId(reply.copyOf(4))

    @Test
    fun cameraStreamFlowsThroughTheSenderAndStopsCleanly() {
        val id = replyId(media.cameraStart(owner, cam, sink))
        assertEquals(listOf("start:Back"), camera.calls)
        assertEquals(MediaPhase.Starting, sink.states.last().phase)

        val cb = camera.cb!!
        cb.phase(MediaPhase.Streaming, camera = CameraInfo(CameraLens.Back, torchAvailable = true, maxZoomX100 = 800))
        assertEquals(MediaPhase.Streaming, sink.states.last().phase)
        assertTrue(sink.states.last().torchAvailable)
        assertEquals(800, sink.states.last().maxZoomX100)

        cb.frame(MediaWire.FLAG_KEY or MediaWire.FLAG_CONFIG, 1, 1280, 720, 90, ByteArray(10))
        cb.frame(0, 2, 1280, 720, 90, ByteArray(10))
        sink.await(2)
        assertEquals(listOf(1L, 2L), sink.chunks.map { it.ptsUs })
        assertTrue(sink.chunks.all { it.streamId == id && it.rotation == 90 })

        media.cameraUpdate(owner, CameraUpdate(CameraLens.Back, 200, true, 6_000_000, 0))
        assertEquals("update:200", camera.calls.last())
        media.requestKeyframe(owner, id)
        assertEquals("keyframe", camera.calls.last())

        media.cameraStop(owner)
        assertEquals("stop", camera.calls.last())
        // R-61: the stop names the stream it ends.
        assertEquals(listOf(id), camera.stoppedIds)
        assertEquals(StreamState(id, MediaKind.Camera, MediaPhase.Stopped, StopReason.StoppedByMac, torchAvailable = true, maxZoomX100 = 800), sink.states.last())
        assertNull(media.activeKind)
        // Late frames from the stopped stream are ignored.
        cb.frame(MediaWire.FLAG_KEY, 3, 1280, 720, 90, ByteArray(10))
        Thread.sleep(30)
        assertEquals(2, sink.chunks.size)
    }

    @Test
    fun startingMirrorReplacesTheCameraAndAwaitsConsent() {
        val camId = replyId(media.cameraStart(owner, cam, sink))
        val reply = media.mirrorStart(owner, MirrorConfig(1600, 60, 8_000_000), sink)
        val mirrorId = replyId(reply)
        assertTrue(mirrorId != camId)
        assertEquals(MediaPhase.AwaitingConsent.code, reply[4].toInt())
        assertEquals("stop", camera.calls.last())
        val replaced = sink.states.first { it.streamId == camId && it.phase == MediaPhase.Stopped }
        assertEquals(StopReason.Replaced, replaced.reason)
        assertEquals(MediaPhase.AwaitingConsent, sink.states.last().phase)
        assertEquals(MediaKind.Mirror, media.activeKind)
        // A stale callback from the replaced camera cannot change anything.
        camera.cb!!.phase(MediaPhase.Streaming)
        assertEquals(MediaPhase.AwaitingConsent, sink.states.last().phase)
    }

    @Test
    fun inputRequiresTheOptInServiceAndAStreamingMirrorFromTheSameSession() {
        assertEquals(503, assertThrows(DeviceException::class.java) { media.input(owner, tap) }.status)
        input.on = true
        assertEquals(409, assertThrows(DeviceException::class.java) { media.input(owner, tap) }.status)
        media.mirrorStart(owner, MirrorConfig(1600, 60, 8_000_000), sink)
        // Still waiting for consent.
        assertEquals(409, assertThrows(DeviceException::class.java) { media.input(owner, tap) }.status)
        mirror.cb!!.phase(MediaPhase.Streaming)
        assertTrue(sink.states.last().inputAvailable)
        assertEquals(409, assertThrows(DeviceException::class.java) { media.input(Any(), tap) }.status)
        media.input(owner, tap)
        assertEquals(listOf(tap), input.events)
    }

    @Test
    fun phoneSideStopAndSessionCloseReleaseTheStream() {
        val id = replyId(media.mirrorStart(owner, MirrorConfig(1600, 60, 8_000_000), sink))
        mirror.cb!!.phase(MediaPhase.Stopped, StopReason.StoppedOnPhone)
        assertEquals(StreamState(id, MediaKind.Mirror, MediaPhase.Stopped, StopReason.StoppedOnPhone), sink.states.last())
        assertNull(media.activeKind)

        media.cameraStart(owner, cam, sink)
        val before = sink.states.size
        media.sessionClosed(Any())
        assertEquals(MediaKind.Camera, media.activeKind)
        media.sessionClosed(owner)
        assertNull(media.activeKind)
        assertEquals("stop", camera.calls.last())
        // The session is gone, so no state push is attempted for it.
        assertEquals(before, sink.states.size)
        assertEquals(409, assertThrows(DeviceException::class.java) {
            media.cameraUpdate(owner, CameraUpdate(CameraLens.Back, 100, false, 6_000_000, 0))
        }.status)
    }

    @Test
    fun stopCameraFromPhoneEndsAnyOwnersCameraWithStoppedOnPhone() {
        val id = replyId(media.cameraStart(Any(), cam, sink))
        assertTrue(media.stopCameraFromPhone())
        assertEquals("stop", camera.calls.last())
        val last = sink.states.last()
        assertEquals(id, last.streamId)
        assertEquals(MediaPhase.Stopped, last.phase)
        assertEquals(StopReason.StoppedOnPhone, last.reason)
        assertNull(media.activeKind)
        // A second (stale) tap is a no-op.
        assertEquals(false, media.stopCameraFromPhone())
    }

    @Test
    fun stopCameraFromPhoneNeverStopsAMirror() {
        media.mirrorStart(owner, MirrorConfig(1600, 60, 8_000_000), sink)
        val before = sink.states.size
        assertEquals(false, media.stopCameraFromPhone())
        assertEquals(MediaKind.Mirror, media.activeKind)
        assertTrue(mirror.calls.none { it == "stop" })
        assertEquals(before, sink.states.size)
    }

    @Test
    fun promotionLatchDemotesOnlyAPromotedStream() {
        // R-61: every stop of a promoted stream demotes once; a never-promoted one does not.
        val calls = mutableListOf<Boolean>()
        var allow = false
        val latch = PromotionLatch { on -> calls += on; if (on) allow else true }
        assertFalse(latch.promote()) // refused from the background: awaiting the tap
        latch.demote()
        assertEquals(listOf(true), calls)
        allow = true
        assertTrue(latch.promote())
        latch.demote()
        latch.demote()
        assertEquals(listOf(true, true, false), calls)
        assertFalse(latch.promoted)
    }
}

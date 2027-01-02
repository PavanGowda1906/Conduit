package com.conduit.companion

import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.FileNotFoundException
import java.io.IOException
import java.nio.file.FileSystemException
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

/** Batch 9 (Android services) pure-logic checks. */
class Batch9ServiceTest {
    private fun dummySession() = CompanionSession(
        ByteArrayInputStream(ByteArray(0)), ByteArrayOutputStream(),
        authenticate = { throw AssertionError("never run") },
    )

    @Test
    fun rpcBudgetBoundsCountAndBytesButAlwaysAdmitsIntoAnEmptyQueue() {
        // F-53: the reader never blocks; over budget it answers 503 instead.
        val b = RpcBudget(maxFrames = 3, maxBytes = 100)
        assertTrue(b.tryReserve(1_000)) // alone: admitted whatever its size
        assertFalse(b.tryReserve(1))
        b.release(1_000)
        assertTrue(b.tryReserve(60))
        assertTrue(b.tryReserve(40))
        assertFalse(b.tryReserve(1)) // 101 bytes
        b.release(40)
        assertTrue(b.tryReserve(10))
        assertTrue(b.tryReserve(10))
        assertFalse(b.tryReserve(0)) // 3 frames
    }

    @Test
    fun ioStatusComesFromTheErrnoNotTheMessage() {
        // R-58: typed causes; unlisted errnos no longer all become 500.
        val e = IOException("whatever the platform says")
        assertEquals(Rpc.STATUS_INSUFFICIENT_STORAGE, IoErrno.status(IoErrno.NoSpace, e))
        assertEquals(Rpc.STATUS_INSUFFICIENT_STORAGE, IoErrno.status(IoErrno.Quota, e))
        assertEquals(Rpc.STATUS_FORBIDDEN, IoErrno.status(IoErrno.ReadOnly, e))
        assertEquals(Rpc.STATUS_FORBIDDEN, IoErrno.status(IoErrno.Perm, e))
        assertEquals(Rpc.STATUS_BAD_REQUEST, IoErrno.status(IoErrno.NameTooLong, e))
        assertEquals(Rpc.STATUS_NOT_FOUND, IoErrno.status(IoErrno.Other, FileNotFoundException("x")))
        assertEquals(Rpc.STATUS_INTERNAL, IoErrno.status(IoErrno.Other, e))
        // NIO exceptions carry only strerror text as their reason.
        assertEquals(IoErrno.CrossDevice, IoErrno.fromReason(FileSystemException("a", "b", "Cross-device link").reason))
        assertEquals(IoErrno.NoSpace, IoErrno.fromReason("No space left on device"))
        assertEquals(IoErrno.Other, IoErrno.fromReason(null))
    }

    @Test
    fun oversizeFieldsAreATypeNotAMessage() {
        // R-58: DeviceCodec maps PayloadTooLargeException to 413 without reading the message.
        val tooBig = WireWriter().u32((DeviceCodec.MAX_CLIP_TEXT_BYTES + 1).toLong()).bytes()
        assertThrows(PayloadTooLargeException::class.java) { WireReader(tooBig).blob(DeviceCodec.MAX_CLIP_TEXT_BYTES) }
        val e = assertThrows(DeviceException::class.java) { DeviceCodec.decodeClipText(tooBig) }
        assertEquals(Rpc.STATUS_PAYLOAD_TOO_LARGE, e.status)
    }

    @Test
    fun theComputersSurfacesBelongToItsSession() {
        var current: CompanionSession? = null
        val sent = ArrayList<Pair<String, List<Int>>>()
        val link = SurfacesLink({ current }, { it.run() }) { topic, body -> sent += topic to body.map { b -> b.toInt() } }
        // The golden bytes of crates/conduit-protocol/src/surfaces.rs.
        val body = byteArrayOf(0b101, 0b001, 2, 0, 0xC3.toByte(), 0xA9.toByte(), 2)
        val mac = dummySession()
        current = mac
        assertNull(link.state)
        assertEquals(Rpc.STATUS_OK, link.onState(mac, body))
        val want = SurfacesWire.State(setOf(PhoneSurface.Mirror, PhoneSurface.Camera), setOf(PhoneSurface.Mirror), "é", CameraLens.Front)
        assertEquals("a computer from before", want.copy(lens = null), SurfacesWire.decodeState(body.copyOf(6)))
        assertEquals(want.copy(lens = null), SurfacesWire.decodeState(body.copyOf(6) + byteArrayOf(0)))
        assertEquals(want, link.state)
        assertEquals(Rpc.STATUS_BAD_REQUEST, link.onState(mac, byteArrayOf(1)))
        assertEquals(want, link.state)
        current = null // a short gap keeps it, another session does not
        assertEquals(want, link.state)
        current = dummySession()
        assertNull(link.state)
        link.request(PhoneSurface.PcMode, true)
        link.request(PhoneSurface.Camera, false)
        link.request(CameraLens.Back)
        assertEquals(listOf("surfaces.request" to listOf(2, 1), "surfaces.request" to listOf(3, 0), "surfaces.lens" to listOf(1)), sent)
    }

    @Test
    fun theShownRouteKnowsTheCable() {
        var now = 0L
        val reg = SessionRegistry { now }
        val s = dummySession()
        reg.install(s, isLan = true, token = reg.token(), paused = false, running = true, overCable = true)
        assertTrue(reg.shownRouteIsCable())
        reg.clear(s)
        assertTrue("still shown for a moment", reg.shownRouteIsCable())
        now = SessionRegistry.RECONNECT_GRACE_MS + 1
        assertFalse(reg.shownRouteIsCable())
        reg.install(s, isLan = true, token = reg.token(), paused = false, running = true)
        assertFalse(reg.shownRouteIsCable())
    }

    @Test
    fun sessionRegistryKeepsSessionAndRouteTogether() {
        // R-60: one value; the route can never belong to another session.
        val reg = SessionRegistry()
        val usb = dummySession()
        val lan = dummySession()
        val t = reg.token()
        val first = reg.install(usb, isLan = false, token = t, paused = false, running = true)
        assertNull((first as SessionRegistry.Install.Installed).replaced)
        assertFalse(reg.currentRouteIsLan)
        val second = reg.install(lan, isLan = true, token = t, paused = false, running = true)
        assertSame(usb, (second as SessionRegistry.Install.Installed).replaced)
        assertSame(lan, reg.current)
        assertTrue(reg.currentRouteIsLan)
        // A LAN-only detach takes it; a USB session would have stayed.
        assertSame(lan, reg.detachLan())
        assertNull(reg.current)
        assertFalse(reg.currentRouteIsLan)
        reg.install(usb, isLan = false, token = t, paused = false, running = true)
        assertNull(reg.detachLan())
        assertSame(usb, reg.current)
        // Revoking refuses every older token (R-50).
        assertSame(usb, reg.revokeAndDetach())
        assertEquals(SessionRegistry.Install.Refused, reg.install(lan, true, t, paused = false, running = true))
        assertFalse(reg.mayServe(t, paused = false, running = true))
        assertTrue(reg.mayServe(reg.token(), paused = false, running = true))
        assertFalse(reg.mayServe(reg.token(), paused = true, running = true))
    }

    @Test
    fun aStaleAcceptLoopCannotOverwriteTheNewListenerState() {
        // R-55: the destroyed service's trailing "stopped" never lands on the new instance.
        val status = ListenerStatus()
        val old = Any()
        val new = Any()
        status.claim(old)
        assertTrue(status.publish(old, ListenerState.Lan))
        status.claim(new)
        assertTrue(status.publish(new, ListenerState.Lan))
        assertFalse(status.publish(old, ListenerState.Stopped))
        assertTrue(status.isLanListening)
        assertTrue(status.publish(new, ListenerState.BindFailing(3)))
        assertEquals(ListenerState.BindFailing(3), status.state)
        assertFalse(status.isLanListening)
    }

    @Test
    fun desktopSwallowsBackOnlyOnAVirtualDisplay() {
        // F-54: on the phone's own display Back finishes the exported desktop.
        assertFalse(DesktopBack.swallows(0))
        assertTrue(DesktopBack.swallows(7))
    }
}

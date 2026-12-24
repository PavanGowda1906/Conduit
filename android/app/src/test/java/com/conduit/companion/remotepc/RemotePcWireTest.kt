package com.conduit.companion.remotepc

import com.conduit.companion.ProtocolException
import com.conduit.companion.Rpc
import com.conduit.companion.remotepc.RemotePcWire.Button
import com.conduit.companion.remotepc.RemotePcWire.Control
import com.conduit.companion.remotepc.RemotePcWire.Event
import com.conduit.companion.remotepc.RemotePcWire.Media
import com.conduit.companion.remotepc.RemotePcWire.Mods
import com.conduit.companion.remotepc.RemotePcWire.Press
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.util.concurrent.Executor

class RemotePcWireTest {
    private fun hex(b: ByteArray) = b.joinToString("") { "%02x".format(it) }

    /** Same events as Rust `remote_pc::tests::sample`. */
    private fun sample() = listOf(
        Event.Move(-3, 7),
        Event.MoveTo(32768, 65535),
        Event.Click(Button.Right, Press.Tap),
        Event.Scroll(0, -120),
        Event.Key(46, Press.Tap, Mods.CTRL),
        Event.Text("hé\n"),
        Event.MediaKey(Media.PlayPause),
        Event.Lock,
    )

    @Test
    fun inputMatchesRustGoldenBytes() {
        val golden = File("../../crates/conduit-protocol/testdata/remote_pc_input.hex").readText().trim()
        val enc = RemotePcWire.encodeInput(sample())
        assertEquals(golden, hex(enc))
        assertEquals(sample(), RemotePcWire.decodeInput(enc))
    }

    @Test
    fun inputRejectsBadEvents() {
        assertThrows(ProtocolException::class.java) { RemotePcWire.encodeInput(emptyList()) }
        assertThrows(ProtocolException::class.java) { RemotePcWire.encodeInput(List(65) { Event.Move(1, 1) }) }
        assertThrows(ProtocolException::class.java) { RemotePcWire.encodeInput(listOf(Event.Text("\u0007"))) }
        assertThrows(ProtocolException::class.java) { RemotePcWire.encodeInput(listOf(Event.Key(30, Press.Tap, 0x10))) }
        assertThrows(ProtocolException::class.java) { RemotePcWire.decodeInput(byteArrayOf(2, 1, 7, 1)) }
        assertThrows(ProtocolException::class.java) { RemotePcWire.decodeInput(byteArrayOf(1, 1, 9)) }
        // Deltas beyond i16 are clamped, never wrapped.
        val big = RemotePcWire.decodeInput(RemotePcWire.encodeInput(listOf(Event.Move(100_000, -100_000))))
        assertEquals(listOf(Event.Move(32767, -32768)), big)
    }

    @Test
    fun keystrokesAreRedactedInToString() {
        assertFalse(Event.Text("secret").toString().contains("secret"))
        assertFalse(Event.Key(46).toString().contains("46"))
    }

    @Test
    fun controlMatchesRust() {
        assertEquals("0300050546", hex(RemotePcWire.encodeControl(Control.ViewStart(1280, 5, 70))))
        assertArrayEquals(byteArrayOf(1), RemotePcWire.encodeControl(Control.Open))
        assertArrayEquals(byteArrayOf(2), RemotePcWire.encodeControl(Control.Close))
        assertArrayEquals(byteArrayOf(4), RemotePcWire.encodeControl(Control.ViewStop))
        // Out-of-range requests are clamped like the Rust decoder does.
        assertEquals("03f0000f01", hex(RemotePcWire.encodeControl(Control.ViewStart(10, 99, 0))))
    }

    @Test
    fun statusRoundTripsAndIsLenient() {
        val s = RemotePcWire.Status(true, false, RemotePcWire.Caps.POINTER or RemotePcWire.Caps.KEYBOARD, "Wayland virtual input", "")
        val enc = RemotePcWire.encodeStatus(s)
        assertEquals("01000300", hex(enc.copyOfRange(0, 4)))
        assertEquals(s, RemotePcWire.decodeStatus(enc))
        assertEquals(s, RemotePcWire.decodeStatus(enc + byteArrayOf(9, 9)))
        assertTrue(s.has(RemotePcWire.Caps.KEYBOARD))
        assertFalse(s.has(RemotePcWire.Caps.LOCK))
    }

    @Test
    fun frameRoundTripsAndNeedsJpeg() {
        val jpeg = byteArrayOf(0xFF.toByte(), 0xD8.toByte(), 0xFF.toByte(), 0xD9.toByte())
        val f = RemotePcWire.decodeFrame(RemotePcWire.encodeFrame(RemotePcWire.Frame(7, 640, 360, jpeg)))
        assertEquals(7L, f.seq)
        assertEquals(640, f.width)
        assertArrayEquals(jpeg, f.jpeg)
        assertThrows(ProtocolException::class.java) {
            RemotePcWire.decodeFrame(RemotePcWire.encodeFrame(RemotePcWire.Frame(1, 640, 360, byteArrayOf(1, 2, 3))))
        }
    }

    @Test
    fun functionKeysMapToEvdev() {
        assertEquals(59, Keys.function(1))
        assertEquals(68, Keys.function(10))
        assertEquals(87, Keys.function(11))
        assertEquals(88, Keys.function(12))
        assertEquals(46, UsKeys.codeFor('c'))
        assertEquals(46, UsKeys.codeFor('C'))
        assertEquals(11, UsKeys.codeFor('0'))
        assertNull(UsKeys.codeFor('é'))
    }
}

class InputSenderTest {
    private val sent = ArrayList<Pair<String, ByteArray>>()
    private val pending = ArrayList<Runnable>()
    private val manual = Executor { pending += it }
    private val sender = InputSender({ t, b -> sent += t to b; true }, manual)

    private fun runAll() {
        while (pending.isNotEmpty()) pending.removeAt(0).run()
    }

    private fun events() = sent.flatMap { RemotePcWire.decodeInput(it.second) }

    @Test
    fun motionIsCoalescedAndKeepsFractions() {
        sender.move(1.4f, 0.6f)
        sender.move(1.4f, 0.6f)
        sender.move(0.5f, -2f)
        assertEquals(1, pending.size)
        runAll()
        assertEquals(listOf(Event.Move(3, 0)), events())
        // 0.3 and -0.8 stayed behind and join the next motion.
        sent.clear()
        sender.move(0.8f, -0.4f)
        runAll()
        assertEquals(listOf(Event.Move(1, -1)), events())
        assertTrue(sent.all { it.first == RemotePcWire.TOPIC_INPUT })
    }

    @Test
    fun clicksFlushPendingMotionFirst() {
        sender.move(5f, 0f)
        sender.scroll(0f, 240f)
        sender.send(Event.Click(Button.Left, Press.Tap))
        runAll()
        assertEquals(listOf(Event.Move(5, 0), Event.Scroll(0, 240), Event.Click(Button.Left, Press.Tap)), events())
    }

    @Test
    fun longTextIsSplitIntoTypeablePieces() {
        val parts = InputSender.splitText("a".repeat(1500) + "\r\n\u0007é")
        assertEquals(2, parts.size)
        assertEquals(1024, parts[0].length)
        assertEquals("a".repeat(476) + "\né", parts[1])
        sender.send(Event.Text("x".repeat(2100)))
        runAll()
        assertEquals(3, events().size)
    }

    @Test
    fun bigBurstsAreBatchedBy64() {
        repeat(100) { sender.send(Event.Key(30)) }
        runAll()
        assertEquals(2, sent.size)
        assertEquals(100, events().size)
    }
}

class TouchpadTest {
    @Test
    fun gainGrowsWithSpeedAndSensitivity() {
        assertTrue(Touchpad.gain(0f, 1f) < Touchpad.gain(1f, 1f))
        assertTrue(Touchpad.gain(1f, 1f) < Touchpad.gain(1f, 2f))
        assertEquals(Touchpad.gain(10f, 1f), Touchpad.gain(100f, 1f), 0.0001f)
    }

    @Test
    fun scrollDirectionFollowsSetting() {
        // Fingers up (negative dy) scroll down in natural mode.
        assertTrue(Touchpad.scrollUnits(-10f, natural = true) > 0f)
        assertTrue(Touchpad.scrollUnits(-10f, natural = false) < 0f)
    }

    @Test
    fun tapsAndScreenMapping() {
        assertEquals(Button.Left, Touchpad.tapButton(1))
        assertEquals(Button.Right, Touchpad.tapButton(2))
        assertEquals(Button.Middle, Touchpad.tapButton(3))
        assertNull(Touchpad.tapButton(4))
        assertEquals(0 to 0, Touchpad.toScreen(-5f, -5f, 100f, 50f))
        assertEquals(65535 to 65535, Touchpad.toScreen(500f, 500f, 100f, 50f))
        assertEquals(32767 to 32767, Touchpad.toScreen(50f, 25f, 100f, 50f))
    }
}

class RemotePcLinkTest {
    @After
    fun reset() = RemotePcLink.resetForTest()

    @Test
    fun framesAreRefusedUnlessViewing() {
        val jpeg = byteArrayOf(0xFF.toByte(), 0xD8.toByte(), 0xFF.toByte(), 0xD9.toByte())
        val body = RemotePcWire.encodeFrame(RemotePcWire.Frame(1, 10, 10, jpeg))
        assertEquals(Rpc.STATUS_GONE, RemotePcLink.onRpc(RemotePcWire.METHOD_FRAME, body))
        assertEquals(Rpc.STATUS_BAD_REQUEST, RemotePcLink.onRpc(RemotePcWire.METHOD_FRAME, byteArrayOf(1)))
        assertEquals(Rpc.STATUS_NOT_FOUND, RemotePcLink.onRpc("remotepc.other", byteArrayOf()))
    }

    @Test
    fun statusIsStored() {
        val s = RemotePcWire.Status(false, false, 0, "", "Remote control is off.")
        assertEquals(Rpc.STATUS_OK, RemotePcLink.onRpc(RemotePcWire.METHOD_STATUS, RemotePcWire.encodeStatus(s)))
        assertEquals(s, RemotePcLink.ui.status)
    }
}

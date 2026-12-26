package com.conduit.companion

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

class MediaWireTest {
    private fun hex(b: ByteArray) = b.joinToString("") { "%02x".format(it) }

    /** Same vector the Rust `media::tests::media_chunk_golden_bytes` test checks. */
    @Test
    fun mediaChunkMatchesRustGoldenBytes() {
        val data = byteArrayOf(0, 0, 0, 1, 0x65, 0x88.toByte(), 0x84.toByte(), 0)
        val header = MediaWire.header(7, MediaWire.FLAG_KEY, 0x010203040506L, 1280, 720, 90, data.size)
        val golden = File("../../crates/conduit-protocol/testdata/media_chunk.hex").readText().trim()
        assertEquals(golden, hex(header + data))
        assertEquals(MediaWire.HEADER_LEN, header.size)
    }

    /** Byte layout the Rust `TouchEvent` / `ScrollEvent` codecs write (little-endian). */
    @Test
    fun touchAndScrollDecodeTheRustLayout() {
        val down = byteArrayOf(1, 0, 1, 9, 0, 0xFF.toByte(), 0xFF.toByte(), 0, 0)
        assertEquals(TouchEvent(TouchAction.Down, listOf(TouchPoint(9, 65_535, 0))), MediaWire.decodeTouch(down))
        val move = byteArrayOf(2, 0, 2, 1, 0, 2, 0, 8, 0, 3, 0, 4, 0, 16, 0)
        assertEquals(
            TouchEvent(TouchAction.Move, listOf(TouchPoint(1, 2, 8), TouchPoint(3, 4, 16))),
            MediaWire.decodeTouch(move),
        )
        assertEquals(TouchEvent(TouchAction.Cancel, emptyList()), MediaWire.decodeTouch(byteArrayOf(4, 0, 0)))
        // dx -5, dy 32767.
        val wheel = byteArrayOf(0, 0x80.toByte(), 100, 0, 0xFB.toByte(), 0xFF.toByte(), 0xFF.toByte(), 0x7F)
        assertEquals(ScrollEvent(32_768, 100, -5, 32_767), MediaWire.decodeScroll(wheel))
    }

    @Test
    fun touchRejectsBadCountsPointersAndSteps() {
        val bad = listOf(
            byteArrayOf(3, 0, 0),                              // Up without a point
            byteArrayOf(2, 0, 0),                              // Move without a point
            byteArrayOf(4, 0, 1, 0, 0, 0, 0, 0, 0),            // Cancel with a point
            byteArrayOf(1, 1, 1, 0, 0, 0, 0, 0, 0),            // second pointer
            byteArrayOf(2, 0, 33),                             // too many points
            byteArrayOf(2, 0, 2, 1, 0, 1, 0, 1, 0),            // truncated second point
            byteArrayOf(1, 0, 1, 0, 0, 0, 0, 0x11, 0x27),      // 10001 ms step
            byteArrayOf(9, 0, 0),                              // unknown action
            byteArrayOf(1, 0, 1, 9, 0, 0, 0, 0, 0, 7),         // trailing byte
        )
        for (b in bad) assertThrows(ProtocolException::class.java) { MediaWire.decodeTouch(b) }
        assertThrows(ProtocolException::class.java) { MediaWire.decodeScroll(ByteArray(7)) }
    }

    /** Rust `KeyPress` writes keycode u16 | meta u32; text is raw UTF-8; edit is one byte. */
    @Test
    fun keyTextAndEditDecodeTheRustLayout() {
        assertEquals(KeyPress(66, 1), MediaWire.decodeKey(byteArrayOf(66, 0, 1, 0, 0, 0)))
        assertEquals("héllo ✓", MediaWire.decodeText("héllo ✓".toByteArray()))
        assertEquals(EditAction.Paste, MediaWire.decodeEdit(byteArrayOf(4)))
        val badKeys = listOf(
            byteArrayOf(0, 0, 0, 0, 0, 0),                         // keycode 0
            byteArrayOf(0x91.toByte(), 0x01, 0, 0, 0, 0),          // keycode 401
            byteArrayOf(66, 0, 4, 0, 0, 0),                        // META_SYM_ON
            byteArrayOf(66, 0, 0),                                 // truncated
        )
        for (b in badKeys) assertThrows(ProtocolException::class.java) { MediaWire.decodeKey(b) }
        assertThrows(ProtocolException::class.java) { MediaWire.decodeText(ByteArray(0)) }
        assertThrows(ProtocolException::class.java) { MediaWire.decodeText(ByteArray(MediaWire.MAX_TEXT_INPUT_BYTES + 1) { 'a'.code.toByte() }) }
        assertThrows(ProtocolException::class.java) { MediaWire.decodeText(byteArrayOf(0xC3.toByte())) }
        assertThrows(ProtocolException::class.java) { MediaWire.decodeEdit(byteArrayOf(5)) }
        assertThrows(ProtocolException::class.java) { MediaWire.decodeEdit(byteArrayOf(1, 1)) }
    }

    @Test
    fun keysWithoutATextFieldMoveFocusAndEditsUseTheFieldsOwnMenu() {
        assertEquals(android.accessibilityservice.AccessibilityService.GLOBAL_ACTION_DPAD_UP, KeyRouting.dpadAction(19))
        assertEquals(android.accessibilityservice.AccessibilityService.GLOBAL_ACTION_DPAD_CENTER, KeyRouting.dpadAction(66))
        assertEquals(null, KeyRouting.dpadAction(67))
        assertEquals(android.R.id.paste, KeyRouting.menuId(EditAction.Paste))
        assertEquals(android.R.id.selectAll, KeyRouting.menuId(EditAction.SelectAll))
    }

    @Test
    fun headerRejectsInvalidValues() {
        assertThrows(ProtocolException::class.java) { MediaWire.header(0, 0, 0, 16, 16, 0, 4) }
        assertThrows(ProtocolException::class.java) { MediaWire.header(1, 0b1000, 0, 16, 16, 0, 4) }
        assertThrows(ProtocolException::class.java) { MediaWire.header(1, 0, 0, 16, 16, 45, 4) }
        assertThrows(ProtocolException::class.java) { MediaWire.header(1, 0, 0, 0, 16, 0, 4) }
        assertThrows(ProtocolException::class.java) { MediaWire.header(1, 0, 0, 16, 16, 0, MediaWire.MAX_AU_BYTES + 1) }
        // End of stream carries no picture.
        MediaWire.header(1, MediaWire.FLAG_EOS, 0, 0, 0, 0, 0)
    }

    @Test
    fun controlBodiesDecodeAndValidate() {
        val cam = WireWriter().u8(1).u16(1280).u8(30).u32(6_000_000).u16(150).bool(false).u16(0xFFFF).bytes()
        assertEquals(
            CameraConfig(CameraLens.Front, 1280, 30, 6_000_000, 150, false, MediaWire.ROTATION_FOLLOW_GRAVITY),
            MediaWire.decodeCameraConfig(cam),
        )
        for (bad in listOf(
            WireWriter().u8(2).u16(1280).u8(30).u32(6_000_000).u16(150).bool(false).u16(0).bytes(),
            WireWriter().u8(0).u16(100).u8(30).u32(6_000_000).u16(150).bool(false).u16(0).bytes(),
            WireWriter().u8(0).u16(1280).u8(0).u32(6_000_000).u16(150).bool(false).u16(0).bytes(),
            WireWriter().u8(0).u16(1280).u8(30).u32(1).u16(150).bool(false).u16(0).bytes(),
            WireWriter().u8(0).u16(1280).u8(30).u32(6_000_000).u16(50).bool(false).u16(0).bytes(),
            WireWriter().u8(0).u16(1280).u8(30).u32(6_000_000).u16(150).bool(false).u16(45).bytes(),
            cam + 0,
        )) {
            assertThrows(ProtocolException::class.java) { MediaWire.decodeCameraConfig(bad) }
        }
        assertEquals(
            CameraUpdate(CameraLens.Back, 300, true, 4_000_000, 270),
            MediaWire.decodeCameraUpdate(WireWriter().u8(0).u16(300).bool(true).u32(4_000_000).u16(270).bytes()),
        )
        assertEquals(MirrorConfig(1600, 60, 8_000_000), MediaWire.decodeMirrorConfig(WireWriter().u16(1600).u8(60).u32(8_000_000).bytes()))
        assertEquals(
            InputEvent(InputKind.Swipe, 1, 2, 65_535, 4, 250),
            MediaWire.decodeInput(WireWriter().u8(3).u16(1).u16(2).u16(65_535).u16(4).u16(250).bytes()),
        )
        assertThrows(ProtocolException::class.java) {
            MediaWire.decodeInput(WireWriter().u8(3).u16(1).u16(2).u16(3).u16(4).u16(MediaWire.MAX_GESTURE_MS + 1).bytes())
        }
        assertThrows(ProtocolException::class.java) { MediaWire.decodeInput(WireWriter().u8(9).u16(0).u16(0).u16(0).u16(0).u16(0).bytes()) }
        assertEquals(5, MediaWire.decodeStreamId(WireWriter().u32(5).bytes()))
        assertThrows(ProtocolException::class.java) { MediaWire.decodeStreamId(WireWriter().u32(0).bytes()) }
    }

    @Test
    fun clockLayoutMatchesRust() {
        // Rust `encode_media_clock(0x0102030405060708)`.
        assertEquals("0807060504030201", hex(MediaWire.encodeClock(0x0102030405060708L)))
    }

    @Test
    fun replyAndStateLayoutsMatchRust() {
        assertEquals("0900000002", hex(MediaWire.encodeStartReply(9, MediaPhase.AwaitingConsent)))
        val state = StreamState(3, MediaKind.Mirror, MediaPhase.Stopped, StopReason.StoppedOnPhone, inputAvailable = true)
        // stream_id | kind | phase | reason | input | torch | max_zoom_x100 | lens | phone_locked
        assertEquals("03000000" + "02" + "04" + "02" + "01" + "00" + "6400" + "00" + "00", hex(MediaWire.encodeState(state)))
        assertEquals(
            "03000000" + "02" + "03" + "00" + "00" + "00" + "6400" + "00" + "01",
            hex(MediaWire.encodeState(StreamState(3, MediaKind.Mirror, MediaPhase.Streaming, phoneLocked = true))),
        )
    }

    @Test
    fun nalScannerFindsSpsWithBothStartCodes() {
        val spsPps = byteArrayOf(0, 0, 0, 1, 0x67, 0x42, 0, 0, 1, 0x68, 0xCE.toByte())
        assertTrue(MediaWire.containsNal(spsPps, 7))
        assertTrue(MediaWire.containsNal(spsPps, 8))
        assertFalse(MediaWire.containsNal(spsPps, 5))
        val pFrame = byteArrayOf(0, 0, 1, 0x41, 0x9A.toByte(), 0, 0)
        assertFalse(MediaWire.containsNal(pFrame, 7))
        assertArrayEquals(byteArrayOf(), byteArrayOf())
    }
}

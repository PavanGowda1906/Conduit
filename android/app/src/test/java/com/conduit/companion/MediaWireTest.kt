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
    fun replyAndStateLayoutsMatchRust() {
        assertEquals("0900000002", hex(MediaWire.encodeStartReply(9, MediaPhase.AwaitingConsent)))
        val state = StreamState(3, MediaKind.Mirror, MediaPhase.Stopped, StopReason.StoppedOnPhone, inputAvailable = true)
        // stream_id | kind | phase | reason | input | torch | max_zoom_x100 | lens
        assertEquals("03000000" + "02" + "04" + "02" + "01" + "00" + "6400" + "00", hex(MediaWire.encodeState(state)))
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

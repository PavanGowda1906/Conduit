package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

class HandoffCodecTest {
    private fun hex(b: ByteArray) = b.joinToString("") { "%02x".format(it) }

    private fun sample() = ScreenshotEvent(
        mediaId = 0x1122334455667788L,
        vfsPath = "/DCIM/Screenshots/Screenshot_20261130_142530.png",
        name = "Screenshot_20261130_142530.png",
        mime = "image/png",
        sizeBytes = 2_345_678,
        width = 1440,
        height = 3200,
        takenMs = 1_764_512_730_123L,
        previewJpeg = byteArrayOf(
            0xFF.toByte(), 0xD8.toByte(), 0xFF.toByte(), 0xE0.toByte(), 0x00, 0x10,
            'J'.code.toByte(), 'F'.code.toByte(), 'I'.code.toByte(), 'F'.code.toByte(),
            0x00, 0x01, 0x01, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00,
            0xFF.toByte(), 0xD9.toByte(),
        ),
    )

    /** Same vector the Rust `handoff::tests::screenshot_golden_bytes` test checks. */
    @Test
    fun eventMatchesRustGoldenBytes() {
        val golden = File("../../crates/conduit-protocol/testdata/screenshot_handoff.hex").readText().trim()
        assertEquals(golden, hex(HandoffCodec.encodeEvent(sample())))
        assertEquals(sample(), HandoffCodec.decodeEvent(HandoffCodec.encodeEvent(sample())))
    }

    @Test
    fun watchRequestIsStrict() {
        assertTrue(HandoffCodec.decodeWatchRequest(byteArrayOf(1)))
        assertFalse(HandoffCodec.decodeWatchRequest(byteArrayOf(0)))
        assertThrows(ProtocolException::class.java) { HandoffCodec.decodeWatchRequest(ByteArray(0)) }
        assertThrows(ProtocolException::class.java) { HandoffCodec.decodeWatchRequest(byteArrayOf(2)) }
        assertThrows(ProtocolException::class.java) { HandoffCodec.decodeWatchRequest(byteArrayOf(1, 0)) }
    }

    @Test
    fun pathClassificationIsCaseInsensitiveAndJailed() {
        for (good in listOf(
            "/DCIM/Screenshots/a.png",
            "/Pictures/Screenshots/a.png",
            "/dcim/screenshots/a.png",
            "/PICTURES/SCREENSHOTS/nested/a.jpg",
            "/Pictures/Screenshots/截图.png",
            "/DCIM/Camera/IMG_20261201_120000.jpg",
            "/dcim/camera/nested/a.jpg",
            "/Pictures/Camera/a.jpg",
            "/DCIM/100ANDRO/DSC_0001.JPG",
            "/DCIM/101_PANA/P1010001.JPG",
            "/DCIM/OpenCamera/IMG_1.jpg",
            "/DCIM/Screenshot/a.png",
        )) {
            assertTrue(good, HandoffCodec.isHandoffImagePath(good))
        }
        for (bad in listOf(
            "/DCIM/WhatsApp/a.jpg",
            "/DCIM/a.jpg",
            "/DCIM/10ANDROI/a.jpg",
            "/DCIM/100-DROI/a.jpg",
            "/Pictures/100ANDRO/a.jpg",
            "/Download/Screenshots/a.png",
            "/DCIM/Screenshots/",
            "/DCIM/Screenshots",
            "/Pictures/Screenshots//a.png",
            "/Pictures/Screenshots/../Camera/a.png",
            "/Pictures/Screenshots/./a.png",
            "DCIM/Screenshots/a.png",
            "/storage/emulated/0/DCIM/Screenshots/a.png",
            "/sdcard/DCIM/Screenshots/a.png",
        )) {
            assertFalse(bad, HandoffCodec.isHandoffImagePath(bad))
        }
    }

    @Test
    fun invalidEventsAreRejected() {
        fun assertBad(event: ScreenshotEvent) {
            assertThrows(ProtocolException::class.java) { HandoffCodec.encodeEvent(event) }
        }
        assertBad(sample().copy(mediaId = 0))
        assertBad(sample().copy(vfsPath = "/DCIM/WhatsApp/a.png"))
        assertBad(sample().copy(name = "a/b.png"))
        assertBad(sample().copy(name = ".."))
        assertBad(sample().copy(name = "."))
        assertBad(sample().copy(mime = "image/gif"))
        assertBad(sample().copy(sizeBytes = 0))
        assertBad(sample().copy(width = 0))
        assertBad(sample().copy(takenMs = 0))
        assertBad(sample().copy(previewJpeg = ByteArray(0)))
        assertBad(sample().copy(previewJpeg = ByteArray(HandoffCodec.MAX_PREVIEW_JPEG_BYTES + 1) { 0xFF.toByte() }))
        assertBad(sample().copy(previewJpeg = "not a jpeg".toByteArray()))

        val bytes = HandoffCodec.encodeEvent(sample())
        assertThrows(ProtocolException::class.java) { HandoffCodec.decodeEvent(bytes + byteArrayOf(0)) }
        assertThrows(ProtocolException::class.java) { HandoffCodec.decodeEvent(bytes.copyOf(bytes.size - 1)) }
        assertTrue(HandoffCodec.isJpeg(byteArrayOf(0xFF.toByte(), 0xD8.toByte(), 0xFF.toByte())))
        assertFalse(HandoffCodec.isJpeg(byteArrayOf(0xFF.toByte(), 0xD8.toByte())))
    }

    @Test
    fun toStringNeverContainsPrivateContent() {
        val s = sample().toString()
        assertFalse(s, s.contains("Screenshot_20261130") || s.contains("DCIM") || s.contains("image/png"))
    }
}

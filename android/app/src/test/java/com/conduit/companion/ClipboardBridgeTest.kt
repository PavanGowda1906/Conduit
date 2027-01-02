package com.conduit.companion

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Test

class ClipboardBridgeTest {
    private val png = byteArrayOf(0x89.toByte(), 'P'.code.toByte(), 'N'.code.toByte(), 'G'.code.toByte(), 0x0D, 0x0A, 0x1A, 0x0A, 9)
    private val jpeg = byteArrayOf(0xFF.toByte(), 0xD8.toByte(), 0xFF.toByte(), 0xE0.toByte(), 0, 0)
    private val webp = "RIFF".toByteArray() + byteArrayOf(0, 0, 0, 0) + "WEBPVP8 ".toByteArray()

    private class FakePlatform : ClipboardPlatform {
        override var appInForeground = false
        var text: String? = null
        var image: ClipImage? = null
        override fun writeText(text: String) { this.text = text; image = null }
        override fun readText() = text
        override fun writeImage(img: ClipImage) { image = img; text = null }
        override fun readImage(maxBytes: Int) = image
    }

    private val platform = FakePlatform()
    private val bridge = ClipboardBridge(platform)

    @Test
    fun magicBytesIdentifyPngJpegWebp() {
        assertEquals("image/png", ClipboardValidation.sniffMime(png))
        assertEquals("image/jpeg", ClipboardValidation.sniffMime(jpeg))
        assertEquals("image/webp", ClipboardValidation.sniffMime(webp))
        assertNull(ClipboardValidation.sniffMime("GIF89a....".toByteArray()))
        assertNull(ClipboardValidation.sniffMime("RIFF\u0000\u0000\u0000\u0000WAVEfmt ".toByteArray()))
        assertNull(ClipboardValidation.sniffMime(ByteArray(0)))
        assertNull(ClipboardValidation.sniffMime(byteArrayOf(0xFF.toByte(), 0xD8.toByte())))
    }

    @Test
    fun setImageRejectsMismatchedUnsupportedEmptyAndOversized() {
        bridge.setImage("image/png", png)
        assertArrayEquals(png, platform.image!!.bytes)
        assertEquals(400, assertThrows(DeviceException::class.java) { bridge.setImage("image/jpeg", png) }.status)
        assertEquals(400, assertThrows(DeviceException::class.java) { bridge.setImage("image/gif", "GIF89a".toByteArray()) }.status)
        assertEquals(400, assertThrows(DeviceException::class.java) { bridge.setImage("image/png", ByteArray(0)) }.status)
        val big = png.copyOf(DeviceCodec.MAX_CLIP_IMAGE_BYTES + 1)
        assertEquals(413, assertThrows(DeviceException::class.java) { bridge.setImage("image/png", big) }.status)
        bridge.setImage("image/png", png.copyOf(DeviceCodec.MAX_CLIP_IMAGE_BYTES))
    }

    @Test
    fun saysThatSomethingArrivedOnlyWhenItDid() {
        val seen = mutableListOf<Boolean>()
        val b = ClipboardBridge(platform) { seen += it }
        b.setText("hello")
        b.setImage("image/png", png)
        assertThrows(DeviceException::class.java) { b.setText("a".repeat(DeviceCodec.MAX_CLIP_TEXT_BYTES + 1)) }
        assertThrows(DeviceException::class.java) { b.setImage("image/jpeg", png) }
        assertEquals(listOf(false, true), seen)
    }

    @Test
    fun textRoundtripAndSizeCap() {
        bridge.setText("hello")
        platform.appInForeground = true
        assertEquals("hello", bridge.getText())
        val tooBig = "a".repeat(DeviceCodec.MAX_CLIP_TEXT_BYTES + 1)
        assertEquals(413, assertThrows(DeviceException::class.java) { bridge.setText(tooBig) }.status)
        bridge.setText("é".repeat(DeviceCodec.MAX_CLIP_TEXT_BYTES / 2))
        assertEquals(413, assertThrows(DeviceException::class.java) { bridge.setText("é".repeat(DeviceCodec.MAX_CLIP_TEXT_BYTES / 2 + 1)) }.status)
    }

    @Test
    fun backgroundReadWithNothingReturnedIsFocusRequired() {
        platform.text = null
        platform.appInForeground = false
        val e = assertThrows(DeviceException::class.java) { bridge.getText() }
        assertEquals(403, e.status)
        assertEquals("focus_required", String(e.body))
        assertEquals(403, assertThrows(DeviceException::class.java) { bridge.getImage() }.status)

        platform.appInForeground = true
        assertEquals(404, assertThrows(DeviceException::class.java) { bridge.getText() }.status)
        assertEquals(404, assertThrows(DeviceException::class.java) { bridge.getImage() }.status)
    }

    @Test
    fun getImageReturnsValidatedClipboardImage() {
        bridge.setImage("image/webp", webp)
        platform.appInForeground = true
        val img = bridge.getImage()
        assertEquals("image/webp", img.mime)
        // A foreign app put something that is not really an image on the clipboard.
        platform.image = ClipImage("image/png", "not an image".toByteArray())
        assertEquals(400, assertThrows(DeviceException::class.java) { bridge.getImage() }.status)
    }

    @Test
    fun contentIsNeverInToString() {
        assertEquals("ClipImage(mime=image/png, len=9)", ClipImage("image/png", png).toString())
    }
}

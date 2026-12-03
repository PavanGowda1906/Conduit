package com.conduit.companion

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

class DeviceCodecTest {
    private fun hex(b: ByteArray) = b.joinToString("") { "%02x".format(it) }

    private fun sample() = TelemetrySnapshot(
        battery = BatteryState(87, true, ChargeSource.Wireless, -25),
        media = MediaState(
            true, "com.spotify.music", "Blue in Green", "Miles Davis", "Kind of Blue",
            isPlaying = true, canNext = true, canPrev = false,
            artworkJpeg = byteArrayOf(0xFF.toByte(), 0xD8.toByte(), 0xFF.toByte(), 0xD9.toByte()),
        ),
        call = CallState(true, true, true, true, CallPhase.Ringing, true, 1_700_000_000_123L),
        isRingingPhone = true,
    )

    /** Same vector the Rust `device::tests::telemetry_snapshot_golden_bytes` test checks. */
    @Test
    fun snapshotMatchesRustGoldenBytes() {
        val golden = File("../../crates/conduit-protocol/testdata/telemetry_snapshot.hex").readText().trim()
        val bytes = DeviceCodec.encodeSnapshot(sample())
        assertEquals(golden, hex(bytes))
        assertEquals(sample(), DeviceCodec.decodeSnapshot(bytes))
    }

    /** Same vector the Rust `device::tests::phone_theme_golden_bytes` test checks. */
    @Test
    fun phoneThemeMatchesRustGoldenBytes() {
        val bases = intArrayOf(0x1A2B3C, 0x203040, 0x302010, 0x101010, 0x111213)
        val theme = PhoneTheme.of(IntArray(PhoneTheme.COLORS) { bases[it / PhoneTheme.TONES] + (it % PhoneTheme.TONES) * 0x010101 })
        val golden = File("../../crates/conduit-protocol/testdata/phone_theme.hex").readText().trim()
        val bytes = DeviceCodec.encodeTheme(theme)
        assertEquals(golden, hex(bytes))
        assertEquals(theme, DeviceCodec.decodeTheme(bytes))
        assertEquals(0x1A2B3C, theme.color(0, 0))
        assertEquals(0x111213 + 12 * 0x010101, theme.color(4, 12))
        assertEquals(DeviceCodec.TOPIC_THEME, TelemetryPush.Theme(theme).topic)
        assertArrayEquals(bytes, DeviceCodec.encodePush(TelemetryPush.Theme(theme)))
    }

    /** Same vector the Rust `device::tests::mac_theme_golden_bytes_and_validation` test checks. */
    @Test
    fun macThemeMatchesRustGoldenBytes() {
        val theme = MacTheme("Catppuccin Mocha", true, IntArray(20) { 0x102030 + it * 0x010101 })
        val golden = File("../../crates/conduit-protocol/testdata/mac_theme.hex").readText().trim()
        val bytes = DeviceCodec.encodeMacTheme(theme)
        assertEquals(golden, hex(bytes))
        assertEquals(theme, DeviceCodec.decodeMacTheme(bytes))
        assertThrows(ProtocolException::class.java) { DeviceCodec.decodeMacTheme(bytes + 0) }
        assertThrows(ProtocolException::class.java) { DeviceCodec.decodeMacTheme(bytes.copyOf(bytes.size - 1)) }
        assertThrows(ProtocolException::class.java) { MacTheme("x", false, IntArray(19)) }
        assertThrows(ProtocolException::class.java) { MacTheme("x", false, IntArray(20) { 0x1000000 }) }
    }

    @Test
    fun phoneThemeValidation() {
        assertArrayEquals(byteArrayOf(0), DeviceCodec.encodeTheme(PhoneTheme.UNAVAILABLE))
        assertEquals(PhoneTheme.UNAVAILABLE, DeviceCodec.decodeTheme(byteArrayOf(0)))
        assertThrows(ProtocolException::class.java) { DeviceCodec.decodeTheme(byteArrayOf(0, 0)) }
        assertThrows(ProtocolException::class.java) { DeviceCodec.decodeTheme(byteArrayOf(1, 0, 0, 0)) }
        assertThrows(ProtocolException::class.java) { PhoneTheme.of(IntArray(3)) }
        // Alpha from Resources.getColor is stripped before it reaches the wire.
        val opaque = PhoneTheme.of(IntArray(PhoneTheme.COLORS) { 0xFF336699.toInt() })
        assertEquals(0x336699, opaque.color(2, 5))
        val tooHigh = DeviceCodec.encodeTheme(opaque).also { it[4] = 1 }
        assertThrows(ProtocolException::class.java) { DeviceCodec.decodeTheme(tooHigh) }
    }

    @Test
    fun batteryEncodingIsLittleEndianSigned() {
        assertArrayEquals(byteArrayOf(87, 1, 3, 0xE7.toByte(), 0xFF.toByte()), DeviceCodec.encodeBattery(sample().battery))
        assertEquals(sample().battery, DeviceCodec.decodeBattery(DeviceCodec.encodeBattery(sample().battery)))
        assertThrows(ProtocolException::class.java) { DeviceCodec.decodeBattery(byteArrayOf(101, 0, 0, 0, 0)) }
        assertThrows(ProtocolException::class.java) { DeviceCodec.decodeBattery(byteArrayOf(50, 2, 0, 0, 0)) }
        assertThrows(ProtocolException::class.java) { DeviceCodec.decodeBattery(byteArrayOf(50, 0, 9, 0, 0)) }
    }

    @Test
    fun truncatedAndTrailingBytesAreRejected() {
        val bytes = DeviceCodec.encodeSnapshot(sample())
        assertThrows(ProtocolException::class.java) { DeviceCodec.decodeSnapshot(bytes.copyOf(bytes.size - 1)) }
        assertThrows(ProtocolException::class.java) { DeviceCodec.decodeSnapshot(bytes + 0) }
    }

    @Test
    fun mediaPushNeverCarriesArtwork() {
        val withArt = sample().media
        val body = DeviceCodec.encodePush(TelemetryPush.Media(withArt))
        val back = DeviceCodec.decodeMedia(body)
        assertNull(back.artworkJpeg)
        assertEquals(withArt.title, back.title)
        assertEquals(DeviceCodec.TOPIC_MEDIA, TelemetryPush.Media(withArt).topic)
        assertArrayEquals(byteArrayOf(1), DeviceCodec.encodePush(TelemetryPush.Ring(true)))
        assertEquals(DeviceCodec.TOPIC_RING, TelemetryPush.Ring(false).topic)
    }

    @Test
    fun artworkCapIsEnforced() {
        val m = sample().media.copy(artworkJpeg = ByteArray(DeviceCodec.MAX_ARTWORK_BYTES + 1))
        assertThrows(ProtocolException::class.java) { DeviceCodec.encodeMedia(m) }
        val ok = sample().media.copy(artworkJpeg = ByteArray(DeviceCodec.MAX_ARTWORK_BYTES))
        assertEquals(DeviceCodec.MAX_ARTWORK_BYTES, DeviceCodec.decodeMedia(DeviceCodec.encodeMedia(ok)).artworkJpeg!!.size)
    }

    @Test
    fun mediaTextIsClampedToWireLimits() {
        val long = "é".repeat(DeviceCodec.MAX_MEDIA_TEXT_LEN)
        val back = DeviceCodec.decodeMedia(DeviceCodec.encodeMedia(sample().media.let {
            MediaState(true, it.packageName, long, long, long, false, false, false, null)
        }))
        assertTrue(Utf8.length(back.title) <= DeviceCodec.MAX_MEDIA_TEXT_LEN)
    }

    @Test
    fun clipTextRoundtripAndLimits() {
        assertEquals("héllo ✓", DeviceCodec.decodeClipText(DeviceCodec.encodeClipText("héllo ✓")))
        val max = "a".repeat(DeviceCodec.MAX_CLIP_TEXT_BYTES)
        assertEquals(max, DeviceCodec.decodeClipText(DeviceCodec.encodeClipText(max)))
        assertThrows(ProtocolException::class.java) { DeviceCodec.encodeClipText(max + "a") }
        val over = WireWriter().u32((DeviceCodec.MAX_CLIP_TEXT_BYTES + 1).toLong()).bytes()
        assertEquals(413, assertThrows(DeviceException::class.java) { DeviceCodec.decodeClipText(over) }.status)
        assertThrows(ProtocolException::class.java) { DeviceCodec.decodeClipText(byteArrayOf(2, 0, 0, 0, 0xFF.toByte(), 0xFE.toByte())) }
        assertThrows(ProtocolException::class.java) { DeviceCodec.decodeClipText(byteArrayOf(1, 0, 0, 0, 'a'.code.toByte(), 'b'.code.toByte())) }
    }

    @Test
    fun clipImageDecodeValidatesMagicAndSize() {
        val png = byteArrayOf(0x89.toByte(), 'P'.code.toByte(), 'N'.code.toByte(), 'G'.code.toByte(), 0x0D, 0x0A, 0x1A, 0x0A, 1, 2)
        val img = ClipImage(ClipboardValidation.MIME_PNG, png)
        val body = DeviceCodec.encodeClipImage(img)
        assertArrayEquals(png, DeviceCodec.decodeClipImage(body).bytes)

        val wrongMime = WireWriter().string("image/jpeg", 64).blob(png, 100).bytes()
        assertEquals(400, assertThrows(DeviceException::class.java) { DeviceCodec.decodeClipImage(wrongMime) }.status)
        val notImage = WireWriter().string("image/png", 64).blob("hello".toByteArray(), 100).bytes()
        assertEquals(400, assertThrows(DeviceException::class.java) { DeviceCodec.decodeClipImage(notImage) }.status)
        val oversized = WireWriter().string("image/png", 64).u32((DeviceCodec.MAX_CLIP_IMAGE_BYTES + 1).toLong()).bytes()
        assertEquals(413, assertThrows(DeviceException::class.java) { DeviceCodec.decodeClipImage(oversized) }.status)
    }

    @Test
    fun ringStartBodyIsClamped() {
        assertEquals(30_000L, DeviceCodec.decodeRingStart(DeviceCodec.encodeRingStart(999_999)))
        assertEquals(1_000L, DeviceCodec.decodeRingStart(WireWriter().u32(0).bytes()))
        assertEquals(30_000L, DeviceCodec.decodeRingStart(WireWriter().u32(0xFFFFFFFFL).bytes()))
        assertArrayEquals(byteArrayOf(0xD0.toByte(), 0x07, 0, 0), DeviceCodec.encodeRingStart(2_000))
        assertTrue(DeviceCodec.decodeBoolBody(byteArrayOf(1)))
        assertFalse(DeviceCodec.decodeBoolBody(byteArrayOf(0)))
        assertThrows(ProtocolException::class.java) { DeviceCodec.decodeBoolBody(byteArrayOf(2)) }
        assertThrows(ProtocolException::class.java) { DeviceCodec.decodeActionBody(ByteArray(0)) }
    }
}

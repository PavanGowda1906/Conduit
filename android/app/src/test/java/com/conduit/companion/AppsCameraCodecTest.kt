package com.conduit.companion

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

class AppsCameraCodecTest {
    private fun hex(b: ByteArray) = b.joinToString("") { "%02x".format(it) }
    private val png = byteArrayOf(0x89.toByte(), 'P'.code.toByte(), 'N'.code.toByte(), 'G'.code.toByte(), 0x0D, 0x0A, 0x1A, 0x0A, 3)

    private fun sample() = listOf(
        AppEntry("com.android.calculator2", "Calculator", "14.0", true, 1_230_768_000_000L),
        AppEntry("com.meteo.app", "Météo", "2.3.1-beta", false, 1_700_000_000_123L),
    )

    /** Same vector the Rust `apps_camera::tests::app_catalog_golden_bytes` test checks. */
    @Test
    fun appCatalogMatchesRustGoldenBytes() {
        val golden = File("../../crates/conduit-protocol/testdata/app_catalog.hex").readText().trim()
        val bytes = AppsCameraCodec.encodeAppList(sample())
        // The legacy entries are byte-for-byte the Rust vector; the category extension follows.
        assertEquals(golden + "010200" + "0000", hex(bytes))
        assertEquals(sample(), AppsCameraCodec.decodeAppList(bytes))
        // A phone without the extension (the golden bytes alone) still decodes.
        val legacy = golden.chunked(2).map { it.toInt(16).toByte() }.toByteArray()
        assertEquals(sample(), AppsCameraCodec.decodeAppList(legacy))
    }

    @Test
    fun appCategoriesRideInTheTrailingExtension() {
        val apps = listOf(
            AppEntry("com.game.x", "Game", "1", false, 0, category = 0),
            AppEntry("com.maps.x", "Maps", "1", false, 0, category = 6),
            AppEntry("com.none.x", "None", "1", false, 0),
        )
        val bytes = AppsCameraCodec.encodeAppList(apps)
        assertEquals("0103000107" + "00", hex(bytes.copyOfRange(bytes.size - 6, bytes.size)))
        assertEquals(apps, AppsCameraCodec.decodeAppList(bytes))
        // A truncated extension is malformed; an unknown extension tag is ignored.
        assertThrows(ProtocolException::class.java) { AppsCameraCodec.decodeAppList(bytes.copyOf(bytes.size - 1)) }
    }

    /** Same bytes the Rust `apps_camera` tests check. */
    @Test
    fun torchCodec() {
        assertEquals(TorchAction.Query, AppsCameraCodec.decodeTorchAction(byteArrayOf(2)))
        assertEquals(TorchAction.On, AppsCameraCodec.decodeTorchAction(byteArrayOf(1)))
        assertThrows(ProtocolException::class.java) { AppsCameraCodec.decodeTorchAction(byteArrayOf(3)) }
        assertThrows(ProtocolException::class.java) { AppsCameraCodec.decodeTorchAction(byteArrayOf(0, 0)) }
        assertThrows(ProtocolException::class.java) { AppsCameraCodec.decodeTorchAction(ByteArray(0)) }
        assertArrayEquals(byteArrayOf(1, 1), AppsCameraCodec.encodeTorch(TorchState(available = true, on = true)))
        assertArrayEquals(byteArrayOf(0, 0), AppsCameraCodec.encodeTorch(TorchState(available = false, on = false)))
        assertThrows(ProtocolException::class.java) { AppsCameraCodec.encodeTorch(TorchState(available = false, on = true)) }
    }

    @Test
    fun appListStrictness() {
        val bytes = AppsCameraCodec.encodeAppList(sample())
        assertThrows(ProtocolException::class.java) { AppsCameraCodec.decodeAppList(bytes.copyOf(bytes.size - 1)) }
        // Bytes after the known extensions are a newer phone's additions and are ignored (like Rust).
        assertEquals(sample(), AppsCameraCodec.decodeAppList(bytes + 0))
        val tooMany = WireWriter().u16(AppsCameraCodec.MAX_APPS + 1).bytes()
        assertThrows(ProtocolException::class.java) { AppsCameraCodec.decodeAppList(tooMany) }
        // Invalid package names never reach the wire; long labels are clamped.
        val mixed = sample() + AppEntry("bad name", "X", "1", false, 0) +
            AppEntry("com.long.label", "é".repeat(500), "v".repeat(500), false, 0)
        val back = AppsCameraCodec.decodeAppList(AppsCameraCodec.encodeAppList(mixed))
        assertEquals(3, back.size)
        assertTrue(Utf8.length(back[2].label) <= AppsCameraCodec.MAX_LABEL_LEN)
        assertEquals(AppsCameraCodec.MAX_VERSION_NAME_LEN, back[2].versionName.length)
    }

    @Test
    fun catalogIsSortedByLabelAndCapped() {
        val apps = listOf(
            AppEntry("com.z.z", "zebra", "", false, 0),
            AppEntry("com.b.b", "Banana", "", false, 0),
            AppEntry("com.a.a", "apple", "", false, 0),
            AppEntry("com.a.b", "Apple", "", false, 0),
        )
        assertEquals(listOf("com.a.a", "com.a.b", "com.b.b", "com.z.z"), AppCatalog.sortAndCap(apps).map { it.packageName })
        val many = (0 until 1500).map { AppEntry("com.app.n$it", "App $it", "", false, 0) }
        assertEquals(AppsCameraCodec.MAX_APPS, AppCatalog.sortAndCap(many).size)
        AppsCameraCodec.encodeAppList(AppCatalog.sortAndCap(many))
    }

    @Test
    fun packageGrammarMatchesRust() {
        listOf("com.a", "com.spotify.music", "a.b_c.D9", "org.mozilla.firefox_beta").forEach { assertTrue(it, PackageNames.isValid(it)) }
        listOf("", "com", "com.", ".com", "com..a", "com.9a", "com.a-b", "com.a b", "com.a;b", "com.é", "_a.b").forEach {
            assertFalse(it, PackageNames.isValid(it))
        }
    }

    @Test
    fun iconsRequestAndResponse() {
        val pkgs = (0 until AppsCameraCodec.MAX_ICON_PACKAGES).map { "com.app.n$it" }
        assertEquals(pkgs, AppsCameraCodec.decodeIconsRequest(AppsCameraCodec.encodeIconsRequest(pkgs)))
        assertArrayEquals(
            byteArrayOf(1, 0, 7, 0) + "com.a.b".toByteArray(),
            AppsCameraCodec.encodeIconsRequest(listOf("com.a.b")),
        )
        assertThrows(ProtocolException::class.java) { AppsCameraCodec.encodeIconsRequest(pkgs + "com.app.extra") }
        val evil = WireWriter().u16(1).string("\$(reboot).x", 255).bytes()
        assertThrows(ProtocolException::class.java) { AppsCameraCodec.decodeIconsRequest(evil) }

        val icons = listOf(
            AppIcon("com.a.b", png),
            AppIcon("com.not.png", byteArrayOf(1, 2, 3)),
            AppIcon("com.too.big", png + ByteArray(AppsCameraCodec.MAX_ICON_BYTES)),
        )
        val back = AppsCameraCodec.decodeIcons(AppsCameraCodec.encodeIcons(icons))
        assertEquals(listOf(AppIcon("com.a.b", png)), back)
        val corrupt = AppsCameraCodec.encodeIcons(listOf(AppIcon("com.a.b", png)))
        corrupt[2 + 2 + 7 + 4] = 0
        assertThrows(ProtocolException::class.java) { AppsCameraCodec.decodeIcons(corrupt) }
    }

    @Test
    fun iconBodyBudgetStopsBeforeFrameLimit() {
        val big = png + ByteArray(AppsCameraCodec.MAX_ICON_BYTES - png.size)
        val icons = (0 until 64).map { AppIcon("com.app.n$it", big) }
        val body = AppsCameraCodec.encodeIcons(icons)
        assertTrue(body.size <= ProtocolCodec.MAX_PAYLOAD - 64)
        assertEquals(AppsCameraCodec.MAX_ICONS_BODY_BYTES / big.size, AppsCameraCodec.decodeIcons(body).size)
    }

    @Test
    fun sensorAndOrientationBytes() {
        val s = CameraSensorInfo(90, 270, hasBack = true, hasFront = true)
        assertArrayEquals(byteArrayOf(90, 0, 0x0E, 0x01, 1, 1), AppsCameraCodec.encodeSensors(s))
        assertEquals(s, AppsCameraCodec.decodeSensors(AppsCameraCodec.encodeSensors(s)))
        assertThrows(ProtocolException::class.java) { AppsCameraCodec.decodeSensors(byteArrayOf(45, 0, 0, 0, 1, 1)) }
        assertArrayEquals(byteArrayOf(180.toByte(), 0, 2), AppsCameraCodec.encodeOrientation(OrientationEvent(180, 2)))
        assertEquals(OrientationEvent(90, 3), AppsCameraCodec.decodeOrientation(byteArrayOf(90, 0, 3)))
        assertThrows(ProtocolException::class.java) { AppsCameraCodec.decodeOrientation(byteArrayOf(0x68, 0x01, 0)) }
        assertThrows(ProtocolException::class.java) { AppsCameraCodec.encodeOrientation(OrientationEvent(0, 4)) }
        assertThrows(ProtocolException::class.java) { AppsCameraCodec.encodeOrientation(OrientationEvent(45, 0)) }
    }

    @Test
    fun sensorResolverFallsBackToTypicalMounting() {
        val F = CameraSensorResolver.FACING_FRONT
        val B = CameraSensorResolver.FACING_BACK
        assertEquals(CameraSensorInfo(90, 270, false, false), CameraSensorResolver.resolve(emptyList()))
        assertEquals(CameraSensorInfo(270, 90, true, true), CameraSensorResolver.resolve(listOf(B to 270, F to 90, B to 90)))
        // Missing / bogus orientations and external lenses (facing 2) fall back but keep presence.
        assertEquals(CameraSensorInfo(90, 270, true, true), CameraSensorResolver.resolve(listOf(2 to 0, B to null, F to 45)))
        assertEquals(CameraSensorInfo(90, 0, false, true), CameraSensorResolver.resolve(listOf(null to 90, F to 0)))
    }

    @Test
    fun hysteresisFirstReadingOnlyEstablishes() {
        val h = OrientationHysteresis(20)
        assertNull(h.offer(OrientationHysteresis.UNKNOWN))
        assertNull(h.quadrant)
        assertNull(h.offer(10))
        assertEquals(0, h.quadrant)
        assertNull(h.offer(350))
        assertEquals(90, h.offer(80))
        assertEquals(180, h.offer(185))
        assertEquals(270, h.offer(265))
        assertEquals(0, h.offer(5))
    }

    @Test
    fun hysteresisDeadbandAroundDiagonals() {
        val h = OrientationHysteresis(20)
        h.offer(0)
        // Wobbling around the 45 degree diagonal never flips.
        for (d in listOf(30, 50, 40, 60, 64, 44, 55)) assertNull("deg $d", h.offer(d))
        assertEquals(0, h.quadrant)
        // 65 is within 25 degrees of 90: switch.
        assertEquals(90, h.offer(65))
        // Coming back across the diagonal must also clear the deadband.
        for (d in listOf(40, 30, 26)) assertNull("deg $d", h.offer(d))
        assertEquals(0, h.offer(25))
        // Wrap-around at 315 / 0.
        for (d in listOf(340, 300, 296)) assertNull("deg $d", h.offer(d))
        assertEquals(270, h.offer(290))
        assertNull(h.offer(330))
        assertEquals(0, h.offer(340))
        assertNull(h.offer(OrientationHysteresis.UNKNOWN))
        assertEquals(0, h.quadrant)
    }

    @Test
    fun hysteresisSeedAndDisplayFallback() {
        val h = OrientationHysteresis()
        h.seed(OrientationHysteresis.fromDisplayRotation(1))
        assertEquals(270, h.quadrant)
        h.seed(0)
        assertEquals(270, h.quadrant) // seed never overrides an established quadrant
        assertEquals(0, h.offer(10))
        h.reset()
        assertNull(h.quadrant)
        assertEquals(listOf(0, 270, 180, 90), (0..3).map(OrientationHysteresis::fromDisplayRotation))
        assertEquals(listOf(0, 90, 180, 270, 0, 270), listOf(0, 89, 180, 269, 359, -90).map(OrientationHysteresis::snap))
    }
}

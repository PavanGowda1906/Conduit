package com.conduit.companion

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Test
import java.nio.ByteBuffer

class EncoderSettingsTest {
    private fun s(w: Int, h: Int) = EncoderSettings.Size(w, h)

    @Test
    fun aPictureIsCopiedBetweenAnyTwoLayouts() {
        // 4 x 2 samples, rows of 6 bytes, one after the other: into every second byte of rows of 9.
        val from = ByteBuffer.wrap(byteArrayOf(1, 2, 3, 4, 0, 0, 5, 6, 7, 8))
        val into = ByteBuffer.wrap(ByteArray(16) { 99 })
        CopiedPictures.copyPlane(from, 6, 1, into, 9, 2, 4, 2)
        assertArrayEquals(byteArrayOf(1, 99, 2, 99, 3, 99, 4, 99, 99, 5, 99, 6, 99, 7, 99, 8), into.array())
        // And back, the other plane between them stays out.
        into.position(0)
        val back = ByteBuffer.wrap(ByteArray(8))
        CopiedPictures.copyPlane(into, 9, 2, back, 4, 1, 4, 2)
        assertArrayEquals(byteArrayOf(1, 2, 3, 4, 5, 6, 7, 8), back.array())
    }

    @Test
    fun anEncoderThatBrokeIsNotTriedAgain() {
        val all = listOf("OMX.chip.avc", "c2.android.avc", "c2.android.avc")
        assertEquals(listOf("OMX.chip.avc", "c2.android.avc"), EncoderSettings.encodersLeft(all, emptySet()))
        assertEquals(listOf("c2.android.avc"), EncoderSettings.encodersLeft(all, setOf("OMX.chip.avc")))
        assertEquals(emptyList<String>(), EncoderSettings.encodersLeft(all, all.toSet()))
    }

    @Test
    fun everyKeyPictureBringsTheHeader() {
        val sps = byteArrayOf(0, 0, 0, 1, 0x67, 1, 0, 0, 0, 1, 0x68, 2)
        val idr = byteArrayOf(0, 0, 0, 1, 0x65, 3)
        val next = byteArrayOf(0, 0, 0, 1, 0x41, 4)
        val h = StreamHeader()
        assertArrayEquals("nothing to add yet", idr, h.before(idr, isConfig = false, isKey = true))
        assertArrayEquals(sps, h.before(sps, isConfig = true, isKey = false))
        repeat(2) { assertArrayEquals(sps + idr, h.before(idr, isConfig = false, isKey = true)) }
        assertArrayEquals(next, h.before(next, isConfig = false, isKey = false))
        assertArrayEquals("the encoder did it", sps + idr, h.before(sps + idr, isConfig = false, isKey = true))
        val huge = ByteArray(MediaWire.MAX_AU_BYTES).also { idr.copyInto(it) }
        assertSame(huge, h.before(huge, isConfig = false, isKey = true))
    }

    @Test
    fun fitScalesDownTo16AlignedSizesKeepingAspect() {
        assertEquals(s(576, 1280), EncoderSettings.fit(s(1080, 2400), 1280))
        assertEquals(s(1280, 576), EncoderSettings.fit(s(2400, 1080), 1280))
        // Never upscales; still aligns.
        assertEquals(s(720, 1600), EncoderSettings.fit(s(720, 1604), 2560))
        assertEquals(s(432, 960), EncoderSettings.shrink(s(576, 1280)))
    }

    @Test
    fun choosesTheLargestFittingWidescreenCaptureSize() {
        val sizes = listOf(s(4080, 3060), s(1920, 1080), s(1280, 720), s(1440, 1080), s(640, 480), s(1600, 1200))
        assertEquals(s(1920, 1080), EncoderSettings.chooseCaptureSize(sizes, 1920))
        assertEquals(s(1280, 720), EncoderSettings.chooseCaptureSize(sizes, 1440))
        assertEquals(s(640, 480), EncoderSettings.chooseCaptureSize(sizes, 1000))
        assertEquals(s(640, 480), EncoderSettings.chooseCaptureSize(sizes, 320))
        assertEquals(null, EncoderSettings.chooseCaptureSize(emptyList(), 1280))
    }

    @Test
    fun cameraRotationFollowsGravityOrTheLock() {
        val follow = MediaWire.ROTATION_FOLLOW_GRAVITY
        // Back sensor mounted at 90: portrait phone needs 90, landscape-left needs 180.
        assertEquals(90, EncoderSettings.cameraRotation(90, 0, front = false, lock = follow))
        assertEquals(180, EncoderSettings.cameraRotation(90, 90, front = false, lock = follow))
        assertEquals(0, EncoderSettings.cameraRotation(90, 270, front = false, lock = follow))
        // Front sensor mounted at 270.
        assertEquals(270, EncoderSettings.cameraRotation(270, 0, front = true, lock = follow))
        assertEquals(180, EncoderSettings.cameraRotation(270, 90, front = true, lock = follow))
        // Readings snap to the nearest quadrant.
        assertEquals(180, EncoderSettings.cameraRotation(90, 80, front = false, lock = follow))
        assertEquals(270, EncoderSettings.cameraRotation(90, 0, front = false, lock = 270))
    }

    @Test
    fun clampsAndDenormalizes() {
        assertEquals(MediaWire.MIN_BITRATE, EncoderSettings.clampBitrate(1))
        assertEquals(MediaWire.MAX_FPS, EncoderSettings.clampFps(240))
        assertEquals(0f, EncoderSettings.denormalize(0, 1080))
        assertEquals(1079f, EncoderSettings.denormalize(65_535, 1080))
        assertEquals(1079f, EncoderSettings.denormalize(99_999, 1080))
    }

    @Test
    fun screenGeometrySwapsForLandscape() {
        assertEquals(s(1080, 2400), ScreenGeometry.oriented(1080, 2400, android.view.Surface.ROTATION_0))
        assertEquals(s(2400, 1080), ScreenGeometry.oriented(1080, 2400, android.view.Surface.ROTATION_90))
        assertEquals(s(2400, 1080), ScreenGeometry.oriented(1080, 2400, android.view.Surface.ROTATION_270))
    }
}

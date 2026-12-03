package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class DesktopWallpaperTest {
    private val sizes = listOf(2560 to 1504, 2880 to 1632, 1920 to 1080, 1080 to 2408, 1 to 1)

    @Test
    fun drawsFourToFiveBands() {
        for ((w, h) in sizes) {
            val bands = DesktopWallpaper.bands(w, h)
            assertTrue("${w}x$h", bands.size in 4..5)
            for (band in bands) {
                assertEquals(DesktopWallpaper.SEGMENTS, band.segments.size)
            }
        }
    }

    @Test
    fun emptyViewHasNoBands() {
        assertTrue(DesktopWallpaper.bands(0, 1504).isEmpty())
        assertTrue(DesktopWallpaper.bands(2560, 0).isEmpty())
        assertTrue(DesktopWallpaper.bands(-1, -1).isEmpty())
    }

    @Test
    fun geometryIsDeterministic() {
        assertEquals(DesktopWallpaper.bands(2560, 1504), DesktopWallpaper.bands(2560, 1504))
        assertEquals(DesktopWallpaper.bands(1920, 1080), DesktopWallpaper.bands(1920, 1080))
    }

    @Test
    fun everyPointStaysInsideTheViewPlusTheOvershoot() {
        for ((w, h) in sizes) {
            val slack = 0.01f
            val minX = -w * DesktopWallpaper.OVERSHOOT - slack
            val maxX = w * (1f + DesktopWallpaper.OVERSHOOT) + slack
            for (band in DesktopWallpaper.bands(w, h)) {
                for (p in band.points) {
                    assertTrue("$p in ${w}x$h", p.x >= minX && p.x <= maxX)
                    assertTrue("$p in ${w}x$h", p.y >= 0f && p.y <= h.toFloat())
                }
                assertEquals(h.toFloat(), band.bottom, 0f)
            }
        }
    }

    @Test
    fun crestsSpanTheWholeWidthLeftToRight() {
        val w = 2560
        for (band in DesktopWallpaper.bands(w, 1504)) {
            assertTrue("${band.start}", band.start.x < 0f)
            assertTrue("${band.end}", band.end.x > w.toFloat())
            var x = band.start.x
            for (s in band.segments) {
                assertTrue("${s.end}", s.end.x > x)
                assertTrue("$s", s.c1.x >= x && s.c2.x <= s.end.x)
                x = s.end.x
            }
        }
    }

    @Test
    fun bandsLayerBackToFrontWithASoftHighlight() {
        val bands = DesktopWallpaper.bands(2560, 1504)
        val meanY = bands.map { band -> band.points.map { it.y }.average() }
        for (i in 1 until meanY.size) {
            assertTrue("band $i sits below band ${i - 1}", meanY[i] > meanY[i - 1])
        }
        for (band in bands) {
            assertTrue(band.highlightTop < band.highlightBottom)
            assertEquals(band.points.minOf { it.y }, band.highlightTop, 0f)
            assertTrue(band.highlight != band.color)
        }
        // The clock and the status pill sit on the plain top of the desktop.
        assertTrue(bands.minOf { it.highlightTop } > 1504 * 0.25f)
    }

    @Test
    fun tonesStayInStitchsGreyRange() {
        fun luma(c: Int) = (c shr 16 and 0xFF) + (c shr 8 and 0xFF) + (c and 0xFF)
        val darkest = luma(0xFF141417.toInt())
        val lightest = luma(0xFF2E2E34.toInt())
        for (band in DesktopWallpaper.bands(2560, 1504)) {
            for (c in listOf(band.color, band.highlight)) {
                assertEquals("opaque", 0xFF, c ushr 24)
                assertTrue(Integer.toHexString(c), luma(c) in darkest..lightest)
            }
        }
        assertEquals(0x66, DesktopWallpaper.SCRIM_COLOR ushr 24)
        assertEquals(0x0C0C0E, DesktopWallpaper.SCRIM_COLOR and 0xFFFFFF)
        assertEquals(0xFF0C0C0E.toInt(), DesktopWallpaper.BASE_COLOR)
    }
}

package com.conduit.companion

import com.conduit.companion.DesktopWindowBounds.Box
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DesktopWindowBoundsTest {
    @Test
    fun firstWindowIsHalfWidthAndSitsNearTheTopLeft() {
        val b = DesktopWindowBounds.next(2880, 1632, index = 0, stepPx = 80)
        assertEquals(DesktopWindowBounds.Box(346, 98, 1786, 1273), b)
        assertEquals(1440, b.width)
        assertEquals(1175, b.height)
    }

    @Test
    fun windowsCascadeAndWrapAround() {
        val first = DesktopWindowBounds.next(2880, 1632, 0, 80)
        val second = DesktopWindowBounds.next(2880, 1632, 1, 80)
        assertEquals(first.left + 80, second.left)
        assertEquals(first.top + 80, second.top)
        assertEquals(first, DesktopWindowBounds.next(2880, 1632, DesktopWindowBounds.CASCADE_STEPS, 80))
    }

    @Test
    fun windowsStayOnSmallDesktops() {
        for (i in 0 until DesktopWindowBounds.CASCADE_STEPS) {
            val b = DesktopWindowBounds.next(800, 600, i, 200)
            assertTrue("$b", b.left >= 0 && b.top >= 0 && b.right <= 800 && b.bottom <= 600)
            assertTrue("$b", b.width >= 480 && b.height >= 480)
        }
    }

    @Test
    fun fitRefusesEmptyAndInvertedRectangles() {
        assertNull(DesktopWindowBounds.fit(100, 100, 50, 400, 1920, 1080))
        assertNull(DesktopWindowBounds.fit(100, 400, 500, 100, 1920, 1080))
        assertNull(DesktopWindowBounds.fit(100, 100, 100, 400, 1920, 1080))
        assertNull(DesktopWindowBounds.fit(0, 0, 100, 100, 0, 1080))
        assertNull(DesktopWindowBounds.fit(0, 0, 100, 100, 1920, -1))
    }

    @Test
    fun fitKeepsBoundsThatAlreadyFit() {
        assertEquals(Box(200, 100, 1160, 1000), DesktopWindowBounds.fit(200, 100, 1160, 1000, 1920, 1080))
        assertEquals(Box(0, 0, 1920, 1080), DesktopWindowBounds.fit(0, 0, 1920, 1080, 1920, 1080))
    }

    @Test
    fun fitMovesOffScreenBoundsInside() {
        assertEquals(Box(0, 50, 800, 650), DesktopWindowBounds.fit(-100, 50, 700, 650, 1920, 1080))
        assertEquals(Box(1120, 480, 1920, 1080), DesktopWindowBounds.fit(1500, 900, 2300, 1500, 1920, 1080))
        assertEquals(Box(0, 0, 400, 400), DesktopWindowBounds.fit(-5000, -5000, -4600, -4600, 1920, 1080))
    }

    @Test
    fun fitShrinksBoundsLargerThanTheDesktop() {
        assertEquals(Box(0, 0, 1920, 1080), DesktopWindowBounds.fit(-10, -10, 5000, 3000, 1920, 1080))
        assertEquals(
            Box(0, 0, 1920, 1080),
            DesktopWindowBounds.fit(Int.MIN_VALUE, Int.MIN_VALUE, Int.MAX_VALUE, Int.MAX_VALUE, 1920, 1080),
        )
        assertEquals(Box(0, 200, 1920, 800), DesktopWindowBounds.fit(-300, 200, 2500, 800, 1920, 1080))
    }

    @Test
    fun fitGrowsTinyBoundsToTheMinimumSide() {
        assertEquals(Box(100, 100, 420, 420), DesktopWindowBounds.fit(100, 100, 150, 120, 1920, 1080))
        assertEquals(Box(1600, 760, 1920, 1080), DesktopWindowBounds.fit(1900, 1070, 1910, 1075, 1920, 1080))
        assertEquals(Box(10, 10, 60, 60), DesktopWindowBounds.fit(10, 10, 20, 20, 1920, 1080, minSide = 50))
        // On a desktop smaller than minSide, a side grows only to the desktop size.
        assertEquals(Box(0, 0, 200, 150), DesktopWindowBounds.fit(0, 0, 100, 100, 200, 150))
    }

    @Test
    fun fitResultIsAlwaysOnTheDesktop() {
        val desktops = listOf(2880 to 1632, 2560 to 1504, 1920 to 1080, 300 to 200)
        val requests = listOf(
            Box(0, 0, 10, 10),
            Box(-900, 40, 300, 2000),
            Box(2500, 1400, 4000, 4000),
            Box(5, 5, 6000, 6),
        )
        for ((w, h) in desktops) {
            for (r in requests) {
                val where = "$r on ${w}x$h"
                val b = DesktopWindowBounds.fit(r.left, r.top, r.right, r.bottom, w, h)
                    ?: throw AssertionError(where)
                assertTrue("$b $where", b.left >= 0 && b.top >= 0 && b.right <= w && b.bottom <= h)
                assertTrue("$b $where", b.width >= minOf(320, w) && b.height >= minOf(320, h))
            }
        }
    }

    @Test
    fun nextIndexIncreasesForEveryLaunch() {
        val first = DesktopWindowBounds.nextIndex()
        val second = DesktopWindowBounds.nextIndex()
        val third = DesktopWindowBounds.nextIndex()
        assertTrue(first >= 0)
        assertEquals(first + 1, second)
        assertEquals(second + 1, third)
    }
}

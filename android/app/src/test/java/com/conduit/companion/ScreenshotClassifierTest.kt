package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ScreenshotClassifierTest {
    @Test
    fun onlyFinalizedScreenshotsInKnownFoldersMatch() {
        assertTrue(ScreenshotClassifier.isScreenshot("DCIM/Screenshots", false))
        assertTrue(ScreenshotClassifier.isScreenshot("DCIM/Screenshots/", false))
        assertTrue(ScreenshotClassifier.isScreenshot("Pictures/Screenshots", false))
        assertTrue(ScreenshotClassifier.isScreenshot("dcim/screenshots", false))
        assertTrue(ScreenshotClassifier.isScreenshot("Pictures\\Screenshots\\", false))
        // OriginOS / Vivo sometimes nests the capture album one level deeper.
        assertTrue(ScreenshotClassifier.isScreenshot("Pictures/Screenshots/Vivo", false))
        assertFalse(ScreenshotClassifier.isScreenshot("DCIM/Screenshots", true))
        assertFalse(ScreenshotClassifier.isScreenshot("DCIM/Camera", false))
        assertFalse(ScreenshotClassifier.isScreenshot("Pictures/WeChat", false))
        assertFalse(ScreenshotClassifier.isScreenshot(null, false))
        assertFalse(ScreenshotClassifier.isScreenshot("", false))
    }

    @Test
    fun traversalAndUnsafeNamesAreRejected() {
        assertNull(ScreenshotClassifier.normalizeRelativePath("../Screenshots"))
        assertNull(ScreenshotClassifier.normalizeRelativePath("DCIM/../../Screenshots"))
        assertNull(ScreenshotClassifier.normalizeRelativePath("DCIM/./Screenshots"))
        assertNull(ScreenshotClassifier.normalizeRelativePath("DCIM//Screenshots"))
        assertNull(ScreenshotClassifier.normalizeRelativePath("DCIM\u0000/Screenshots"))
        assertEquals("DCIM/Screenshots", ScreenshotClassifier.normalizeRelativePath("/DCIM/Screenshots/"))

        assertEquals(
            "/DCIM/Screenshots/shot.png",
            ScreenshotClassifier.canonicalVirtualPath("DCIM/Screenshots", "shot.png"),
        )
        assertNull(ScreenshotClassifier.canonicalVirtualPath("DCIM/Screenshots", "../shot.png"))
        assertNull(ScreenshotClassifier.canonicalVirtualPath("DCIM/Screenshots", ".."))
        assertNull(ScreenshotClassifier.canonicalVirtualPath("DCIM/Screenshots", "."))
        assertNull(ScreenshotClassifier.canonicalVirtualPath("DCIM/Screenshots", "a/b.png"))
        assertNull(ScreenshotClassifier.canonicalVirtualPath("../Screenshots", "shot.png"))
    }

    @Test
    fun baselineRequiresBothANewerIdAndAPostEnableTimestamp() {
        val baseline = ScreenshotBaseline(maxMediaId = 100, enabledAtMs = 10_000)
        assertTrue(ScreenshotClassifier.isNewerThanBaseline(101, 10_000, baseline))
        assertTrue(ScreenshotClassifier.isNewerThanBaseline(101, 9_000, baseline))
        assertFalse(ScreenshotClassifier.isNewerThanBaseline(100, 10_000, baseline))
        assertFalse(ScreenshotClassifier.isNewerThanBaseline(101, 7_000, baseline))
    }

    @Test
    fun deduplicatorEmitsOnceAndStaysBounded() {
        val d = ScreenshotDeduplicator(capacity = 2)
        assertTrue(d.firstSighting(1))
        assertFalse(d.firstSighting(1))
        assertTrue(d.firstSighting(2))
        // Touch 1 (still within the LRU), then insert 3; 2 is evicted.
        assertFalse(d.firstSighting(1))
        assertTrue(d.firstSighting(3))
        assertTrue(d.firstSighting(1))
        assertTrue(d.firstSighting(2))
        assertEquals(2, d.size())
        d.clear()
        assertEquals(0, d.size())
    }
}

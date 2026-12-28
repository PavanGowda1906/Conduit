package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ScreenshotClassifierTest {
    @Test
    fun onlyFinalizedCapturesInKnownFoldersMatch() {
        assertTrue(ScreenshotClassifier.isHandoffImage("DCIM/Screenshots", false))
        assertTrue(ScreenshotClassifier.isHandoffImage("DCIM/Screenshots/", false))
        assertTrue(ScreenshotClassifier.isHandoffImage("Pictures/Screenshots", false))
        assertTrue(ScreenshotClassifier.isHandoffImage("dcim/screenshots", false))
        assertTrue(ScreenshotClassifier.isHandoffImage("Pictures\\Screenshots\\", false))
        // OriginOS / Vivo sometimes nests the capture album one level deeper.
        assertTrue(ScreenshotClassifier.isHandoffImage("Pictures/Screenshots/Vivo", false))
        assertTrue(ScreenshotClassifier.isHandoffImage("DCIM/Camera", false))
        assertTrue(ScreenshotClassifier.isHandoffImage("dcim/camera/", false))
        assertTrue(ScreenshotClassifier.isHandoffImage("Pictures/Camera/2026", false))
        assertFalse(ScreenshotClassifier.isHandoffImage("DCIM/Screenshots", true))
        // Sony's folder and other cameras' own ones.
        assertTrue(ScreenshotClassifier.isHandoffImage("DCIM/100ANDRO/", false))
        assertTrue(ScreenshotClassifier.isHandoffImage("DCIM/OpenCamera", false))
        assertFalse(ScreenshotClassifier.isHandoffImage("DCIM/Facebook", false))
        assertFalse(ScreenshotClassifier.isHandoffImage("DCIM", false))
        assertFalse(ScreenshotClassifier.isHandoffImage("Pictures/WeChat", false))
        assertFalse(ScreenshotClassifier.isHandoffImage(null, false))
        assertFalse(ScreenshotClassifier.isHandoffImage("", false))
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

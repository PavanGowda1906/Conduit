package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DesktopLaunchRequestTest {
    private val own = "com.conduit.companion"

    private fun parse(
        pkg: String?,
        left: Int? = null,
        top: Int? = null,
        right: Int? = null,
        bottom: Int? = null,
    ) = DesktopLaunchRequest.parse(pkg, left, top, right, bottom, ownPackage = own)

    @Test
    fun extrasMatchTheMacCommand() {
        assertEquals("conduit.package", DesktopLaunchRequest.EXTRA_PACKAGE)
        assertEquals("conduit.left", DesktopLaunchRequest.EXTRA_LEFT)
        assertEquals("conduit.top", DesktopLaunchRequest.EXTRA_TOP)
        assertEquals("conduit.right", DesktopLaunchRequest.EXTRA_RIGHT)
        assertEquals("conduit.bottom", DesktopLaunchRequest.EXTRA_BOTTOM)
    }

    @Test
    fun validPackageWithoutBounds() {
        assertEquals(DesktopLaunchRequest("com.android.settings", null), parse("com.android.settings"))
    }

    @Test
    fun validPackageWithAllFourBounds() {
        val request = parse("com.android.filemanager", 100, 50, 1380, 1133)
        assertEquals(
            DesktopLaunchRequest("com.android.filemanager", DesktopWindowBounds.Box(100, 50, 1380, 1133)),
            request,
        )
    }

    @Test
    fun partialBoundsAreRefused() {
        assertNull(parse("com.android.settings", left = 0))
        assertNull(parse("com.android.settings", left = 0, top = 0))
        assertNull(parse("com.android.settings", left = 0, top = 0, right = 100))
        assertNull(parse("com.android.settings", top = 0, right = 100, bottom = 100))
        assertNull(parse("com.android.settings", bottom = 100))
    }

    @Test
    fun outOfRangeOrMistypedBoundsAreRefused() {
        // The activity reads an extra of the wrong type as Int.MIN_VALUE.
        assertNull(parse("com.android.settings", Int.MIN_VALUE, 0, 100, 100))
        assertNull(parse("com.android.settings", 0, 0, 16_385, 100))
        assertNull(parse("com.android.settings", 0, -16_385, 100, 100))
        assertEquals(
            DesktopWindowBounds.Box(-16_384, -16_384, 16_384, 16_384),
            parse("com.android.settings", -16_384, -16_384, 16_384, 16_384)?.bounds,
        )
    }

    @Test
    fun ownPackageAndMissingPackageAreRefused() {
        assertNull(parse(own))
        assertNull(parse(own, 0, 0, 100, 100))
        assertNull(parse(null))
        assertNull(parse(""))
    }

    @Test
    fun badPackagesAreRefused() {
        val bad = listOf(
            "com.a;b", "com", "com..a", "com.a/.B", "1com.a", "com.a b", "com.a.", ".com.a", "com.1a",
            "com.a\$b", "com.a\nb", "com.ä", "com.a-b", "com.a'b", "a." + "b".repeat(254),
        )
        for (name in bad) {
            assertFalse(name, DesktopLaunchRequest.isValidPackage(name))
            assertNull(name, parse(name))
        }
        assertEquals(256, ("a." + "b".repeat(254)).toByteArray(Charsets.UTF_8).size)
    }

    @Test
    fun goodPackagesPass() {
        val good = listOf("com.spotify.music", "com.android.settings", "A.b", "org.mozilla.firefox_beta", "a." + "b".repeat(253))
        for (name in good) {
            assertTrue(name, DesktopLaunchRequest.isValidPackage(name))
        }
        assertEquals(255, ("a." + "b".repeat(253)).length)
    }

    @Test
    fun resolveBoundsFitsOversizedRequestsInsideTheDesktop() {
        val request = parse("com.android.settings", -500, -300, 4000, 2500)!!
        val b = DesktopLaunchRequest.resolveBounds(request, 2560, 1504, cascadeIndex = 0, stepPx = 60)
        assertEquals(DesktopWindowBounds.Box(0, 0, 2560, 1504), b)
    }

    @Test
    fun resolveBoundsMovesOffScreenRequestsOnto2560x1504() {
        val request = parse("com.android.settings", 2400, 1400, 3200, 2000)!!
        val b = DesktopLaunchRequest.resolveBounds(request, 2560, 1504, cascadeIndex = 0, stepPx = 60)
        assertEquals(DesktopWindowBounds.Box(1760, 904, 2560, 1504), b)
        assertEquals(800, b.width)
        assertEquals(600, b.height)
    }

    @Test
    fun resolveBoundsKeepsRequestsThatAlreadyFit() {
        val request = parse("com.android.settings", 0, 0, 1280, 1504)!!
        val b = DesktopLaunchRequest.resolveBounds(request, 2560, 1504, cascadeIndex = 3, stepPx = 60)
        assertEquals(DesktopWindowBounds.Box(0, 0, 1280, 1504), b)
    }

    @Test
    fun resolveBoundsFallsBackToTheCascade() {
        val none = parse("com.android.settings")!!
        assertEquals(
            DesktopWindowBounds.next(2560, 1504, 3, 60),
            DesktopLaunchRequest.resolveBounds(none, 2560, 1504, cascadeIndex = 3, stepPx = 60),
        )
        // Inverted bounds cannot be fitted, so they open at the cascade position too.
        val inverted = parse("com.android.settings", 900, 900, 100, 100)!!
        assertEquals(
            DesktopWindowBounds.next(2560, 1504, 1, 60),
            DesktopLaunchRequest.resolveBounds(inverted, 2560, 1504, cascadeIndex = 1, stepPx = 60),
        )
    }
}

package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

class DesktopPictureTest {
    private val blue = "0e2238,2c6c9e,154a78,081626,e9b98f"

    @Test
    fun takesWhatTheComputerSends() {
        assertEquals("com.conduit.companion.action.DESKTOP_STYLE", DesktopStyle.ACTION)
        val s = DesktopStyle.parse(9, blue)!!
        assertEquals(9, s.displayId)
        assertEquals(listOf(0xFF0E2238, 0xFF2C6C9E, 0xFF154A78, 0xFF081626, 0xFFE9B98F).map { it.toInt() }, s.colors)
    }

    @Test
    fun refusesEverythingElse() {
        // The phone's own display keeps its look.
        for (d in listOf(null, 0, -1)) assertNull(DesktopStyle.parse(d, blue))
        val wrong = listOf(
            null, "", "0e2238", "$blue,000000", blue.dropLast(1), blue.uppercase(), blue.replace('9', '+'),
            "0e2238,2c6c9e,154a78,0816260,9b98f", ",,,,", "-e2238,2c6c9e,154a78,081626,e9b98f",
        )
        for (c in wrong) assertNull(c, DesktopStyle.parse(9, c))
    }

    @Test
    fun aStyleBelongsToItsDisplay() {
        var told = 0
        val l = { told += 1 }
        DesktopStyles.listen(l)
        val s = DesktopStyle.parse(9, blue)!!
        DesktopStyles.set(s)
        DesktopStyles.set(s.copy())
        DesktopStyles.unlisten(l)
        assertEquals(1, told)
        assertSame(s, DesktopStyles.of(9))
        assertNull(DesktopStyles.of(0))
        assertNull(DesktopStyles.of(10))
        DesktopStyles.set(DesktopStyle.parse(10, blue)!!)
        assertEquals("nobody listens", 1, told)
    }

    @Test
    fun thePictureCoversTheDesktopAndKeepsItsShape() {
        for ((w, h) in listOf(1920 to 1080, 2560 to 1504, 1000 to 1000, 1200 to 800)) {
            val p = DesktopPicture.place(w, h)
            assertTrue(p.x <= 0f && p.y <= 0f)
            assertTrue(p.x + DesktopPicture.WIDTH * p.scale >= w - 0.01f)
            assertTrue(p.y + DesktopPicture.HEIGHT * p.scale >= h - 0.01f)
            assertEquals(w / 2f, p.x + DesktopPicture.WIDTH * p.scale / 2f, 0.01f)
        }
    }

    /** Each second curve goes on in the direction of the first, and the waves lie one before the other. */
    @Test
    fun theWavesAreSmooth() {
        assertEquals(3, DesktopPicture.crests.size)
        for (c in DesktopPicture.crests) {
            val (a, b) = c.curves
            assertEquals(2 * a[4] - a[2], b[0], 0.01f)
            assertEquals(2 * a[5] - a[3], b[1], 0.01f)
            assertEquals(DesktopPicture.right, b[4], 0f)
        }
        assertEquals(DesktopPicture.crests.map { it.top }.sorted(), DesktopPicture.crests.map { it.top })
    }
}

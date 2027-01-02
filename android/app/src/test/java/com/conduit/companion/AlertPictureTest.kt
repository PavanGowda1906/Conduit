package com.conduit.companion

import org.junit.Assert.assertArrayEquals
import org.junit.Test

class AlertPictureTest {
    @Test
    fun `a picture fills the square and keeps its shape`() {
        assertArrayEquals(intArrayOf(0, 0, 100, 100), AlertPicture.filling(48, 48, 100))
        assertArrayEquals("wide: cut left and right", intArrayOf(-50, 0, 150, 100), AlertPicture.filling(400, 200, 100))
        assertArrayEquals("tall: cut above and below", intArrayOf(0, -50, 100, 150), AlertPicture.filling(200, 400, 100))
        assertArrayEquals("a drawable without a size", intArrayOf(0, 0, 100, 100), AlertPicture.filling(-1, -1, 100))
    }
}

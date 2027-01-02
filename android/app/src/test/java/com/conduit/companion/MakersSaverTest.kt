package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

class MakersSaverTest {
    @Test
    fun `each maker is known by the names its phones give`() {
        val all: (String) -> Boolean = { true }
        assertEquals(MakersSaver.Vivo, MakersSaver.of("vivo", all))
        assertEquals(MakersSaver.Oppo, MakersSaver.of("OnePlus", all))
        assertEquals(MakersSaver.Xiaomi, MakersSaver.of("Xiaomi", all))
        assertEquals(MakersSaver.Transsion, MakersSaver.of("INFINIX MOBILITY LIMITED", all))
        assertNull(MakersSaver.of("Google", all))
        assertNull(MakersSaver.of("", all))
    }

    @Test
    fun `a phone with another Android on it has none`() {
        assertNull(MakersSaver.of("samsung") { false })
        assertEquals(MakersSaver.Samsung, MakersSaver.of("samsung") { it == "com.samsung.android.lool" })
    }

    @Test
    fun `Android lets Conduit see every one of them`() {
        val manifest = File("src/main/AndroidManifest.xml").readText()
        for (page in MakersSaver.entries.flatMap { it.pages }) {
            assertTrue(page.pkg, manifest.contains("<package android:name=\"${page.pkg}\" />"))
        }
    }
}

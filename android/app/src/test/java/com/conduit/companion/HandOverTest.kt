package com.conduit.companion

import java.util.Base64
import kotlin.concurrent.thread
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class HandOverTest {
    private fun b64(s: String) = Base64.getUrlEncoder().withoutPadding().encodeToString(s.toByteArray())

    @Test fun onlyTheAppInFrontAndOnlyAfterThePasteCounts() {
        HandOver.read("com.android.systemui", 200)
        HandOver.read("com.chat", 90) // an app that looks at every new clipboard
        assertFalse(HandOver.awaitRead("com.chat", 100, 20))
        HandOver.read("com.chat", 150)
        assertTrue(HandOver.awaitRead("com.chat", 100, 0))
        assertFalse(HandOver.awaitRead("com.other", 100, 0))
    }

    @Test fun waitsForAReadThatComesLater() {
        val reader = thread { Thread.sleep(60); HandOver.read("com.slow", 1_000) }
        val start = System.nanoTime()
        assertTrue(HandOver.awaitRead("com.slow", 900, 5_000))
        assertTrue((System.nanoTime() - start) / 1_000_000 < 3_000)
        reader.join()
    }

    @Test fun tellsWhatBecameOfARequestAndForgetsOldOnes() {
        assertNull(HandOver.awaitOutcome("a", 10))
        HandOver.finished("a", HandOver.NONE)
        assertEquals(HandOver.NONE, HandOver.awaitOutcome("a", 0))
        repeat(20) { HandOver.finished("n$it", HandOver.OPENED) }
        assertNull(HandOver.awaitOutcome("a", 0))
        assertEquals(HandOver.OPENED, HandOver.awaitOutcome("n19", 0))
    }

    @Test fun readsFileNamesOfEveryKind() {
        val path = "/Download/Conduit/it's 100% \"fine\" ; rm -rf \$HOME \uD83D\uDE00.pdf"
        assertEquals(listOf(path), GiveRequest.parse("a-1", "com.whatsapp", arrayOf(b64(path)))?.paths)
        assertEquals(emptyList<String>(), GiveRequest.parse("a-1", "com.whatsapp", null)?.paths)
    }

    @Test fun refusesWhatIsNotOurs() {
        for (path in listOf("/DCIM/a.jpg", "/Download/Conduit/../../DCIM/a.jpg", "/Download/Conduit/", "Download/Conduit/a", "/Download/Conduit/a\u0000b")) {
            assertNull(path, GiveRequest.parse("a", "com.whatsapp", arrayOf(b64(path))))
        }
        val good = arrayOf(b64("/Download/Conduit/a.pdf"))
        assertNull(GiveRequest.parse("a", "com.whatsapp", arrayOf("***")))
        assertNull(GiveRequest.parse("a", "com.whatsapp", emptyArray()))
        assertNull(GiveRequest.parse("a b", "com.whatsapp", good))
        assertNull(GiveRequest.parse(null, "com.whatsapp", good))
        assertNull(GiveRequest.parse("a", "whatsapp; reboot", good))
        assertNull(GiveRequest.parse("a", null, good))
    }

    @Test fun oneTypeForAllOfThem() {
        assertEquals("image/png", GiveRequest.commonMime(listOf("image/png", "image/png")))
        assertEquals("image/*", GiveRequest.commonMime(listOf("image/png", "image/jpeg")))
        assertEquals("*/*", GiveRequest.commonMime(listOf("image/png", "application/pdf")))
    }
}

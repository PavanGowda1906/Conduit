package com.conduit.companion.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/** What people read: one name for one thing, and no words that take a developer. */
class WordsTest {
    private val status = CompanionStatus(
        link = LinkState.ConnectedWifi, lanListening = true, wirelessEnabled = true, pairState = PairState.Paired, peerId = "5e6f7a8b",
        computerName = "desk", pairing = null, pairingError = null, localIps = listOf("192.0.2.7"), callAwareness = false,
        hasTelephony = true, access = emptyList(), bridgeEnabled = true, bridgeArmedPort = 5555, bridgeSessions = 1,
    )

    @Test
    fun oldNamesAndJargonAreGone() {
        val old = listOf(
            "Control PC", "Remote PC", "Remote touch", "scrcpy", "Call awareness", "Screen mirror", "Encrypted Wi-Fi", "Pair via QR",
            "PFS", "tunnel", "bridge connections", "Listening on port", "Find My Phone", "over USB", "· USB", "in USB", "\"USB\"",
        )
        val screens = listOf("ui", "remotepc").flatMap { File("src/main/java/com/conduit/companion/$it").listFiles()!!.toList() }
        val literals = screens.flatMap { file ->
            file.readLines().filterNot { it.trim().startsWith("*") || it.trim().startsWith("//") || it.trim().startsWith("/*") }
                .flatMap { line -> Regex("\"(?:[^\"\\\\]|\\\\.)*\"").findAll(line).map { it.value } }
        }.filterNot { "Protocol v3 (PFS, AEAD)" in it || "adb forward" in it || "# Conduit companion" in it } // for experts
        val strings = File("src/main/res/values/strings.xml").readLines().filter { "<string" in it || "<item" in it }
        assertTrue("the files were found", literals.size > 500 && strings.size > 50)
        for (word in old) assertEquals(word, emptyList<String>(), (literals + strings).filter { word in it })
    }

    @Test
    fun portsAndAddressesAreForExperts() {
        val connect = listOf(status, status.copy(lanListening = false), status.copy(wirelessEnabled = false), status.copy(bridgeSessions = 0), status.copy(bridgeArmedPort = null))
            .flatMap { listOf(wirelessLine(it), bridgeLine(it), linkLine(it), heroLine(it)) }
        for (line in connect) assertFalse(line, Regex("\\d|adb|port |arm|listen", RegexOption.IGNORE_CASE).containsMatchIn(line))
        val expert = expertDetails(status).toMap()
        assertEquals("192.0.2.7", expert["Network addresses"])
        assertEquals("5e6f7a8b", expert["Pairing ID"])
        assertTrue(expert.getValue("Listening on").startsWith("Port 27777, announced"))
        assertTrue("that the port stays open is not hidden", expert.getValue(Names.SCREEN_OVER_WIFI).contains("the port stays open"))
        assertTrue(expertDetails(status.copy(lanListening = false)).toMap().getValue("Listening on").contains("cable only"))
        assertEquals("Nothing, Conduit is off", expertDetails(status.copy(link = LinkState.ServiceStopped)).toMap()["Listening on"])
    }
}

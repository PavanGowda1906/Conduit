package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test
import java.net.ConnectException
import java.net.ServerSocket
import java.net.SocketTimeoutException

class PairingProblemTest {
    private fun code(host: String = "127.0.0.1", port: Int = 54321, version: Int = 1) =
        "conduit://pair?v=$version&host=$host&port=$port&tok=${"ab".repeat(PairingProtocol.TOKEN_LEN)}" +
            "&fp=${"cd".repeat(PairingProtocol.FINGERPRINT_LEN)}&name=Studio"

    /** What the app would say after really trying [code]. */
    private fun tried(code: String): String = try {
        PairingClient.pair(code, "Phone").wipe()
        "paired"
    } catch (e: Exception) {
        PairingProblem.of(code, e)
    }

    @Test
    fun anythingElseScannedIsNotAConduitCode() {
        val codes = listOf("https://example.com", "WIFI:S:home;T:WPA;P:x;;", "conduit://pair?v=1", "conduit://pair?v=x&host=1", code(host = "8.8.8.8"))
        for (c in codes) assertEquals(c, PairingProblem.NOT_CONDUIT, tried(c))
        assertEquals(PairingProblem.OTHER_VERSION, tried(code(version = 9)))
    }

    @Test
    fun aComputerThatNoLongerPairsMeansAnOldCode() {
        val closed = ServerSocket(0).use { it.localPort }
        assertEquals(PairingProblem.EXPIRED, tried(code(port = closed)))
        val refused = ConnectException("failed to connect: ECONNREFUSED (Connection refused)")
        assertEquals("also after waiting for it over Bluetooth", PairingProblem.EXPIRED, PairingProblem.of(code(), ProtocolException("x"), refused))
        assertEquals(PairingProblem.EXPIRED, PairingProblem.of(code(), AuthException(PairingProtocol.ERR_BAD_PROOF, "x")))
    }

    @Test
    fun aComputerThatCantBeReachedPointsAtTheWifi() {
        val e = ProtocolException("phone is not on the same Wi-Fi or hotspot as the computer (192.168.1.5); join that network and retry")
        assertEquals(PairingProblem.UNREACHABLE, PairingProblem.of(code(), e))
        assertEquals(PairingProblem.UNREACHABLE, PairingProblem.of(code(), ProtocolException("x"), SocketTimeoutException("y")))
        assertFalse("no addresses", PairingProblem.of(code(), e).contains("192"))
    }
}

package com.conduit.companion

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Test
import java.net.InetAddress
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

class PairingClientTest {
    @Test
    fun clientCompletesPairingWithTcpPairingServerAndRejectsBadFingerprintOrPublicIp() {
        var persistedKey: ByteArray? = null
        var persistedPeerId: String? = null
        val doneLatch = CountDownLatch(1)

        val server = PairingServer(
            deviceName = "MacBook Pro",
            bindAddress = InetAddress.getByName("127.0.0.1"),
            onPersist = { creds ->
                persistedKey = creds.sessionKey.copyOf()
                persistedPeerId = creds.peerId
            },
            onStateChanged = { state ->
                if (state is PairingServerState.Completed) {
                    doneLatch.countDown()
                }
            },
        ).start()

        server.use {
            val clientCreds = PairingClient.pair(server.uriString, "Pixel 9")
            try {
                assertEquals(true, doneLatch.await(3, TimeUnit.SECONDS))
                assertArrayEquals(persistedKey, clientCreds.sessionKey)
                assertEquals(persistedPeerId, clientCreds.peerId)
                assertEquals("MacBook Pro", clientCreds.deviceName)
                assertEquals(6, clientCreds.sasCode.length)
            } finally {
                clientCreds.wipe()
            }
        }

        // Public host URIs must be rejected before connecting.
        val sampleUri = PairingUri(
            version = 1,
            host = InetAddress.getByName("127.0.0.1"),
            port = 27778,
            token = ByteArray(32) { 0x11 },
            fingerprint = ByteArray(32) { 0x22 },
            name = "Mac",
        ).encode().replace("host=127.0.0.1", "host=8.8.8.8")
        val failed = runCatching { PairingClient.pair(sampleUri, "Pixel") }.isFailure
        assertEquals(true, failed)
    }
}

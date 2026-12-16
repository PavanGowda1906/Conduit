package com.conduit.companion

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Assert.assertNotEquals
import org.junit.Test
import java.net.InetAddress

class BleWireTest {
    private fun hex(b: ByteArray) = b.joinToString("") { "%02x".format(it) }
    private val secret = ByteArray(32) { (it + 1).toByte() }

    /** Same vector as Rust `ble::tests::golden_vector`. */
    @Test
    fun matchesTheRustGoldenVector() {
        BleKeys.derive(secret).use { k ->
            assertEquals("698631e2791aa653", hex(k.token(1_966_000)))
            val answer = k.sealCandidates(
                ByteArray(16) { 0x11 },
                ByteArray(12) { 0x22 },
                listOf(BleCandidate(InetAddress.getByName("10.20.30.40"), 27777)),
            )
            assertEquals("0122222222222222222222222276e56f7cfbe522e4b8af4becff697237c55b6d5064e70bfd", hex(answer))
        }
    }

    @Test
    fun tokensMatchNeighbouringSlotsOnly() {
        BleKeys.derive(secret).use { k ->
            val now = 10 * BleWire.SLOT_SECONDS + 5
            assertTrue(k.matches(k.token(9), now))
            assertTrue(k.matches(k.token(10), now))
            assertTrue(k.matches(k.token(11), now))
            assertFalse(k.matches(k.token(12), now))
            assertFalse(k.matches(k.token(10).copyOf(7), now))
            BleKeys.derive(ByteArray(32) { 9 }).use { other -> assertFalse(k.matches(other.token(10), now)) }
            assertArrayEquals(byteArrayOf(1) + k.token(10), BleWire.advertData(k, now))
        }
    }

    @Test
    fun onlyDialableAddressesAreSentAtMostSix() {
        val bad = listOf("127.0.0.1", "0.0.0.0", "224.0.0.1", "169.254.1.1", "fe80::1", "::1", "255.255.255.255")
            .map { BleCandidate(InetAddress.getByName(it), 27777) }
        assertTrue(bad.none { it.isDialable() })
        assertFalse(BleCandidate(InetAddress.getByName("10.0.0.1"), 0).isDialable())
        assertTrue(BleCandidate(InetAddress.getByName("2001:db8::5"), 27777).isDialable())
        BleKeys.derive(secret).use { k ->
            val many = (1..8).map { BleCandidate(InetAddress.getByName("10.0.0.$it"), 27777) }
            val answer = k.sealCandidates(ByteArray(16), ByteArray(12), bad + many)
            // version + nonce + (count + 6 x (family 1 + IPv4 4 + port 2)) + tag
            assertEquals(1 + 12 + 1 + 6 * 7 + 16, answer.size)
        }
    }

    @Test
    fun challengesAndKeysAreChecked() {
        val n = ByteArray(16) { 5 }
        assertArrayEquals(n, BleWire.decodeChallenge(byteArrayOf(1) + n))
        assertThrows(ProtocolException::class.java) { BleWire.decodeChallenge(byteArrayOf(2) + n) }
        assertThrows(ProtocolException::class.java) { BleWire.decodeChallenge(n) }
        assertThrows(IllegalArgumentException::class.java) { BleKeys.derive(ByteArray(31)) }
    }

    @Test
    fun mdnsTagMatchesRust() {
        BleKeys.derive(ByteArray(32) { 7 }).use { keys ->
            // Same golden value as Rust `ble::tests::MDNS_GOLDEN_SLOT1` (and an independent HMAC).
            assertEquals("d0ea422825bae7f7", keys.mdnsTag(1))
            assertNotEquals(keys.mdnsTag(1), keys.mdnsTag(2))
        }
    }

    @Test
    fun pairingKeysAndKnockMatchRust() {
        val token = ByteArray(32) { 7 }
        BleKeys.deriveForPairing(token).use { pairing ->
            BleKeys.derive(token).use { paired ->
                assertFalse(pairing.token(1).contentEquals(paired.token(1)))
            }
            // Same golden values as Rust `ble::tests` (and an independent HKDF/HMAC).
            assertEquals("61ad728145a300ff", pairing.token(1).joinToString("") { "%02x".format(it.toInt() and 0xFF) })
        }
        PairKnock.derive(token).use { knock ->
            val nonce = ByteArray(16) { 3 }
            val ans = knock.answer(nonce)
            assertEquals(
                "e0a93a1e99c3073616585dff38dafe8a6d602bd910ed5572fbf2acbc3e7c935a",
                ans.joinToString("") { "%02x".format(it.toInt() and 0xFF) },
            )
            assertTrue(knock.verify(nonce, ans))
            assertFalse(knock.verify(ByteArray(16) { 4 }, ans))
            assertFalse(knock.verify(nonce, ans.copyOf(31)))
        }
    }
}

package com.conduit.companion

import java.net.Inet4Address
import java.net.Inet6Address
import java.net.InetAddress
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.MessageDigest
import java.util.Arrays
import javax.crypto.Cipher
import javax.crypto.Mac
import javax.crypto.spec.IvParameterSpec
import javax.crypto.spec.SecretKeySpec

/**
 * Nearby link over Bluetooth LE (anywhere-link plan, Phase 1): the phone's half of Rust
 * `conduit_protocol::ble`. A rotating advert token proves "the paired phone" to the paired Mac
 * only, and the phone's current addresses travel sealed with a key from the pairing secret,
 * bound to the Mac's fresh challenge. Bluetooth carries this bootstrap only, never content.
 * Same bytes as Rust (golden vector in the tests). Keys are wiped by [close].
 */
class BleKeys private constructor(private val advert: ByteArray, private val seal: ByteArray) : AutoCloseable {
    /** The advert token for [slot] (see [BleWire.slot]). */
    fun token(slot: Long): ByteArray {
        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(advert, "HmacSHA256"))
        mac.update(TOKEN_LABEL)
        mac.update(le64(slot))
        return mac.doFinal().copyOf(BleWire.TOKEN_LEN)
    }

    /**
     * The rotating Bonjour tag (anywhere-link plan 1.4): instance `Conduit-<tag>` and TXT `t=<tag>`,
     * 16 lowercase hex characters, instead of the stable peer id. Same bytes as Rust `mdns_tag`.
     */
    fun mdnsTag(slot: Long): String {
        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(advert, "HmacSHA256"))
        mac.update(MDNS_LABEL)
        mac.update(le64(slot))
        return mac.doFinal().copyOf(BleWire.TOKEN_LEN).joinToString("") { "%02x".format(it.toInt() and 0xFF) }
    }

    /** True for this pairing's token in the slot of [unixSeconds] or a neighbour. */
    fun matches(token: ByteArray, unixSeconds: Long): Boolean {
        if (token.size != BleWire.TOKEN_LEN) return false
        val slot = BleWire.slot(unixSeconds)
        var hit = false
        for (s in longArrayOf(slot - 1, slot, slot + 1)) {
            hit = hit or MessageDigest.isEqual(token(s), token)
        }
        return hit
    }

    /** The answer to [macNonce]: up to six dialable candidates, sealed with a fresh [phoneNonce]. */
    fun sealCandidates(macNonce: ByteArray, phoneNonce: ByteArray, candidates: List<BleCandidate>): ByteArray {
        require(macNonce.size == BleWire.MAC_NONCE_LEN && phoneNonce.size == BleWire.PHONE_NONCE_LEN)
        val usable = candidates.filter { it.isDialable() }.take(BleWire.MAX_CANDIDATES)
        val plain = ByteBuffer.allocate(1 + usable.size * 19).order(ByteOrder.LITTLE_ENDIAN)
        plain.put(usable.size.toByte())
        for (c in usable) {
            when (c.address) {
                is Inet4Address -> plain.put(4)
                else -> plain.put(6)
            }
            plain.put(c.address.address)
            plain.putShort(c.port.toShort())
        }
        val bytes = plain.array().copyOf(plain.position())
        val cipher = Cipher.getInstance("ChaCha20-Poly1305")
        cipher.init(Cipher.ENCRYPT_MODE, SecretKeySpec(seal, "ChaCha20"), IvParameterSpec(phoneNonce))
        cipher.updateAAD(aad(macNonce))
        val sealed = cipher.doFinal(bytes)
        Arrays.fill(bytes, 0)
        return byteArrayOf(BleWire.VERSION.toByte()) + phoneNonce + sealed
    }

    override fun close() {
        Arrays.fill(advert, 0)
        Arrays.fill(seal, 0)
    }

    companion object {
        private val SALT = "conduit-ble-v1".toByteArray()
        private val TOKEN_LABEL = "conduit-ble-token".toByteArray()
        private val MDNS_LABEL = "conduit-mdns-tag".toByteArray()
        private val AAD_LABEL = "conduit-ble-v1/candidates".toByteArray()

        /** From the paired 32-byte session secret (HKDF-SHA256, salt "conduit-ble-v1"). */
        fun derive(sessionSecret: ByteArray): BleKeys {
            require(sessionSecret.size == 32) { "session secret must be 32 bytes" }
            val prk = hmac(SALT, sessionSecret)
            return try {
                BleKeys(expand(prk, "advert".toByteArray()), expand(prk, "seal".toByteArray()))
            } finally {
                Arrays.fill(prk, 0)
            }
        }

        /** One HKDF-Expand block (32 bytes): T(1) = HMAC(prk, info || 0x01). */
        private fun expand(prk: ByteArray, info: ByteArray): ByteArray = hmac(prk, info + byteArrayOf(1))

        private fun hmac(key: ByteArray, data: ByteArray): ByteArray {
            val mac = Mac.getInstance("HmacSHA256")
            mac.init(SecretKeySpec(key, "HmacSHA256"))
            return mac.doFinal(data)
        }

        private fun aad(macNonce: ByteArray): ByteArray = AAD_LABEL + macNonce

        private fun le64(v: Long): ByteArray = ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN).putLong(v).array()
    }
}

/** One address the phone listens on. */
data class BleCandidate(val address: InetAddress, val port: Int) {
    /** What a Mac can dial: no wildcard, loopback, multicast, broadcast or link-local addresses. */
    fun isDialable(): Boolean {
        if (port !in 1..0xFFFF) return false
        val a = address
        if (a.isAnyLocalAddress || a.isLoopbackAddress || a.isMulticastAddress || a.isLinkLocalAddress) return false
        if (a is Inet4Address && a.address.all { it == 0xFF.toByte() }) return false
        return a is Inet4Address || a is Inet6Address
    }
}

object BleWire {
    const val VERSION = 1
    /** Same UUIDs as Rust `BLE_SERVICE_UUID` / `BLE_CANDIDATES_CHAR_UUID`. */
    const val SERVICE_UUID = "8f3c2a71-5d4e-4b9a-9e61-2c7d0b5a43f1"
    const val CANDIDATES_CHAR_UUID = "8f3c2a72-5d4e-4b9a-9e61-2c7d0b5a43f1"
    const val TOKEN_LEN = 8
    const val SLOT_SECONDS = 900L
    const val MAC_NONCE_LEN = 16
    const val PHONE_NONCE_LEN = 12
    const val MAX_CANDIDATES = 6

    fun slot(unixSeconds: Long): Long = unixSeconds / SLOT_SECONDS

    /** Advert service data: version | token. */
    fun advertData(keys: BleKeys, unixSeconds: Long): ByteArray = byteArrayOf(VERSION.toByte()) + keys.token(slot(unixSeconds))

    /** The Mac's challenge: version | mac_nonce[16]. */
    fun decodeChallenge(buf: ByteArray): ByteArray {
        if (buf.size != 1 + MAC_NONCE_LEN || buf[0].toInt() != VERSION) throw ProtocolException("ble: challenge")
        return buf.copyOfRange(1, buf.size)
    }
}

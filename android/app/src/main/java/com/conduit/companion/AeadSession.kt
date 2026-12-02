package com.conduit.companion

import java.io.ByteArrayOutputStream
import java.io.Closeable
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.charset.StandardCharsets
import java.security.GeneralSecurityException
import java.util.Arrays
import javax.crypto.AEADBadTagException
import javax.crypto.Cipher
import javax.crypto.Mac
import javax.crypto.spec.IvParameterSpec
import javax.crypto.spec.SecretKeySpec

/** Which side of the tunnel this process is on. */
enum class AeadRole { CLIENT, SERVER }

/**
 * Mandatory post-auth AEAD session (Protocol v3 PFS): HKDF-SHA256 key derivation plus directional
 * ChaCha20-Poly1305 frame sealing/opening.
 *
 * Mirrors Rust `conduit-protocol::aead`:
 * `PRK = HMAC-SHA256(salt = client_nonce || server_nonce, session_key || ecdh_shared_secret)`,
 * then `HKDF-Expand(PRK, "conduit-v3-aead-c2s" | "conduit-v3-aead-s2c", 32)`.
 *
 * Nonces are `[0, 0, 0, 0] || counter.to_le_bytes()`; counters are per-direction and never
 * wrap. The 12-byte frame header is authenticated as AAD. Keys are zeroed by [close].
 */
class AeadSession internal constructor(
    private val sendKey: ByteArray,
    private val recvKey: ByteArray,
    private var sendCounter: Long = 0,
    private var recvCounter: Long = 0,
) : Closeable {
    private val lock = Any()

    @Volatile
    private var closed = false

    init {
        require(sendKey.size == KEY_LEN) { "bad send key" }
        require(recvKey.size == KEY_LEN) { "bad receive key" }
        require(sendKey !== recvKey) { "directional keys must be distinct arrays" }
    }

    /** Encrypts one frame and returns the complete wire frame (`header || ciphertext || tag`). */
    fun sealFrame(frame: Frame): ByteArray {
        if (frame.payload.size > ProtocolCodec.MAX_PAYLOAD) throw ProtocolException("payload too large")
        return sealFrameParts(frame.kind, frame.streamId, listOf(frame.payload), frame.flags)
    }

    /** Like [sealFrame] but encrypts payload parts without joining them first. */
    fun sealFrameParts(
        kind: FrameKind,
        streamId: Long,
        parts: List<ByteArray>,
        flags: Int = 0,
    ): ByteArray {
        val plaintextLen = parts.sumOf { it.size.toLong() }
        if (plaintextLen > ProtocolCodec.MAX_PAYLOAD) throw ProtocolException("payload too large")
        val wireLen = plaintextLen.toInt() + TAG_LEN
        val header = ProtocolCodec.headerBytes(flags or FLAG_ENCRYPTED, kind, streamId, wireLen)
        return header + sealParts(header, parts)
    }

    /** Encrypts `plaintext` with `header` as AAD; returns `ciphertext || tag`. */
    fun seal(header: ByteArray, plaintext: ByteArray): ByteArray = sealParts(header, listOf(plaintext))

    /** Encrypts the concatenation of `parts` with `header` as AAD. */
    fun sealParts(header: ByteArray, parts: List<ByteArray>): ByteArray = synchronized(lock) {
        requireOpen()
        requireHeader(header)
        if (sendCounter == LAST_COUNTER) throw ProtocolException("AEAD nonce counter exhausted")
        val cipher = newCipher(Cipher.ENCRYPT_MODE, sendKey, nonceFor(sendCounter))
        cipher.updateAAD(header)
        val total = parts.sumOf { it.size }
        val out = ByteArrayOutputStream(total + TAG_LEN)
        for (part in parts) {
            val chunk = cipher.update(part)
            if (chunk != null) out.write(chunk)
        }
        out.write(cipher.doFinal())
        sendCounter += 1
        out.toByteArray()
    }

    /** Authenticates and decrypts `ciphertext` with `header` as AAD. */
    fun open(header: ByteArray, ciphertext: ByteArray): ByteArray = synchronized(lock) {
        requireOpen()
        requireHeader(header)
        if (ciphertext.size < TAG_LEN) throw ProtocolException("truncated AEAD payload")
        if (recvCounter == LAST_COUNTER) throw ProtocolException("AEAD nonce counter exhausted")
        val cipher = newCipher(Cipher.DECRYPT_MODE, recvKey, nonceFor(recvCounter))
        cipher.updateAAD(header)
        val plaintext = try {
            cipher.doFinal(ciphertext)
        } catch (_: AEADBadTagException) {
            throw ProtocolException("frame authentication failed")
        } catch (_: GeneralSecurityException) {
            throw ProtocolException("AEAD failure")
        }
        recvCounter += 1
        plaintext
    }

    /** Parses a post-auth wire header and opens the matching payload. */
    fun openFrame(header: ByteArray, wirePayload: ByteArray): Frame {
        if (header.size != ProtocolCodec.HEADER_LEN) throw ProtocolException("bad header")
        val buf = ByteBuffer.wrap(header).order(ByteOrder.LITTLE_ENDIAN)
        val magic = buf.short.toInt() and 0xFFFF
        if (magic != ProtocolCodec.MAGIC) throw ProtocolException("bad magic 0x%04x".format(magic))
        val flags = buf.get().toInt() and 0xFF
        val kind = FrameKind.fromCode(buf.get().toInt() and 0xFF)
        val streamId = buf.int.toLong() and 0xFFFFFFFFL
        val len = buf.int
        if (flags and FLAG_ENCRYPTED == 0) {
            throw ProtocolException("post-auth frame is missing FLAG_ENCRYPTED")
        }
        if (len < TAG_LEN) throw ProtocolException("truncated AEAD payload")
        if (len != wirePayload.size) throw ProtocolException("payload length mismatch")
        val plaintext = open(header, wirePayload)
        // The encryption bit is a wire concern; callers see application flags only.
        return Frame(kind, streamId, plaintext, flags and FLAG_ENCRYPTED.inv())
    }

    override fun close() {
        synchronized(lock) {
            if (closed) return
            closed = true
            Arrays.fill(sendKey, 0)
            Arrays.fill(recvKey, 0)
            sendCounter = 0
            recvCounter = 0
        }
    }

    private fun requireOpen() {
        if (closed) throw ProtocolException("AEAD session closed")
    }

    private fun requireHeader(header: ByteArray) {
        if (header.size != ProtocolCodec.HEADER_LEN) throw ProtocolException("header must be 12 bytes")
    }

    companion object {
        const val KEY_LEN = 32
        const val NONCE_LEN = 12
        const val TAG_LEN = 16
        const val FLAG_ENCRYPTED = 0x02

        private const val INFO_C2S = "conduit-v3-aead-c2s"
        private const val INFO_S2C = "conduit-v3-aead-s2c"

        /** `u64::MAX` as a signed Long; the guard stops before using it. */
        private const val LAST_COUNTER = -1L

        fun derive(
            secret: ByteArray,
            ecdhShared: ByteArray,
            clientNonce: ByteArray,
            serverNonce: ByteArray,
            role: AeadRole,
        ): AeadSession {
            val (c2s, s2c) = deriveDirectionalKeys(secret, ecdhShared, clientNonce, serverNonce)
            return when (role) {
                AeadRole.CLIENT -> AeadSession(c2s, s2c)
                AeadRole.SERVER -> AeadSession(s2c, c2s)
            }
        }

        /** Returns `(c2s, s2c)`; the cross-language golden vector asserts these bytes. */
        fun deriveDirectionalKeys(
            secret: ByteArray,
            ecdhShared: ByteArray,
            clientNonce: ByteArray,
            serverNonce: ByteArray,
        ): Pair<ByteArray, ByteArray> {
            require(secret.isNotEmpty()) { "empty session secret" }
            require(ecdhShared.size == EcdhP256.SHARED_SECRET_LEN) { "bad ECDH shared secret" }
            require(clientNonce.size == Auth.NONCE_LEN) { "bad client nonce" }
            require(serverNonce.size == Auth.NONCE_LEN) { "bad server nonce" }
            val salt = clientNonce + serverNonce
            val ikm = secret + ecdhShared
            val prk = hkdfExtract(salt, ikm)
            Arrays.fill(ikm, 0)
            Arrays.fill(salt, 0)
            return try {
                val c2s = hkdfExpand(prk, INFO_C2S.toByteArray(StandardCharsets.US_ASCII), KEY_LEN)
                val s2c = hkdfExpand(prk, INFO_S2C.toByteArray(StandardCharsets.US_ASCII), KEY_LEN)
                c2s to s2c
            } finally {
                Arrays.fill(prk, 0)
            }
        }

        /** RFC 5869 `HKDF-Extract` with HMAC-SHA256. */
        internal fun hkdfExtract(salt: ByteArray, ikm: ByteArray): ByteArray {
            val mac = Mac.getInstance("HmacSHA256")
            mac.init(SecretKeySpec(salt, "HmacSHA256"))
            return mac.doFinal(ikm)
        }

        /** RFC 5869 `HKDF-Expand` with HMAC-SHA256. */
        internal fun hkdfExpand(prk: ByteArray, info: ByteArray, length: Int): ByteArray {
            if (length <= 0 || length > 255 * 32) throw ProtocolException("bad HKDF length")
            val out = ByteArray(length)
            var block = ByteArray(0)
            var pos = 0
            var counter = 1
            while (pos < length) {
                val mac = Mac.getInstance("HmacSHA256")
                mac.init(SecretKeySpec(prk, "HmacSHA256"))
                mac.update(block)
                mac.update(info)
                mac.update(counter.toByte())
                val next = mac.doFinal()
                Arrays.fill(block, 0)
                block = next
                val n = minOf(block.size, length - pos)
                System.arraycopy(block, 0, out, pos, n)
                pos += n
                counter += 1
            }
            Arrays.fill(block, 0)
            return out
        }

        private fun nonceFor(counter: Long): ByteArray =
            ByteBuffer.allocate(NONCE_LEN)
                .order(ByteOrder.LITTLE_ENDIAN)
                .putInt(0)
                .putLong(counter)
                .array()

        private fun newCipher(mode: Int, key: ByteArray, nonce: ByteArray): Cipher {
            val cipher = Cipher.getInstance("ChaCha20-Poly1305")
            cipher.init(mode, SecretKeySpec(key, "ChaCha20"), IvParameterSpec(nonce))
            return cipher
        }
    }
}

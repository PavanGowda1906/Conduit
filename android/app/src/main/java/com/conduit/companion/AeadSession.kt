package com.conduit.companion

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
    // R-59: the send and receive directions share no state, so each has its own lock; a large
    // inbound chunk being opened no longer blocks sealing a PONG or a push.
    private val sendLock = Any()
    private val recvLock = Any()

    // Task 14: one Cipher and one key spec per direction, re-initialized with each frame's nonce
    // instead of a new Cipher (and a new key copy) per frame. Guarded by the direction's lock.
    // SecretKeySpec keeps its own key copy and cannot be wiped (destroy() is unsupported), so
    // close() drops the only reference to it along with the ciphers.
    private var sendSpec: SecretKeySpec? = SecretKeySpec(sendKey, "ChaCha20")
    private var recvSpec: SecretKeySpec? = SecretKeySpec(recvKey, "ChaCha20")
    private var sendCipher: Cipher? = null
    private var recvCipher: Cipher? = null
    private val sendNonce = ByteArray(NONCE_LEN)
    private val recvNonce = ByteArray(NONCE_LEN)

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

    /**
     * Like [sealFrame] but encrypts payload parts without joining them first. The header,
     * ciphertext and tag are written into one array of the final wire size (one allocation per
     * frame, where the provider allows it).
     */
    fun sealFrameParts(
        kind: FrameKind,
        streamId: Long,
        parts: List<ByteArray>,
        flags: Int = 0,
    ): ByteArray {
        val plaintextLen = parts.sumOf { it.size.toLong() }
        if (plaintextLen > ProtocolCodec.MAX_PAYLOAD) throw ProtocolException("payload too large")
        val wireLen = plaintextLen.toInt() + TAG_LEN
        val out = ByteArray(ProtocolCodec.HEADER_LEN + wireLen)
        ProtocolCodec.writeHeader(out, flags or FLAG_ENCRYPTED, kind, streamId, wireLen)
        sealInto(out, ProtocolCodec.HEADER_LEN, parts)
        return out
    }

    /** Encrypts `plaintext` with `header` as AAD; returns `ciphertext || tag`. */
    fun seal(header: ByteArray, plaintext: ByteArray): ByteArray = sealParts(header, listOf(plaintext))

    /** Encrypts the concatenation of `parts` with `header` as AAD. */
    fun sealParts(header: ByteArray, parts: List<ByteArray>): ByteArray {
        requireHeader(header)
        val buf = ByteArray(ProtocolCodec.HEADER_LEN + parts.sumOf { it.size } + TAG_LEN)
        System.arraycopy(header, 0, buf, 0, ProtocolCodec.HEADER_LEN)
        sealInto(buf, ProtocolCodec.HEADER_LEN, parts)
        return buf.copyOfRange(ProtocolCodec.HEADER_LEN, buf.size)
    }

    /**
     * Encrypts `parts` into `out[offset ..]`, using `out[offset - 12 until offset]` as the header
     * AAD. `out` must hold exactly `offset + sum(parts) + TAG_LEN` bytes.
     */
    private fun sealInto(out: ByteArray, offset: Int, parts: List<ByteArray>) = synchronized(sendLock) {
        requireOpen()
        if (sendCounter == LAST_COUNTER) throw ProtocolException("AEAD nonce counter exhausted")
        val cipher = sendCipher ?: ChaChaPoly.cipher().also { sendCipher = it }
        try {
            cipher.init(Cipher.ENCRYPT_MODE, sendSpec ?: throw ProtocolException("AEAD session closed"), IvParameterSpec(nonceInto(sendNonce, sendCounter)))
            cipher.updateAAD(out, offset - ProtocolCodec.HEADER_LEN, ProtocolCodec.HEADER_LEN)
            var pos = offset
            for (part in parts) {
                if (part.isNotEmpty()) pos += cipher.update(part, 0, part.size, out, pos)
            }
            pos += cipher.doFinal(out, pos)
            if (pos != out.size) throw ProtocolException("AEAD output length mismatch")
        } catch (e: GeneralSecurityException) {
            sendCipher = null // some providers refuse re-init with the same nonce; start fresh
            throw ProtocolException("AEAD failure")
        }
        sendCounter += 1
    }

    /** Authenticates and decrypts `ciphertext` with `header` as AAD. */
    fun open(header: ByteArray, ciphertext: ByteArray): ByteArray = synchronized(recvLock) {
        requireOpen()
        requireHeader(header)
        if (ciphertext.size < TAG_LEN) throw ProtocolException("truncated AEAD payload")
        if (recvCounter == LAST_COUNTER) throw ProtocolException("AEAD nonce counter exhausted")
        val cipher = recvCipher ?: ChaChaPoly.cipher().also { recvCipher = it }
        val plaintext = try {
            cipher.init(Cipher.DECRYPT_MODE, recvSpec ?: throw ProtocolException("AEAD session closed"), IvParameterSpec(nonceInto(recvNonce, recvCounter)))
            cipher.updateAAD(header)
            cipher.doFinal(ciphertext)
        } catch (e: GeneralSecurityException) {
            // The counter does not advance, and some providers (the JDK's) refuse to re-init with
            // the nonce just used, so the next attempt gets a fresh Cipher.
            recvCipher = null
            if (e is AEADBadTagException) throw ProtocolException("frame authentication failed")
            throw ProtocolException("AEAD failure")
        }
        recvCounter += 1
        plaintext
    }

    /** Parses a post-auth wire header and opens the matching payload. */
    fun openFrame(header: ByteArray, wirePayload: ByteArray): Frame =
        openParsed(ProtocolCodec.parseHead(header), wirePayload)

    /** Opens [wirePayload] under a header [ProtocolCodec.parseHead] already parsed (R-67). */
    internal fun openParsed(h: ProtocolCodec.Head, wirePayload: ByteArray): Frame {
        if (h.flags and FLAG_ENCRYPTED == 0) {
            throw ProtocolException("post-auth frame is missing FLAG_ENCRYPTED")
        }
        if (h.len < TAG_LEN) throw ProtocolException("truncated AEAD payload")
        if (h.len != wirePayload.size) throw ProtocolException("payload length mismatch")
        val plaintext = open(h.raw, wirePayload)
        // The encryption bit is a wire concern; callers see application flags only.
        return Frame(h.kind, h.streamId, plaintext, h.flags and FLAG_ENCRYPTED.inv())
    }

    /** Zeroes both keys; takes the send lock, then the receive lock (fixed order). */
    override fun close() {
        synchronized(sendLock) {
            synchronized(recvLock) {
                if (closed) return
                closed = true
                Arrays.fill(sendKey, 0)
                Arrays.fill(recvKey, 0)
                sendSpec = null
                recvSpec = null
                sendCipher = null
                recvCipher = null
                sendCounter = 0
                recvCounter = 0
            }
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

        /** Writes `[0, 0, 0, 0] || counter.to_le_bytes()` into `nonce` (reused per direction). */
        private fun nonceInto(nonce: ByteArray, counter: Long): ByteArray {
            ByteBuffer.wrap(nonce).order(ByteOrder.LITTLE_ENDIAN).putInt(0, 0).putLong(4, counter)
            return nonce
        }
    }
}

/** ChaCha20-Poly1305 by the name this Android knows: 9 has only the long one, later ones and the JVM know the short one. */
internal object ChaChaPoly {
    private val name: String by lazy { nameKnownBy { Cipher.getInstance(it) } }

    fun cipher(): Cipher = Cipher.getInstance(name)

    fun nameKnownBy(ask: (String) -> Unit): String = try {
        ask(SHORT)
        SHORT
    } catch (_: GeneralSecurityException) {
        LONG
    }

    private const val SHORT = "ChaCha20-Poly1305"
    private const val LONG = "ChaCha20/Poly1305/NoPadding"
}

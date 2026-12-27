package com.conduit.companion

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.charset.StandardCharsets
import java.security.GeneralSecurityException
import java.security.KeyStore
import java.util.Arrays
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** Abstracts the hardware-backed AEAD wrapper so [SecureKeyStore] is pure-JVM unit-testable. */
interface KeystoreAead {
    fun encrypt(plaintext: ByteArray): ByteArray
    fun decrypt(blob: ByteArray): ByteArray
    fun deleteKey()
}

/**
 * Direct Android Keystore `AES/GCM/NoPadding` wrapper (no `EncryptedSharedPreferences`).
 * Enforces Keystore-generated randomized 12-byte IVs and 128-bit GCM tags.
 */
class AndroidKeystoreAead(private val alias: String = DEFAULT_KEY_ALIAS) : KeystoreAead {
    private fun getOrCreateKey(): SecretKey {
        val ks = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        val existing = ks.getKey(alias, null) as? SecretKey
        if (existing != null) return existing
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, ANDROID_KEYSTORE)
        val spec = KeyGenParameterSpec.Builder(
            alias,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .setRandomizedEncryptionRequired(true)
            .build()
        generator.init(spec)
        return generator.generateKey()
    }

    override fun encrypt(plaintext: ByteArray): ByteArray {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, getOrCreateKey())
        val iv = cipher.iv
        if (iv == null || iv.isEmpty() || iv.size > 255) {
            throw GeneralSecurityException("unexpected Keystore GCM IV")
        }
        val ciphertext = cipher.doFinal(plaintext)
        val out = ByteArray(2 + iv.size + ciphertext.size)
        out[0] = BLOB_VERSION.toByte()
        out[1] = iv.size.toByte()
        System.arraycopy(iv, 0, out, 2, iv.size)
        System.arraycopy(ciphertext, 0, out, 2 + iv.size, ciphertext.size)
        return out
    }

    override fun decrypt(blob: ByteArray): ByteArray {
        if (blob.size < 4) throw GeneralSecurityException("truncated keystore blob")
        val version = blob[0].toInt() and 0xFF
        if (version != BLOB_VERSION) throw GeneralSecurityException("unsupported keystore blob $version")
        val ivLen = blob[1].toInt() and 0xFF
        if (ivLen == 0 || blob.size < 2 + ivLen + 16) {
            throw GeneralSecurityException("invalid keystore IV length")
        }
        val ks = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        val key = ks.getKey(alias, null) as? SecretKey
            ?: throw GeneralSecurityException("keystore key missing")
        val iv = blob.copyOfRange(2, 2 + ivLen)
        val ciphertext = blob.copyOfRange(2 + ivLen, blob.size)
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(GCM_TAG_BITS, iv))
        return cipher.doFinal(ciphertext)
    }

    override fun deleteKey() {
        runCatching {
            val ks = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
            if (ks.containsAlias(alias)) ks.deleteEntry(alias)
        }
    }

    companion object {
        const val DEFAULT_KEY_ALIAS = "conduit_v3_session_master"
        private const val ANDROID_KEYSTORE = "AndroidKeyStore"
        private const val TRANSFORMATION = "AES/GCM/NoPadding"
        private const val BLOB_VERSION = 1
        private const val GCM_TAG_BITS = 128
    }
}

class StoredCredentials(
    val sessionKey: ByteArray,
    val peerId: String,
    val deviceName: String?,
) {
    fun wipe() {
        Arrays.fill(sessionKey, 0)
    }

    override fun toString(): String =
        "StoredCredentials(sessionKey=<redacted>, peerId=$peerId, deviceName=$deviceName)"
}

/**
 * Hardware-backed credential store for `(session_key, peer_id, device_name)`.
 * Encrypts via Android Keystore (`AES/GCM/NoPadding`), stores the sealed blob in `0600`
 * app-private storage, cleanly migrates legacy plaintext `session.key`, and supports [wipe] for
 * immediate Unpair/Revoke.
 */
class SecureKeyStore(
    private val dir: File,
    private val aead: KeystoreAead = AndroidKeystoreAead(),
) {
    /**
     * Process-wide (R-51): callers create a new instance per use, so a per-instance lock would
     * exclude nothing between a pairing thread's save() and an unpair's wipe().
     */
    private val lock: Any get() = LOCK
    private val encFile = File(dir, ENCRYPTED_FILE_NAME)
    private val legacyFile = File(dir, LEGACY_FILE_NAME)

    /** A pairing is on disk (no Keystore decrypt; safe for boot-time checks). */
    fun hasStoredCredentials(): Boolean = synchronized(lock) { encFile.isFile || legacyFile.isFile }

    fun load(): StoredCredentials? = synchronized(lock) {
        if (encFile.isFile) {
            val creds = try {
                val blob = encFile.readBytes()
                val plaintext = aead.decrypt(blob)
                try {
                    decodePayload(plaintext)
                } finally {
                    Arrays.fill(plaintext, 0)
                }
            } catch (_: GeneralSecurityException) {
                null
            } catch (_: IOException) {
                null
            } catch (_: RuntimeException) {
                // Keystore failures can also surface unchecked (ProviderException, a busy
                // keystore2): report "unreadable" so the listener retries instead of dying.
                null
            }
            if (creds != null) {
                if (legacyFile.exists()) scrubAndDelete(legacyFile)
                return@synchronized creds
            }
        }

        if (legacyFile.isFile && legacyFile.length() in Auth.MIN_SECRET_LEN.toLong()..4096L) {
            val legacyKey = legacyFile.readBytes()
            return@synchronized try {
                if (legacyKey.size < Auth.MIN_SECRET_LEN) return@synchronized null
                saveInternal(legacyKey, LEGACY_PEER_ID, null)
                scrubAndDelete(legacyFile)
                StoredCredentials(legacyKey.copyOf(), LEGACY_PEER_ID, null)
            } finally {
                Arrays.fill(legacyKey, 0)
            }
        }
        null
    }

    fun save(sessionKey: ByteArray, peerId: String, deviceName: String? = null) = synchronized(lock) {
        saveInternal(sessionKey, peerId, deviceName)
        if (legacyFile.exists()) scrubAndDelete(legacyFile)
    }

    fun wipe() = synchronized(lock) {
        scrubAndDelete(encFile)
        scrubAndDelete(File(dir, "$ENCRYPTED_FILE_NAME.tmp"))
        scrubAndDelete(legacyFile)
        aead.deleteKey()
    }

    private fun saveInternal(sessionKey: ByteArray, peerId: String, deviceName: String?) {
        require(sessionKey.size >= Auth.MIN_SECRET_LEN) { "session key too short" }
        require(peerId.isNotEmpty()) { "peerId required" }
        dir.mkdirs()
        val plaintext = encodePayload(sessionKey, peerId, deviceName)
        val blob = try {
            aead.encrypt(plaintext)
        } finally {
            Arrays.fill(plaintext, 0)
        }
        val tmp = File(dir, "$ENCRYPTED_FILE_NAME.tmp")
        tmp.writeBytes(blob)
        setPrivatePermissions(tmp)
        if (!tmp.renameTo(encFile)) {
            encFile.writeBytes(blob)
            setPrivatePermissions(encFile)
            scrubAndDelete(tmp)
        }
    }

    private fun scrubAndDelete(file: File) {
        if (!file.exists()) return
        runCatching {
            val len = file.length().toInt().coerceIn(0, 65536)
            if (len > 0) file.writeBytes(ByteArray(len))
        }
        file.delete()
    }

    private fun setPrivatePermissions(file: File) {
        file.setReadable(false, false)
        file.setReadable(true, true)
        file.setWritable(false, false)
        file.setWritable(true, true)
    }

    companion object {
        const val ENCRYPTED_FILE_NAME = "session.key.enc"
        const val LEGACY_FILE_NAME = "session.key"
        const val LEGACY_PEER_ID = "legacy-usb"
        private val LOCK = Any()
        private const val PAYLOAD_MAGIC = 0x434E4454 // "CNDT"
        private const val PAYLOAD_VERSION = 1

        private fun encodePayload(sessionKey: ByteArray, peerId: String, deviceName: String?): ByteArray {
            val peerBytes = peerId.toByteArray(StandardCharsets.UTF_8)
            val nameBytes = (deviceName ?: "").toByteArray(StandardCharsets.UTF_8)
            val out = ByteArrayOutputStream(12 + sessionKey.size + peerBytes.size + nameBytes.size)
            val hdr = ByteBuffer.allocate(7).order(ByteOrder.LITTLE_ENDIAN)
            hdr.putInt(PAYLOAD_MAGIC)
            hdr.put(PAYLOAD_VERSION.toByte())
            hdr.putShort(sessionKey.size.toShort())
            out.write(hdr.array())
            out.write(sessionKey)
            writeU16Bytes(out, peerBytes)
            writeU16Bytes(out, nameBytes)
            return out.toByteArray()
        }

        private fun writeU16Bytes(out: ByteArrayOutputStream, data: ByteArray) {
            val b = ByteBuffer.allocate(2).order(ByteOrder.LITTLE_ENDIAN).putShort(data.size.toShort()).array()
            out.write(b)
            out.write(data)
        }

        private fun decodePayload(plaintext: ByteArray): StoredCredentials {
            if (plaintext.size < 9) throw GeneralSecurityException("truncated credential payload")
            val buf = ByteBuffer.wrap(plaintext).order(ByteOrder.LITTLE_ENDIAN)
            if (buf.int != PAYLOAD_MAGIC) throw GeneralSecurityException("bad credential magic")
            if (buf.get().toInt() != PAYLOAD_VERSION) throw GeneralSecurityException("bad credential version")
            val keyLen = buf.short.toInt() and 0xFFFF
            if (keyLen < Auth.MIN_SECRET_LEN || buf.remaining() < keyLen + 4) {
                throw GeneralSecurityException("bad key length")
            }
            val key = ByteArray(keyLen)
            buf.get(key)
            val peerId = readU16String(buf)
            val deviceName = readU16String(buf).ifEmpty { null }
            if (buf.hasRemaining() || peerId.isEmpty()) {
                Arrays.fill(key, 0)
                throw GeneralSecurityException("malformed credential payload")
            }
            return StoredCredentials(key, peerId, deviceName)
        }

        private fun readU16String(buf: ByteBuffer): String {
            if (buf.remaining() < 2) throw GeneralSecurityException("truncated string")
            val len = buf.short.toInt() and 0xFFFF
            if (len > buf.remaining()) throw GeneralSecurityException("string out of bounds")
            val bytes = ByteArray(len)
            buf.get(bytes)
            return String(bytes, StandardCharsets.UTF_8)
        }
    }
}

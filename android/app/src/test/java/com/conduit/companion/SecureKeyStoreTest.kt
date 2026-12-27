package com.conduit.companion

import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import java.io.File
import java.nio.file.Files
import java.security.GeneralSecurityException
import java.security.SecureRandom
import java.util.Arrays
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

class SecureKeyStoreTest {
    private class JvmAesGcmAead : KeystoreAead {
        private val random = SecureRandom()
        var key: SecretKey? = generate()
        var deleteCount = 0

        private fun generate(): SecretKey =
            KeyGenerator.getInstance("AES").apply { init(256) }.generateKey()

        override fun encrypt(plaintext: ByteArray): ByteArray {
            val activeKey = key ?: generate().also { key = it }
            val iv = ByteArray(12).also(random::nextBytes)
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.ENCRYPT_MODE, activeKey, GCMParameterSpec(128, iv))
            val ct = cipher.doFinal(plaintext)
            return byteArrayOf(1, iv.size.toByte()) + iv + ct
        }

        override fun decrypt(blob: ByteArray): ByteArray {
            val activeKey = key ?: throw GeneralSecurityException("key wiped")
            if (blob.size < 18) throw GeneralSecurityException("truncated")
            val ivLen = blob[1].toInt() and 0xFF
            val iv = blob.copyOfRange(2, 2 + ivLen)
            val ct = blob.copyOfRange(2 + ivLen, blob.size)
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.DECRYPT_MODE, activeKey, GCMParameterSpec(128, iv))
            return cipher.doFinal(ct)
        }

        override fun deleteKey() {
            deleteCount += 1
            key = null
        }
    }

    private lateinit var dir: File
    private lateinit var aead: JvmAesGcmAead
    private lateinit var store: SecureKeyStore

    @Before
    fun setUp() {
        dir = Files.createTempDirectory("securekeystore").toFile()
        aead = JvmAesGcmAead()
        store = SecureKeyStore(dir, aead)
    }

    @After
    fun tearDown() {
        dir.deleteRecursively()
    }

    /** A keystore failure thrown unchecked reads as "unreadable", never as a crash. */
    @Test
    fun uncheckedKeystoreFailureLoadsAsNullButStaysPaired() {
        store.save(ByteArray(32) { 7 }, "0123456789abcdef0123456789abcdef", "MacBook Pro")
        val failing = object : KeystoreAead {
            override fun encrypt(plaintext: ByteArray): ByteArray = aead.encrypt(plaintext)
            override fun decrypt(blob: ByteArray): ByteArray = throw java.security.ProviderException("keystore busy")
            override fun deleteKey() = Unit
        }
        val flaky = SecureKeyStore(dir, failing)
        assertNull(flaky.load())
        assertTrue(flaky.hasStoredCredentials())
        // Once the keystore answers again, the same files load.
        assertNotNull(store.load())
    }

    /** BootReceiver: "is paired" is a file check, with no Keystore decrypt. */
    @Test
    fun hasStoredCredentialsFollowsSaveAndWipe() {
        assertFalse(store.hasStoredCredentials())
        store.save(ByteArray(32) { 7 }, "0123456789abcdef0123456789abcdef", "MacBook Pro")
        assertTrue(store.hasStoredCredentials())
        store.wipe()
        assertFalse(store.hasStoredCredentials())
    }

    @Test
    fun saveAndLoadRoundTrip() {
        assertNull(store.load())
        val key = ByteArray(32) { (it + 1).toByte() }
        store.save(key, "0123456789abcdef0123456789abcdef", "MacBook Pro")

        val encFile = File(dir, SecureKeyStore.ENCRYPTED_FILE_NAME)
        assertTrue(encFile.isFile)
        // Raw secret must never appear unencrypted on disk.
        assertFalse(encFile.readBytes().toList().windowed(key.size).any { it == key.toList() })

        val loaded = store.load()
        assertNotNull(loaded)
        assertArrayEquals(key, loaded!!.sessionKey)
        assertEquals("0123456789abcdef0123456789abcdef", loaded.peerId)
        assertEquals("MacBook Pro", loaded.deviceName)
        assertTrue(loaded.toString().contains("<redacted>"))
        loaded.wipe()
        assertTrue(loaded.sessionKey.all { it == 0.toByte() })
    }

    @Test
    fun migratesLegacyPlaintextSessionKeyAndDeletesIt() {
        val legacyKey = ByteArray(32) { 0x55 }
        val legacyFile = File(dir, SecureKeyStore.LEGACY_FILE_NAME)
        legacyFile.writeBytes(legacyKey)

        val migrated = store.load()
        assertNotNull(migrated)
        assertArrayEquals(legacyKey, migrated!!.sessionKey)
        assertEquals(SecureKeyStore.LEGACY_PEER_ID, migrated.peerId)
        assertNull(migrated.deviceName)
        migrated.wipe()

        assertFalse("legacy plaintext key must be removed", legacyFile.exists())
        assertTrue(File(dir, SecureKeyStore.ENCRYPTED_FILE_NAME).isFile)

        // Second load reads from encrypted store.
        val again = store.load()
        assertNotNull(again)
        assertArrayEquals(legacyKey, again!!.sessionKey)
        again.wipe()
    }

    @Test
    fun tamperedBlobFailsClosed() {
        val key = ByteArray(32) { 0x33 }
        store.save(key, "peer123", null)
        val encFile = File(dir, SecureKeyStore.ENCRYPTED_FILE_NAME)
        val bytes = encFile.readBytes()
        bytes[bytes.size - 1] = (bytes[bytes.size - 1].toInt() xor 0x01).toByte()
        encFile.writeBytes(bytes)

        assertNull(store.load())
    }

    @Test
    fun wipeDeletesFilesAndKey() {
        val key = ByteArray(32) { 0x77 }
        store.save(key, "peer123", "Mac")
        val legacyFile = File(dir, SecureKeyStore.LEGACY_FILE_NAME)
        legacyFile.writeBytes(key)

        store.wipe()

        assertFalse(File(dir, SecureKeyStore.ENCRYPTED_FILE_NAME).exists())
        assertFalse(legacyFile.exists())
        assertNull(aead.key)
        assertEquals(1, aead.deleteCount)
        assertNull(store.load())
        Arrays.fill(key, 0)
    }
    /** R-51: the lock is process-wide, so a wipe() on another instance waits for a save() in progress. */
    @Test
    fun saveAndWipeOnSeparateInstancesSerialize() {
        val inEncrypt = java.util.concurrent.CountDownLatch(1)
        val release = java.util.concurrent.CountDownLatch(1)
        val blocking = object : KeystoreAead {
            override fun encrypt(plaintext: ByteArray): ByteArray {
                inEncrypt.countDown()
                release.await(5, java.util.concurrent.TimeUnit.SECONDS)
                return aead.encrypt(plaintext)
            }
            override fun decrypt(blob: ByteArray): ByteArray = aead.decrypt(blob)
            override fun deleteKey() = aead.deleteKey()
        }
        val saver = SecureKeyStore(dir, blocking)
        val wiper = SecureKeyStore(dir, aead)
        val key = ByteArray(32) { 0x42 }
        val saveThread = Thread { saver.save(key, "peer-a", null) }.apply { start() }
        assertTrue(inEncrypt.await(5, java.util.concurrent.TimeUnit.SECONDS))

        val wipeDone = java.util.concurrent.CountDownLatch(1)
        Thread { wiper.wipe(); wipeDone.countDown() }.apply { start() }
        // While save() holds the lock inside encrypt, the other instance's wipe() must not run.
        assertFalse(wipeDone.await(300, java.util.concurrent.TimeUnit.MILLISECONDS))
        assertEquals(0, aead.deleteCount)

        release.countDown()
        saveThread.join(5_000)
        assertTrue(wipeDone.await(5, java.util.concurrent.TimeUnit.SECONDS))
        // Wipe ran after the save finished: nothing half-written or undecryptable is left behind.
        assertFalse(File(dir, SecureKeyStore.ENCRYPTED_FILE_NAME).exists())
        assertFalse(File(dir, "${SecureKeyStore.ENCRYPTED_FILE_NAME}.tmp").exists())
        assertNull(wiper.load())
        Arrays.fill(key, 0)
    }
}

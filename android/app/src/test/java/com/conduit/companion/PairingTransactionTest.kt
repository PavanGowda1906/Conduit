package com.conduit.companion

import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import java.io.File
import java.nio.file.Files

/** F-01: a declined or failed replace leaves the stored pairing byte-identical. F-10: code-pairing order. */
class PairingTransactionTest {
    /** Reversible stand-in for the Keystore AEAD; enough to check what is on disk. */
    private class XorAead : KeystoreAead {
        override fun encrypt(plaintext: ByteArray) = byteArrayOf(1) + plaintext.map { (it.toInt() xor 0x5A).toByte() }
        override fun decrypt(blob: ByteArray) = blob.copyOfRange(1, blob.size).map { (it.toInt() xor 0x5A).toByte() }.toByteArray()
        override fun deleteKey() = Unit
    }

    private lateinit var dir: File
    private lateinit var store: SecureKeyStore
    private val oldKey = ByteArray(32) { 0x11 }
    private val newKey = ByteArray(32) { 0x22 }

    private fun encFile() = File(dir, SecureKeyStore.ENCRYPTED_FILE_NAME)
    private fun hasStored() = store.load()?.also { it.wipe() } != null

    @Before
    fun setUp() {
        dir = Files.createTempDirectory("pairing-tx").toFile()
        store = SecureKeyStore(dir, XorAead())
    }

    @After
    fun tearDown() {
        dir.deleteRecursively()
    }

    @Test
    fun firstPairingProceedsWithoutConfirmation() {
        var contacted = false
        val result = PairingReplacePolicy.pairIfAllowed(::hasStored, confirmed = false) {
            contacted = true
            store.save(newKey, "mac-new")
            "ok"
        }
        assertEquals("ok", result)
        assertTrue(contacted)
        assertArrayEquals(newKey, store.load()!!.sessionKey)
    }

    @Test
    fun unconfirmedReplaceTouchesNeitherTheMacNorTheStore() {
        store.save(oldKey, "mac-old")
        val before = encFile().readBytes()
        var contacted = false
        val result = PairingReplacePolicy.pairIfAllowed(::hasStored, confirmed = false) {
            contacted = true
            store.save(newKey, "mac-new")
            "ok"
        }
        assertNull(result)
        assertFalse("the Mac must not be contacted before the user confirms", contacted)
        assertArrayEquals(before, encFile().readBytes())
    }

    @Test
    fun confirmedReplaceThatFailsLeavesTheOldPairing() {
        store.save(oldKey, "mac-old")
        val before = encFile().readBytes()
        val failure = runCatching {
            PairingReplacePolicy.pairIfAllowed(::hasStored, confirmed = true) {
                // PairingClient.pair failed before anything was saved.
                throw java.io.IOException("Mac rejected the code")
            }
        }
        assertTrue(failure.isFailure)
        assertArrayEquals(before, encFile().readBytes())
        assertEquals("mac-old", store.load()!!.peerId)
    }

    @Test
    fun confirmedReplaceSavesTheNewKey() {
        store.save(oldKey, "mac-old")
        val result = PairingReplacePolicy.pairIfAllowed(::hasStored, confirmed = true) {
            store.save(newKey, "mac-new")
            "ok"
        }
        assertEquals("ok", result)
        assertEquals("mac-new", store.load()!!.peerId)
    }

    @Test
    fun codePairingSavesThenRevokesThenReloads() {
        val order = mutableListOf<String>()
        PairingSessionManager.persistCodePairing(
            save = { order += "save" },
            revoke = { order += "revoke" },
            reload = { order += "reload" },
        )
        assertEquals(listOf("save", "revoke", "reload"), order)
    }

    @Test
    fun refusedServiceStartDoesNotFailASavedCodePairing() {
        val order = mutableListOf<String>()
        PairingSessionManager.persistCodePairing(
            save = { order += "save" },
            revoke = { order += "revoke" },
            // startForegroundService from the background.
            reload = { throw IllegalStateException("not allowed") },
        )
        assertEquals(listOf("save", "revoke"), order)
    }
}

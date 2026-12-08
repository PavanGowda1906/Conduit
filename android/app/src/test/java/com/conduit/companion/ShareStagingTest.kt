package com.conduit.companion

import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import java.io.File
import java.nio.file.Files

class ShareStagingTest {
    private lateinit var root: File
    private var now = 1_000L
    private lateinit var staging: ShareStaging

    @Before
    fun setUp() {
        root = Files.createTempDirectory("share-staging").toFile()
        staging = ShareStaging(root, clock = { now }, wallClock = { now })
    }

    @After
    fun tearDown() {
        root.deleteRecursively()
    }

    private fun stage(id: Long, content: ByteArray): StagedFile {
        val f = staging.slotFile(id, 0)
        f.writeBytes(content)
        return StagedFile(SharedFileMeta("a.bin", "application/octet-stream", content.size.toLong()), f)
    }

    @Test
    fun readsInChunksAndReturnsEmptyAtEof() {
        val id = staging.newShareId()
        assertNotEquals(0L, id)
        val data = ByteArray(20) { it.toByte() }
        staging.register(id, listOf(stage(id, data)))
        val a = staging.read(id, 0, 0, 12)
        val b = staging.read(id, 0, 12, 12)
        assertArrayEquals(data, a + b)
        assertEquals(0, staging.read(id, 0, 20, 12).size)
    }

    @Test
    fun rejectsUnknownShareIndexAndRange() {
        val id = staging.newShareId()
        staging.register(id, listOf(stage(id, ByteArray(4))))
        assertEquals(404, assertThrows(VfsException::class.java) { staging.read(id + 1, 0, 0, 1) }.status)
        assertEquals(404, assertThrows(VfsException::class.java) { staging.read(id, 1, 0, 1) }.status)
        assertEquals(416, assertThrows(VfsException::class.java) { staging.read(id, 0, 5, 1) }.status)
    }

    @Test
    fun releaseDeletesFilesAndStopsServing() {
        val id = staging.newShareId()
        val f = stage(id, ByteArray(4))
        staging.register(id, listOf(f))
        staging.release(id)
        assertFalse(f.file.exists())
        assertEquals(404, assertThrows(VfsException::class.java) { staging.read(id, 0, 0, 1) }.status)
    }

    @Test
    fun expiredSharesAreSweptAndClearWipesEverything() {
        val old = staging.newShareId()
        val oldFile = stage(old, ByteArray(4))
        staging.register(old, listOf(oldFile))
        now += ShareStaging.TTL_MS + 1
        assertEquals(404, assertThrows(VfsException::class.java) { staging.read(old, 0, 0, 1) }.status)
        assertFalse(oldFile.file.exists())

        val keep = staging.newShareId()
        staging.register(keep, listOf(stage(keep, ByteArray(4))))
        File(root, "stray").mkdirs()
        staging.clear()
        assertTrue(root.listFiles().isNullOrEmpty())
    }

    @Test
    fun classifiesTextAndSanitizesNames() {
        assertEquals(ShareContent.Url("https://example.com/x"), ShareIntentClassifier.classifyText("  https://example.com/x \n"))
        assertEquals(ShareContent.Text("Look: https://example.com"), ShareIntentClassifier.classifyText("Look: https://example.com"))
        assertEquals(ShareContent.Text("javascript:alert(1)"), ShareIntentClassifier.classifyText("javascript:alert(1)"))
        assertEquals(null, ShareIntentClassifier.classifyText("   "))
        assertEquals(null, ShareIntentClassifier.classifyText(null))
        val long = ShareIntentClassifier.classifyText("é".repeat(ShareCodec.MAX_TEXT_BYTES)) as ShareContent.Text
        assertTrue(Utf8.length(long.text) <= ShareCodec.MAX_TEXT_BYTES)

        assertEquals("passwd", ShareIntentClassifier.sanitizeName("../../etc/passwd", 0))
        assertEquals("shared-3", ShareIntentClassifier.sanitizeName("..", 2))
        assertEquals("shared-1", ShareIntentClassifier.sanitizeName(null, 0))
        assertEquals("hidden", ShareIntentClassifier.sanitizeName(".hidden", 0))
        assertEquals("a.png", ShareIntentClassifier.sanitizeName("a\u0000.png", 0))
        assertEquals("win.txt", ShareIntentClassifier.sanitizeName("C:\\dir\\win.txt", 0))
    }

    @Test
    fun sweepDropsOrphansButNeverAShareStillBeingCopied() {
        now = System.currentTimeMillis()
        staging = ShareStaging(root, clock = { now }, wallClock = { now })
        val copying = staging.beginShare()
        val partial = staging.slotFile(copying, 0).apply { writeBytes(ByteArray(4)) }
        // Leftover of a copy whose process died: unregistered, not in progress, old.
        val orphan = File(root, "12345").apply { mkdirs() }
        File(orphan, "0").apply { writeBytes(ByteArray(4)) }
        val old = now - ShareStaging.TTL_MS - 60_000
        orphan.listFiles()!!.forEach { it.setLastModified(old) }
        orphan.setLastModified(old)
        partial.setLastModified(old)
        partial.parentFile!!.setLastModified(old)

        staging.sweep()
        assertFalse(orphan.exists())
        assertTrue(partial.exists())

        staging.register(copying, listOf(StagedFile(SharedFileMeta("a", "application/octet-stream", 4), partial)))
        now += ShareStaging.TTL_MS + 1
        staging.sweep()
        assertFalse(partial.exists())
    }

    @Test
    fun releaseEndsAnInProgressShare() {
        now = System.currentTimeMillis()
        staging = ShareStaging(root, clock = { now }, wallClock = { now })
        val id = staging.beginShare()
        val f = staging.slotFile(id, 0).apply { writeBytes(ByteArray(1)) }
        f.setLastModified(now - ShareStaging.TTL_MS - 60_000)
        f.parentFile!!.setLastModified(now - ShareStaging.TTL_MS - 60_000)
        staging.release(id)
        assertFalse(f.exists())
        // The id is no longer protected: an old directory under it is swept like any orphan.
        val again = staging.slotFile(id, 0).apply { writeBytes(ByteArray(1)) }
        again.setLastModified(now - ShareStaging.TTL_MS - 60_000)
        again.parentFile!!.setLastModified(now - ShareStaging.TTL_MS - 60_000)
        staging.sweep()
        assertFalse(again.exists())
        assertTrue(staging.usableSpace() > 0)
    }

    @Test
    fun expiryCountsFromLastUseOnAMonotonicClock() {
        // R-64: a share read every few minutes outlives TTL_MS from its creation.
        val id = staging.newShareId()
        val f = staging.slotFile(id, 0).apply { writeBytes(ByteArray(8)) }
        staging.register(id, listOf(StagedFile(SharedFileMeta("a", "application/octet-stream", 8), f)))
        repeat(4) {
            now += ShareStaging.TTL_MS / 2
            assertEquals(1, staging.read(id, 0, it.toLong(), 1).size)
        }
        // Idle past the TTL: gone, and its directory with it.
        now += ShareStaging.TTL_MS + 1
        staging.sweep()
        assertFalse(f.exists())
    }

    @Test
    fun aWallClockJumpDoesNotExpireShares() {
        var wall = 10_000_000L
        staging = ShareStaging(root, clock = { now }, wallClock = { wall })
        val id = staging.newShareId()
        val f = staging.slotFile(id, 0).apply { writeBytes(ByteArray(2)) }
        staging.register(id, listOf(StagedFile(SharedFileMeta("a", "application/octet-stream", 2), f)))
        wall += 10 * ShareStaging.TTL_MS
        staging.sweep()
        assertEquals(2, staging.read(id, 0, 0, 2).size)
    }
}

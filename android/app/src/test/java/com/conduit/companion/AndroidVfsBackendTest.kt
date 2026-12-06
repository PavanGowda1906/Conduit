package com.conduit.companion

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import java.nio.ByteBuffer
import java.nio.file.Files

class FakePlatform : VfsPlatform {
    var access = true
    val scanned = mutableListOf<String>()
    override fun hasAllFilesAccess() = access
    override fun mimeOf(name: String) = if (name.endsWith(".jpg")) "image/jpeg" else "application/octet-stream"
    override fun scan(paths: List<String>) {
        scanned += paths
    }
    override val media = object : MediaSource {
        override fun query(category: MediaCategory, search: String, offset: Long, limit: Long) = MediaRows(emptyList(), 0)
        override fun thumbnail(file: File, mime: String, maxPx: Int): ByteArray? = null
    }
}

class AndroidVfsBackendTest {
    @get:Rule
    val tmp = TemporaryFolder()

    private lateinit var root: File
    private lateinit var staging: File
    private val platform = FakePlatform()
    private lateinit var vfs: AndroidVfsBackend

    @Before
    fun setUp() {
        root = tmp.newFolder("root")
        staging = tmp.newFolder("cache", "staging")
        File(root, "DCIM/Camera").mkdirs()
        File(root, "Download").mkdirs()
        File(root, "DCIM/Camera/b.jpg").writeBytes(ByteArray(10) { it.toByte() })
        File(root, "DCIM/Camera/A.jpg").writeText("aa")
        vfs = AndroidVfsBackend(root, staging, platform)
    }

    private fun status(block: () -> Unit): Int = assertThrows(VfsException::class.java) { block() }.status
    private fun buf(b: ByteArray) = ByteBuffer.wrap(b)

    @Test
    fun listsStatsAndReads() {
        val top = vfs.list("/sdcard", 0, 100)
        assertEquals(listOf("DCIM", "Download"), top.entries.map { it.name })
        assertTrue(top.entries.all { it.isDir && it.mime.isEmpty() })
        val cam = vfs.list("/DCIM/Camera", 0, 1)
        assertEquals("A.jpg", cam.entries.single().name)
        assertTrue(cam.hasMore)
        assertFalse(vfs.list("/DCIM/Camera", 1, 5).hasMore)
        val e = vfs.stat("/DCIM/Camera/b.jpg")
        assertEquals(FileEntry("/DCIM/Camera/b.jpg", "b.jpg", false, 10, e.mtimeMs, "image/jpeg"), e)
        assertEquals("/", vfs.stat("/").path)

        val r = vfs.read("/DCIM/Camera/b.jpg", 7, 100)
        assertArrayEquals(byteArrayOf(7, 8, 9), r.data)
        assertTrue(r.eof && r.totalSize == 10L)
        assertTrue(vfs.read("/DCIM/Camera/b.jpg", 10, 5).let { it.eof && it.data.isEmpty() })
        assertEquals(Rpc.STATUS_RANGE_NOT_SATISFIABLE, status { vfs.read("/DCIM/Camera/b.jpg", 11, 5) })
        assertEquals(Rpc.STATUS_CONFLICT, status { vfs.read("/DCIM", 0, 5) })
        assertEquals(Rpc.STATUS_NOT_FOUND, status { vfs.stat("/nope") })
        assertEquals(Rpc.STATUS_CONFLICT, status { vfs.list("/DCIM/Camera/b.jpg", 0, 5) })
    }

    @Test
    fun deniesHonestlyWithoutAllFilesAccess() {
        platform.access = false
        assertEquals(Rpc.STATUS_FORBIDDEN, status { vfs.list("/", 0, 10) })
        assertEquals(Rpc.STATUS_FORBIDDEN, status { vfs.stat("/DCIM") })
        assertEquals(Rpc.STATUS_FORBIDDEN, status { vfs.read("/DCIM/Camera/b.jpg", 0, 1) })
        assertEquals(Rpc.STATUS_FORBIDDEN, status { vfs.writeOpen("/x", 0, false) })
        assertEquals(Rpc.STATUS_FORBIDDEN, status { vfs.mediaQuery(MediaCategory.Images, "", 0, 10) })
        assertFalse(vfs.storageSummary().allFilesAccess)
    }

    @Test
    fun stagedWriteAppearsOnlyOnCommit() {
        val id = vfs.writeOpen("/Download/new.bin", 6, false)
        vfs.writeChunk(id, 0, buf(byteArrayOf(1, 2, 3)))
        val target = File(root, "Download/new.bin")
        assertFalse("not visible before commit", target.exists())
        assertEquals(Rpc.STATUS_RANGE_NOT_SATISFIABLE, status { vfs.writeChunk(id, 0, buf(byteArrayOf(9))) })
        assertEquals(Rpc.STATUS_RANGE_NOT_SATISFIABLE, status { vfs.writeChunk(id, 3, buf(ByteArray(4))) })
        vfs.writeChunk(id, 3, buf(byteArrayOf(4, 5, 6)))
        val e = vfs.writeCommit(id)
        assertEquals("/Download/new.bin", e.path)
        assertArrayEquals(byteArrayOf(1, 2, 3, 4, 5, 6), target.readBytes())
        assertTrue(platform.scanned.contains(target.canonicalPath))
        assertEquals(0, staging.listFiles()!!.size)
        assertEquals(Rpc.STATUS_NOT_FOUND, status { vfs.writeCommit(id) })
    }

    @Test
    fun abortCloseAndConflicts() {
        val id = vfs.writeOpen("/Download/x.bin", 0, false)
        vfs.writeChunk(id, 0, buf(byteArrayOf(1)))
        vfs.writeAbort(id)
        assertFalse(File(root, "Download/x.bin").exists())
        assertEquals(0, staging.listFiles()!!.size)

        // Session end discards every staged upload.
        vfs.writeOpen("/Download/y.bin", 0, false)
        vfs.writeOpen("/Download/z.bin", 0, false)
        assertEquals(2, vfs.openWrites())
        vfs.close()
        assertEquals(0, vfs.openWrites())
        assertEquals(0, staging.listFiles()!!.size)

        assertEquals(Rpc.STATUS_CONFLICT, status { vfs.writeOpen("/DCIM/Camera/b.jpg", 0, false) })
        assertEquals(Rpc.STATUS_CONFLICT, status { vfs.writeOpen("/DCIM", 0, true) })
        assertEquals(Rpc.STATUS_NOT_FOUND, status { vfs.writeOpen("/Missing/a.txt", 0, false) })
        val short = vfs.writeOpen("/DCIM/Camera/b.jpg", 5, true)
        vfs.writeChunk(short, 0, buf(byteArrayOf(1)))
        assertEquals(Rpc.STATUS_CONFLICT, status { vfs.writeCommit(short) })
        assertEquals(10, File(root, "DCIM/Camera/b.jpg").length())

        val over = vfs.writeOpen("/DCIM/Camera/b.jpg", 0, true)
        vfs.writeChunk(over, 0, buf(byteArrayOf(42)))
        vfs.writeCommit(over)
        assertArrayEquals(byteArrayOf(42), File(root, "DCIM/Camera/b.jpg").readBytes())
    }

    @Test
    fun mkdirRenameDelete() {
        vfs.mkdir("/Projects")
        assertEquals(Rpc.STATUS_CONFLICT, status { vfs.mkdir("/Projects") })
        assertEquals(Rpc.STATUS_NOT_FOUND, status { vfs.mkdir("/A/B") })
        vfs.rename("/DCIM/Camera/A.jpg", "/Projects/A.jpg", false)
        assertTrue(File(root, "Projects/A.jpg").isFile)
        assertEquals(Rpc.STATUS_CONFLICT, status { vfs.rename("/DCIM/Camera/b.jpg", "/Projects/A.jpg", false) })
        assertEquals(Rpc.STATUS_CONFLICT, status { vfs.rename("/Projects", "/Projects/sub", false) })
        vfs.rename("/DCIM/Camera/b.jpg", "/Projects/A.jpg", true)
        assertEquals(10, File(root, "Projects/A.jpg").length())

        assertEquals(Rpc.STATUS_CONFLICT, status { vfs.delete("/Projects", false) })
        vfs.delete("/Projects", true)
        assertFalse(File(root, "Projects").exists())
        assertEquals(Rpc.STATUS_NOT_FOUND, status { vfs.delete("/Projects", true) })
    }

    @Test
    fun rootsAreNeverDeletedOrRenamed() {
        for (p in listOf("/", "/sdcard", "/storage", "/storage/emulated/0", "/sdcard/")) {
            assertEquals(p, Rpc.STATUS_FORBIDDEN, status { vfs.delete(p, true) })
            assertEquals(p, Rpc.STATUS_FORBIDDEN, status { vfs.rename(p, "/x", false) })
            assertEquals(p, Rpc.STATUS_FORBIDDEN, status { vfs.rename("/DCIM", p, true) })
        }
        assertTrue(File(root, "DCIM/Camera/b.jpg").exists())
    }

    @Test
    fun recursiveDeleteRemovesLinksNotTheirTargets() {
        val outside = tmp.newFolder("outside")
        val keep = File(outside, "keep.txt").apply { writeText("keep") }
        File(root, "Junk").mkdirs()
        Files.createSymbolicLink(File(root, "Junk/link").toPath(), outside.toPath())
        vfs.delete("/Junk", true)
        assertFalse(File(root, "Junk").exists())
        assertTrue("symlink target outside the jail is untouched", keep.isFile)
        // And the link itself cannot be used to reach outside.
        Files.createSymbolicLink(File(root, "Esc").toPath(), outside.toPath())
        assertEquals(Rpc.STATUS_FORBIDDEN, status { vfs.list("/Esc", 0, 10) })
        assertFalse("escaping links are hidden from listings", vfs.list("/", 0, 100).entries.any { it.name == "Esc" })
        assertEquals(Rpc.STATUS_FORBIDDEN, status { vfs.writeOpen("/Esc/evil.txt", 0, false) })
    }

    @Test
    fun searchWalksTheWholeTreeShallowFirst() {
        File(root, "Documents/Work/Old").mkdirs()
        File(root, "Documents/Work/Old/img-notes.txt").writeText("x")
        File(root, "Download/IMG_2024.jpg").writeText("x")
        File(root, "Imgur").mkdirs()
        File(root, ".thumbnails").mkdirs()
        File(root, ".thumbnails/img-cache.jpg").writeText("x")
        File(root, "Android/data/com.x").mkdirs()
        File(root, "Android/data/com.x/img.bin").writeText("x")

        val page = vfs.search("/", "IMG", 100)
        assertEquals(
            listOf("/Imgur", "/Download/IMG_2024.jpg", "/Documents/Work/Old/img-notes.txt"),
            page.entries.map { it.path },
        )
        assertFalse(page.hasMore)
        val dir = page.entries.first()
        assertTrue(dir.isDir && dir.size == 0L && dir.mime.isEmpty())
        val jpg = page.entries[1]
        assertEquals(FileEntry("/Download/IMG_2024.jpg", "IMG_2024.jpg", false, 1, jpg.mtimeMs, "image/jpeg"), jpg)

        // Scoped to a folder (aliases accepted); a leading dot opts into hidden entries.
        assertEquals(listOf("/DCIM/Camera/A.jpg"), vfs.search("/sdcard/DCIM", "a.j", 10).entries.map { it.path })
        assertEquals(listOf("/.thumbnails"), vfs.search("/", ".thumb", 10).entries.map { it.path })

        val capped = vfs.search("/", "jpg", 1)
        assertEquals(1, capped.entries.size)
        assertTrue("stopped early", capped.hasMore)
    }

    @Test
    fun searchRefusesBadInputAndNeverLeavesTheJail() {
        assertEquals(Rpc.STATUS_BAD_REQUEST, status { vfs.search("/", "  ", 10) })
        assertEquals(Rpc.STATUS_NOT_FOUND, status { vfs.search("/nope", "a", 10) })
        assertEquals(Rpc.STATUS_CONFLICT, status { vfs.search("/DCIM/Camera/b.jpg", "a", 10) })
        assertEquals(Rpc.STATUS_FORBIDDEN, status { vfs.search("/DCIM/../..", "a", 10) })
        val outside = tmp.newFolder("outside")
        File(outside, "secret-img.jpg").writeText("x")
        Files.createSymbolicLink(File(root, "Link").toPath(), outside.toPath())
        assertTrue("links are never followed", vfs.search("/", "secret", 10).entries.isEmpty())
        platform.access = false
        assertEquals(Rpc.STATUS_FORBIDDEN, status { vfs.search("/", "a", 10) })
    }

    @Test
    fun searchStopsAtTheTimeBudget() {
        for (i in 0 until 200) File(root, "Bulk/f$i.txt").apply { parentFile.mkdirs(); writeText("x") }
        var now = 0L
        // Every clock read jumps 2 s: the 3 s budget is gone by the second check (every 64 entries).
        val slow = AndroidVfsBackend(root, staging, platform) { now.also { now += 2_000_000_000L } }
        val page = slow.search("/", ".txt", 500)
        assertTrue(page.hasMore)
        assertTrue(page.entries.size < 200)
    }
}

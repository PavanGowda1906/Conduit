package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import java.nio.file.Files

class PathJailTest {
    @get:Rule
    val tmp = TemporaryFolder()

    private fun jail(): Pair<PathJail, File> {
        val root = tmp.newFolder("emulated0")
        File(root, "DCIM/Camera").mkdirs()
        File(root, "DCIM/Camera/a.jpg").writeText("x")
        return PathJail(root) to root
    }

    private fun forbidden(block: () -> Unit) {
        val e = assertThrows(VfsException::class.java) { block() }
        assertEquals(Rpc.STATUS_FORBIDDEN, e.status)
    }

    @Test
    fun mapsAliasesOntoRoot() {
        val (j, root) = jail()
        for (p in listOf("/", "/sdcard", "/sdcard/", "/storage/emulated/0", "/storage/emulated/0/")) {
            assertEquals(p, root.canonicalFile, j.resolve(p))
            assertEquals("/", j.normalize(p))
        }
        val a = File(root, "DCIM/Camera/a.jpg").canonicalFile
        assertEquals(a, j.resolve("/DCIM/Camera/a.jpg"))
        assertEquals(a, j.resolve("/sdcard/DCIM//Camera/./a.jpg"))
        assertEquals(a, j.resolve("/storage/emulated/0/DCIM/Camera/a.jpg"))
        assertEquals("/DCIM/Camera/a.jpg", j.virtualOf(a))
        assertEquals("/", j.virtualOf(root.canonicalFile))
        assertEquals(null, j.virtualOf(tmp.root))
        // Not-yet-existing paths resolve too (for uploads / mkdir).
        assertEquals(File(root.canonicalFile, "New/file.txt"), j.resolve("/New/file.txt"))
    }

    @Test
    fun rejectsTraversalAndNul() {
        val (j, _) = jail()
        forbidden { j.resolve("/sdcard/../etc/passwd") }
        forbidden { j.resolve("/DCIM/../DCIM") }
        forbidden { j.resolve("/a/b/..") }
        forbidden { j.resolve("/a\u0000b") }
        val rel = assertThrows(VfsException::class.java) { j.resolve("DCIM") }
        assertEquals(Rpc.STATUS_BAD_REQUEST, rel.status)
        assertEquals(File(j.root, "a/..b/c..").path, j.resolve("/a/..b/c..").path)
    }

    @Test
    fun rejectsSymlinkEscapes() {
        val (j, root) = jail()
        val outside = tmp.newFolder("outside")
        File(outside, "secret.txt").writeText("s")
        Files.createSymbolicLink(File(root, "escape").toPath(), outside.toPath())
        Files.createSymbolicLink(File(root, "dangling").toPath(), File(tmp.root, "nowhere/x").toPath())
        Files.createSymbolicLink(File(root, "inside").toPath(), File(root, "DCIM").toPath())
        forbidden { j.resolve("/escape") }
        forbidden { j.resolve("/escape/secret.txt") }
        forbidden { j.resolve("/escape/new-file.txt") }
        forbidden { j.resolve("/dangling") }
        forbidden { j.resolve("/dangling/deeper") }
        // A link that stays inside the root is fine.
        assertTrue(j.resolve("/inside/Camera/a.jpg").isFile)
    }

    @Test
    fun protectsRoots() {
        val (j, _) = jail()
        for (p in listOf("/", "//", "/sdcard", "/sdcard/", "/storage", "/storage/", "/storage/emulated/0", "/./sdcard")) {
            assertTrue(p, j.isProtected(p))
            forbidden { j.resolveMutable(p) }
        }
        assertTrue(j.isProtected("relative"))
        assertFalse(j.isProtected("/DCIM"))
        assertTrue(j.resolveMutable("/DCIM").isDirectory)
    }
}

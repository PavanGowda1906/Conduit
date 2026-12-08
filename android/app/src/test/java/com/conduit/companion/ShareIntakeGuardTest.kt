package com.conduit.companion

import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.nio.file.Files

class ShareIntakeGuardTest {
    private val pkg = "com.conduit.companion"
    private val own = ShareIntakeGuard.splitAuthorities(listOf("$pkg.share", "$pkg.state;$pkg.clip", null))
    private lateinit var dir: File

    @Before
    fun setUp() {
        dir = Files.createTempDirectory("share-intake").toFile()
    }

    @After
    fun tearDown() {
        dir.deleteRecursively()
    }

    @Test
    fun refusesConduitsOwnAuthoritiesAndNonContentSchemes() {
        assertEquals(setOf("$pkg.share", "$pkg.state", "$pkg.clip"), own)
        assertTrue(ShareIntakeGuard.isAcceptedSource("content", "com.android.providers.media.documents", own, pkg))
        assertFalse(ShareIntakeGuard.isAcceptedSource("content", "$pkg.share", own, pkg))
        assertFalse(ShareIntakeGuard.isAcceptedSource("content", "$pkg.STATE", own, pkg))
        // Cross-user form `userId@authority` resolves to the same provider.
        assertFalse(ShareIntakeGuard.isAcceptedSource("content", "0@$pkg.clip", own, pkg))
        // Library providers merged into the manifest still belong to the package.
        assertFalse(ShareIntakeGuard.isAcceptedSource("content", "$pkg.androidx-startup", emptySet(), pkg))
        assertFalse(ShareIntakeGuard.isAcceptedSource("content", pkg, emptySet(), pkg))
        assertTrue(ShareIntakeGuard.isAcceptedSource("content", "${pkg}x.share", emptySet(), pkg))
        assertFalse(ShareIntakeGuard.isAcceptedSource("file", "", own, pkg))
        assertFalse(ShareIntakeGuard.isAcceptedSource("content", null, own, pkg))
        assertFalse(ShareIntakeGuard.isAcceptedSource("content", " ", own, pkg))
        assertNull(ShareIntakeGuard.normalizeAuthority("10@"))
    }

    @Test
    fun budgetRefusesDeclaredSizesOverLimitsOrFreeSpace() {
        val b = ShareCopyBudget(freeSpace = { 1_000 }, maxFileBytes = 300, maxTotalBytes = 500, marginBytes = 100)
        assertEquals(CopyVerdict.FileTooLarge, b.beginFile(301))
        assertEquals(CopyVerdict.Ok, b.beginFile(-1))
        val low = ShareCopyBudget(freeSpace = { 150 }, maxFileBytes = 300, maxTotalBytes = 500, marginBytes = 100)
        assertEquals(CopyVerdict.LowSpace, low.beginFile(60))
        assertEquals(CopyVerdict.Ok, low.beginFile(50))
    }

    @Test
    fun undeclaredSizeIsStillBoundedWhileCopying() {
        var free = 10_000L
        val b = ShareCopyBudget(freeSpace = { free }, maxFileBytes = 300, maxTotalBytes = 500, marginBytes = 100, checkIntervalBytes = 50)
        assertEquals(CopyVerdict.Ok, b.beginFile(-1))
        assertEquals(CopyVerdict.Ok, b.accept(300))
        assertEquals(CopyVerdict.FileTooLarge, b.accept(1))
        assertEquals(CopyVerdict.Ok, b.beginFile(-1))
        assertEquals(CopyVerdict.Ok, b.accept(200))
        // Running total across the intent: 300 + 200 = 500 is the cap.
        assertEquals(CopyVerdict.IntentLimit, b.accept(1))
        assertEquals(500, b.totalBytes)

        // Free space shrinking underneath the copy (another app writing) is noticed.
        val c = ShareCopyBudget(freeSpace = { free }, maxFileBytes = 10_000, maxTotalBytes = 10_000, marginBytes = 100, checkIntervalBytes = 50)
        assertEquals(CopyVerdict.Ok, c.beginFile(-1))
        assertEquals(CopyVerdict.Ok, c.accept(40))
        free = 120
        assertEquals(CopyVerdict.LowSpace, c.accept(40))
    }

    @Test
    fun copierDeletesThePartialFileAndReturnsItsBytesToTheBudget() {
        val b = ShareCopyBudget(freeSpace = { Long.MAX_VALUE / 2 }, maxFileBytes = 1_000, maxTotalBytes = 1_500, marginBytes = 0)
        val first = File(dir, "0")
        assertEquals(CopyVerdict.Ok, b.beginFile(-1))
        val ok = ShareCopier.copy(ByteArrayInputStream(ByteArray(800) { it.toByte() }), first, b, bufferSize = 64)
        assertEquals(CopyVerdict.Ok, ok.verdict)
        assertEquals(800L, ok.bytes)
        assertArrayEquals(ByteArray(800) { it.toByte() }, first.readBytes())

        val second = File(dir, "1")
        assertEquals(CopyVerdict.Ok, b.beginFile(-1))
        val over = ShareCopier.copy(ByteArrayInputStream(ByteArray(900)), second, b, bufferSize = 64)
        assertEquals(CopyVerdict.IntentLimit, over.verdict)
        assertFalse(second.exists())
        assertEquals(800L, b.totalBytes)
    }

    @Test
    fun copierDeletesThePartialFileWhenTheSourceFails() {
        val b = ShareCopyBudget(freeSpace = { Long.MAX_VALUE / 2 })
        val dest = File(dir, "0")
        b.beginFile(-1)
        val failing = object : InputStream() {
            var n = 0
            override fun read(): Int = if (n++ < 100) 1 else throw IOException("gone")
        }
        assertThrows(IOException::class.java) { ShareCopier.copy(failing, dest, b, bufferSize = 16) }
        assertFalse(dest.exists())
        assertEquals(0L, b.totalBytes)
    }
}

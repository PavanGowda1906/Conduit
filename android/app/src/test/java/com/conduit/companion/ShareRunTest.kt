package com.conduit.companion

import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.File
import java.io.FileNotFoundException
import java.nio.file.Files
import java.util.Collections
import java.util.concurrent.atomic.AtomicInteger

/** All chosen files arrive, however many there are, and the report says truthfully which did. */
class ShareRunTest {
    private lateinit var root: File
    private lateinit var staging: ShareStaging

    @Before
    fun setUp() {
        root = Files.createTempDirectory("share-run").toFile()
        staging = ShareStaging(root)
    }

    @After
    fun tearDown() {
        root.deleteRecursively()
    }

    /** Takes shares like the Mac app: one file after the other, stops at the first that fails, then releases. */
    private inner class Computer(
        /** This one can't be saved. */
        val cannotSave: String? = null,
        /** The link breaks once, right after so many files. */
        val breaksAfter: Int = -1,
        /** The link breaks once, after the last byte of the file that would be the n-th. */
        val breaksBefore: Int = -1,
        val comesBackAfterMs: Long = 50,
        /** No room on its disk after so many files: reads the next one, then fails to write it. */
        val roomFor: Int = Int.MAX_VALUE,
    ) : ShareLink {
        val saved: MutableMap<String, ByteArray> = Collections.synchronizedMap(LinkedHashMap())
        val shares: MutableList<Int> = Collections.synchronizedList(ArrayList())
        val atOnce = AtomicInteger()
        var mostAtOnce = 0
        var mostStaged = 0L

        @Volatile override var wanted = true
        @Volatile override var connected = true
        @Volatile private var broke = false

        override fun announce(event: ShareEvent): Boolean {
            // What really goes over the wire, with its limit of 32.
            val files = (ShareCodec.decodeEvent(ShareCodec.encodeEvent(event)).content as ShareContent.Files).files
            shares += files.size
            mostStaged = maxOf(mostStaged, staged())
            Thread { take(event.shareId, files) }.apply { isDaemon = true }.start()
            return true
        }

        private fun take(id: Long, files: List<SharedFileMeta>) {
            mostAtOnce = maxOf(mostAtOnce, atOnce.incrementAndGet())
            try {
                for ((i, f) in files.withIndex()) {
                    if (f.name == cannotSave) break
                    var bytes = ByteArray(0)
                    while (bytes.size < f.sizeBytes) bytes += staging.read(id, i, bytes.size.toLong(), 4)
                    assertEquals(0, staging.read(id, i, f.sizeBytes, 4).size)
                    if (saved.size == breaksBefore && breakLink()) return
                    if (saved.size >= roomFor) break
                    saved[f.name] = bytes
                    if (saved.size == breaksAfter && breakLink()) return
                }
            } finally {
                atOnce.decrementAndGet()
            }
            staging.release(id)
        }

        private fun breakLink(): Boolean {
            if (broke) return false
            broke = true
            connected = false
            Thread {
                Thread.sleep(comesBackAfterMs)
                if (comesBackAfterMs < FOREVER) connected = true
            }.apply { isDaemon = true }.start()
            return true
        }
    }

    private fun staged(): Long = root.walk().filter { it.isFile }.sumOf { it.length() }

    private fun content(i: Int) = ByteArray(10) { (i + it).toByte() }

    private fun source(i: Int, size: Long = 10) =
        ShareSource("photo$i.jpg", "image/jpeg", size) { ByteArrayInputStream(content(i)) }

    private fun run(link: ShareLink, budget: ShareCopyBudget = ShareCopyBudget(freeSpace = { Long.MAX_VALUE / 2 })) =
        ShareRun(staging, link, budget, idleMs = 150, offlineMs = 400, pollMs = 5)

    private fun assertNothingLeftBehind() = assertTrue(root.listFiles().isNullOrEmpty())

    @Test
    fun twoHundredPhotosAllArriveInSharesTheFormatAllows() {
        val pc = Computer()
        assertEquals(ShareReport(chosen = 200, sent = 200), run(pc).send(200, ::source))
        assertEquals(listOf(32, 32, 32, 32, 32, 32, 8), pc.shares)
        assertEquals(200, pc.saved.size)
        for (i in 0 until 200) assertArrayEquals(content(i), pc.saved["photo$i.jpg"])
        // Two at once could collide over a file name on the computer, and need more space here.
        assertEquals(1, pc.mostAtOnce)
        assertTrue(pc.mostStaged <= 32 * 10)
        assertNothingLeftBehind()
    }

    @Test
    fun littleFreeSpaceOnlyMakesTheSharesSmaller() {
        val pc = Computer()
        // Room for seven photos of 10 bytes next to the margin.
        val budget = ShareCopyBudget(freeSpace = { 175 - staged() }, marginBytes = 100, checkIntervalBytes = 1)
        assertEquals(ShareReport(chosen = 200, sent = 200), run(pc, budget).send(200, ::source))
        assertEquals(200, pc.saved.size)
        assertTrue(pc.mostStaged <= 70)
    }

    @Test
    fun theCapOnCopiesCountsOnlyThoseStillThere() {
        val pc = Computer()
        val budget = ShareCopyBudget(freeSpace = { Long.MAX_VALUE / 2 }, maxTotalBytes = 100)
        assertEquals(ShareReport(chosen = 50, sent = 50), run(pc, budget).send(50, ::source))
        assertEquals(listOf(10, 10, 10, 10, 10), pc.shares)
    }

    @Test
    fun filesThatCannotBeSentAreCountedByReasonAndHoldNobodyUp() {
        val pc = Computer()
        val budget = ShareCopyBudget(freeSpace = { 1_000 - staged() }, maxFileBytes = 5_000, marginBytes = 100)
        val report = run(pc, budget).send(60) { i ->
            when (i) {
                3 -> null
                4 -> ShareSource("a", "a/b", -1) { throw FileNotFoundException() }
                5 -> ShareSource("a", "a/b", -1) { throw SecurityException() }
                6 -> ShareSource("a", "a/b", -1) { null }
                7 -> source(i, size = 5_001)
                8 -> source(i, size = 4_000)
                else -> source(i)
            }
        }
        assertEquals(ShareReport(chosen = 60, sent = 54, unreadable = 4, tooLarge = 1, noSpace = 1), report)
        assertEquals(54, pc.saved.size)
        assertNothingLeftBehind()
    }

    @Test
    fun aFileTheComputerCannotSaveDoesNotTakeTheOthersWithIt() {
        val pc = Computer(cannotSave = "photo5.jpg")
        assertEquals(ShareReport(chosen = 50, sent = 49, refused = 1), run(pc).send(50, ::source))
        assertEquals(49, pc.saved.size)
        assertFalse("photo5.jpg" in pc.saved)
        assertNothingLeftBehind()
    }

    @Test
    fun aLinkThatBreaksAndComesBackLosesNothing() {
        val pc = Computer(breaksAfter = 40)
        assertEquals(ShareReport(chosen = 100, sent = 100), run(pc).send(100, ::source))
        assertEquals(100, pc.saved.size)
        assertNothingLeftBehind()
    }

    @Test
    fun aFileWhoseLastAnswerWasLostIsSentAgain() {
        val pc = Computer(breaksBefore = 10)
        assertEquals(ShareReport(chosen = 20, sent = 20), run(pc).send(20, ::source))
        assertEquals(20, pc.saved.size)
    }

    @Test
    fun aLinkThatStaysAwayEndsWithWhatReallyArrived() {
        val pc = Computer(breaksBefore = 40, comesBackAfterMs = FOREVER)
        assertEquals(ShareReport(chosen = 100, sent = 40, cutOff = 60), run(pc).send(100, ::source))
        assertEquals(40, pc.saved.size)
        assertNothingLeftBehind()
    }

    @Test
    fun aFullComputerIsNotAskedForever() {
        val pc = Computer(roomFor = 40)
        assertEquals(ShareReport(chosen = 300, sent = 40, refused = 260), run(pc).send(300, ::source))
        assertEquals(40, pc.saved.size)
        assertTrue("asked ${pc.shares.size} times", pc.shares.size <= 4)
        assertNothingLeftBehind()
    }

    @Test
    fun aComputerThatTakesNothingIsGivenUp() {
        val silent = object : ShareLink {
            override val wanted = true
            override val connected = true
            override fun announce(event: ShareEvent) = true
        }
        assertEquals(ShareReport(chosen = 3, sent = 0, refused = 3), run(silent).send(3, ::source))
        assertNothingLeftBehind()
    }

    @Test
    fun theRestIsNotSentToALaterComputer() {
        val pc = Computer(breaksAfter = 32)
        val report = run(pc).send(100) { i -> source(i).also { if (i == 40) pc.wanted = false } }
        assertEquals(1, pc.shares.size)
        assertEquals(report.chosen, report.sent + report.cutOff)
        assertTrue(report.cutOff >= 68)
        assertNothingLeftBehind()
    }

    @Test
    fun theProgressCountsWhatArrivedAndSaysWhenItWaits() {
        val seen = Collections.synchronizedList(ArrayList<ShareProgress>())
        val pc = Computer(breaksAfter = 40, comesBackAfterMs = 100)
        ShareRun(staging, pc, ShareCopyBudget(freeSpace = { Long.MAX_VALUE / 2 }), idleMs = 150, offlineMs = 400, pollMs = 5, onProgress = seen::add)
            .send(100, ::source)
        assertEquals(100, pc.saved.size)
        val counts = seen.map { it.sent }
        assertEquals(counts.sorted(), counts)
        // Forty are over there; the last of them may not be known to be.
        assertTrue(seen.filter { it.waiting }.all { it.sent in 39..40 })
        assertTrue(seen.any { it.waiting })
        assertFalse(seen.last().waiting)
    }

    @Test
    fun theNoticeCountsFilesOnlyWhenThereAreSeveral() {
        assertEquals(ShareNotice.Line.Busy, ShareNotice.lineOf(ShareProgress(0, waiting = false), chosen = 1))
        assertEquals(ShareNotice.Line.Count, ShareNotice.lineOf(ShareProgress(0, waiting = false), chosen = 2))
        assertEquals(ShareNotice.Line.Waiting, ShareNotice.lineOf(ShareProgress(0, waiting = true), chosen = 1))
    }

    @Test
    fun everyMissingFileHasItsReason() {
        val report = ShareReport(chosen = 20, sent = 5, unreadable = 1, tooLarge = 2, noSpace = 3, cutOff = 4, refused = 5)
        assertEquals(listOf(1, 2, 3, 4, 5), ShareSender.reasons(report).map { it.second })
        assertEquals(5, ShareSender.reasons(report).map { it.first }.toSet().size)
        assertEquals(emptyList<Any>(), ShareSender.reasons(ShareReport(chosen = 3, sent = 3)))
    }

    @Test
    fun aFileInTwoSendsStaysReadableUntilTheSecondIsThrough() {
        var held = false
        val hold = SharedHold<String>()
        repeat(2) { hold.keep("uri") { held = true } }
        hold.drop("uri") { held = false }
        assertTrue(held)
        hold.drop("uri") { held = false }
        assertFalse(held)
    }

    private companion object {
        const val FOREVER = 100_000L
    }
}

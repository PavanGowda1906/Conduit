package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.net.SocketTimeoutException
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/** Batch 5 (HANDOFF Phase 4 + R-items): pure helpers added for the Android performance pass. */
class Batch5PerfTest {
    // ---- R-75: CompanionLiveState / CoalescingRefresh

    @Test
    fun refreshRequestedDuringAReadIsQueuedOnceNotDropped() {
        var started = 0
        val r = CoalescingRefresh { started++; true }
        r.request()
        assertEquals(1, started)
        r.request()
        r.request() // several requests during one read collapse into one re-run
        assertEquals(1, started)
        r.finished()
        assertEquals(2, started)
        r.finished()
        assertEquals(2, started)
        r.request()
        assertEquals(3, started)
    }

    @Test
    fun refreshThatCouldNotStartDoesNotWedge() {
        var accept = false
        var started = 0
        val r = CoalescingRefresh { started++; accept }
        r.request() // executor shut down: not running
        r.request()
        assertEquals(2, started)
        accept = true
        r.request()
        assertEquals(3, started)
    }

    @Test
    fun liveStateNotifiesOnlySubscribedListeners() {
        var calls = 0
        val l: () -> Unit = { calls++ }
        val before = CompanionLiveState.currentVersion
        CompanionLiveState.subscribe(l)
        CompanionLiveState.changed()
        CompanionLiveState.unsubscribe(l)
        CompanionLiveState.changed()
        assertEquals(1, calls)
        assertEquals(before + 2, CompanionLiveState.currentVersion)
    }

    // ---- R-52: bounded write lock

    @Test
    fun stalledWriterMakesTheWaiterFailAndRunsOnStall() {
        var stalls = 0
        val lock = StallBoundedLock(stallMs = 100) { stalls++ }
        val holding = CountDownLatch(1)
        val release = CountDownLatch(1)
        val holder = Thread {
            lock.withLock {
                holding.countDown()
                release.await(5, TimeUnit.SECONDS)
            }
        }.apply { start() }
        assertTrue(holding.await(2, TimeUnit.SECONDS))
        val t0 = System.nanoTime()
        var threw = false
        try {
            lock.withLock { }
        } catch (_: SocketTimeoutException) {
            threw = true
        }
        val waitedMs = (System.nanoTime() - t0) / 1_000_000
        assertTrue(threw)
        assertEquals(1, stalls)
        assertTrue("waited $waitedMs ms", waitedMs in 90..2_000)
        release.countDown()
        holder.join(2_000)
        assertEquals(7, lock.withLock { 7 }) // usable again once released
    }

    @Test
    fun forcedTeardownRunsEvenWhenTheLockIsStuck() {
        val lock = StallBoundedLock(stallMs = 50) { }
        val holding = CountDownLatch(1)
        val release = CountDownLatch(1)
        val holder = Thread { lock.withLock { holding.countDown(); release.await(5, TimeUnit.SECONDS) } }.apply { start() }
        assertTrue(holding.await(2, TimeUnit.SECONDS))
        var ran = false
        lock.withLockOrForce { ran = true }
        assertTrue(ran)
        release.countDown()
        holder.join(2_000)
    }

    // ---- R-53: consent wait

    private class FakeScheduler {
        val tasks = mutableListOf<Pair<Long, Runnable>>()
        fun post(d: Long, r: Runnable) { tasks += d to r }
        fun cancel(r: Runnable) { tasks.removeAll { it.second === r } }
    }

    @Test
    fun consentThatCannotBeShownEndsAtOnce() {
        val s = FakeScheduler()
        val w = ConsentWait(post = s::post, cancel = s::cancel)
        assertEquals(StopReason.PermissionMissing, w.begin(promptShown = false) { })
        assertFalse(w.isWaiting)
        assertTrue(s.tasks.isEmpty())
    }

    @Test
    fun unansweredConsentTimesOutAndAnswerCancelsTheTimer() {
        val s = FakeScheduler()
        val w = ConsentWait(timeoutMs = 120_000, post = s::post, cancel = s::cancel)
        var timedOut = 0
        assertNull(w.begin(promptShown = true) { timedOut++ })
        assertEquals(120_000L, s.tasks.single().first)
        s.tasks.single().second.run()
        assertEquals(1, timedOut)
        assertFalse(w.isWaiting)

        assertNull(w.begin(promptShown = true) { timedOut++ })
        w.done()
        assertTrue(s.tasks.size == 1) // only the already-run task remains in the fake list
        assertFalse(w.isWaiting)
    }

    @Test
    fun promptCountsAsShownOnlyWhenPostedOrVisible() {
        assertFalse(ConsentWait.promptShown(notificationPosted = false, appVisible = false))
        assertTrue(ConsentWait.promptShown(notificationPosted = true, appVisible = false))
        assertTrue(ConsentWait.promptShown(notificationPosted = false, appVisible = true))
        assertEquals(ConsentWait.PROMPT_TIMEOUT_MS, 2L * 60 * 1000)
    }

    // ---- R-65: pairing accept timeout, blocking media take

    @Test
    fun acceptTimeoutIsTheTimeLeftAndNeverZero() {
        assertEquals(1, PairingServer.acceptTimeoutMs(0))
        assertEquals(1, PairingServer.acceptTimeoutMs(-5))
        assertEquals(119_500, PairingServer.acceptTimeoutMs(119_500))
        assertEquals(Int.MAX_VALUE, PairingServer.acceptTimeoutMs(Long.MAX_VALUE))
    }

    @Test
    fun pairingServerExpiresOnItsDeadlineWithoutPolling() {
        val done = CountDownLatch(1)
        var last: PairingServerState? = null
        val server = PairingServer(
            deviceName = "Test",
            ttlMs = 150,
            onPersist = { },
            onStateChanged = { s -> last = s; if (s !is PairingServerState.Listening) done.countDown() },
        ).start()
        val t0 = System.nanoTime()
        assertTrue(done.await(3, TimeUnit.SECONDS))
        val ms = (System.nanoTime() - t0) / 1_000_000
        assertEquals(PairingServerState.Expired, last)
        assertTrue("expired after $ms ms", ms < 1_500)
        server.close()
    }

    @Test
    fun pairingServerCloseEndsTheAcceptAtOnce() {
        val done = CountDownLatch(1)
        val server = PairingServer(
            deviceName = "Test",
            onPersist = { },
            onStateChanged = { s -> if (s is PairingServerState.Cancelled) done.countDown() },
        ).start()
        server.close()
        assertTrue(done.await(2, TimeUnit.SECONDS))
        server.join(2_000)
    }

    private fun chunk(flags: Int, pts: Long) = EncodedChunk(1, flags, pts, 2, 2, 0, ByteArray(4))

    @Test
    fun blockingTakeWakesOnOfferAndOnClose() {
        val q = MediaSendQueue()
        val got = CountDownLatch(1)
        var taken: EncodedChunk? = null
        val t = Thread { taken = q.take(); got.countDown() }.apply { start() }
        Thread.sleep(50)
        q.offer(chunk(MediaWire.FLAG_KEY, 1))
        assertTrue(got.await(2, TimeUnit.SECONDS))
        assertEquals(1L, taken?.ptsUs)
        t.join(1_000)

        val ended = CountDownLatch(1)
        var result: EncodedChunk? = chunk(0, 9)
        Thread { result = q.take(); ended.countDown() }.start()
        Thread.sleep(50)
        q.close()
        assertTrue(ended.await(2, TimeUnit.SECONDS))
        assertNull(result)
    }

    @Test
    fun senderStopsOnCloseWithoutAFrame() {
        val q = MediaSendQueue()
        val sender = MediaSender(q, write = { true }, onKeyframeNeeded = { }, name = "test-media-tx")
        sender.start()
        Thread.sleep(30)
        sender.close()
        // The thread is a daemon; just make sure close() returned and the queue refuses frames.
        assertFalse(q.offer(chunk(MediaWire.FLAG_KEY, 1)))
    }

    // ---- F-55: media count cache

    @Test
    fun mediaTotalAvoidsTheCountQueryWhenItCan() {
        var now = 0L
        var counts = 0
        val cache = MediaCountCache(ttlMs = 30_000, now = { now })
        val key = MediaCountCache.key(MediaCategory.Images, "")
        // First page, full: must count.
        assertEquals(500, cache.total(key, 0, 100, 100, null) { counts++; 500 })
        assertEquals(1, counts)
        // Next full pages reuse it.
        now = 1_000
        assertEquals(500, cache.total(key, 100, 100, 100, null) { counts++; 0 })
        assertEquals(500, cache.total(key, 200, 100, 100, null) { counts++; 0 })
        assertEquals(1, counts)
        // Last page: offset + rows, no query.
        assertEquals(450, cache.total(key, 400, 50, 100, null) { counts++; 0 })
        assertEquals(1, counts)
        // Provider-supplied totals win.
        assertEquals(77, cache.total(key, 100, 100, 100, 77) { counts++; 0 })
        assertEquals(1, counts)
    }

    @Test
    fun mediaTotalRecountsForOtherQueriesStaleEntriesAndFreshListings() {
        var now = 0L
        var counts = 0
        val cache = MediaCountCache(ttlMs = 30_000, now = { now })
        val images = MediaCountCache.key(MediaCategory.Images, "")
        val videos = MediaCountCache.key(MediaCategory.Videos, "")
        cache.total(images, 0, 100, 100, null) { counts++; 300 }
        assertEquals(1, counts)
        cache.total(videos, 100, 100, 100, null) { counts++; 900 }
        assertEquals(2, counts) // a different query never borrows a total
        now = 40_000
        cache.total(videos, 200, 100, 100, null) { counts++; 900 }
        assertEquals(3, counts) // stale
        cache.total(videos, 0, 100, 100, null) { counts++; 900 }
        assertEquals(4, counts) // a first page always counts
        // An empty page past the end cannot infer a total.
        cache.total(videos, 5_000, 0, 100, null) { counts++; 900 }
        assertEquals(5, counts)
        // An empty first page is exact: zero.
        assertEquals(0, cache.total(images, 0, 0, 100, null) { counts++; 1 })
        assertEquals(5, counts)
    }

    // ---- Task 15: one All Files Access predicate

    @Test
    fun everyAndroidIsAskedInItsOwnWayWhetherFilesAreOpen() {
        val never = { error("this Android does not have it") }
        for (sdk in listOf(30, 33, 36)) for (yes in listOf(true, false)) {
            assertEquals(yes, AndroidVfsBackend.allFilesAccess(sdk, { yes }, never, never))
        }
        assertTrue(AndroidVfsBackend.allFilesAccess(29, never, { true }, { true }))
        assertFalse("kept in its own corner", AndroidVfsBackend.allFilesAccess(29, never, { false }, { true }))
        assertFalse(AndroidVfsBackend.allFilesAccess(29, never, { true }, { false }))
        for (yes in listOf(true, false)) assertEquals(yes, AndroidVfsBackend.allFilesAccess(28, never, never, { yes }))
    }
}

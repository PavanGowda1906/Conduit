package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

class MediaSendQueueTest {
    private fun chunk(flags: Int, n: Long, len: Int = 8) = EncodedChunk(1, flags, n, 64, 64, 0, ByteArray(len))

    private fun drain(q: MediaSendQueue): List<Pair<Int, Long>> =
        generateSequence { q.take(0) }.map { it.flags to it.ptsUs }.toList()

    @Test
    fun overflowDropsDependentPFramesAndWaitsForTheNextIdr() {
        val q = MediaSendQueue(maxFrames = 4, maxBytes = Int.MAX_VALUE)
        q.offer(chunk(MediaWire.FLAG_CONFIG, 0))
        q.offer(chunk(MediaWire.FLAG_KEY, 1))
        q.offer(chunk(0, 2))
        q.offer(chunk(0, 3))
        // Full: P2 is dropped, which makes P3 undecodable; P4 is refused until an IDR arrives.
        assertFalse(q.offer(chunk(0, 4)))
        assertTrue(q.isAwaitingKeyframe)
        assertTrue(q.keyframeWanted())
        assertFalse(q.keyframeWanted())
        assertFalse(q.offer(chunk(0, 5)))
        assertTrue(q.offer(chunk(MediaWire.FLAG_KEY or MediaWire.FLAG_CONFIG, 6)))
        assertTrue(q.offer(chunk(0, 7)))
        assertEquals(
            listOf(MediaWire.FLAG_CONFIG to 0L, MediaWire.FLAG_KEY to 1L, (MediaWire.FLAG_KEY or MediaWire.FLAG_CONFIG) to 6L, 0 to 7L),
            drain(q),
        )
        assertEquals(4L, q.dropped)
    }

    @Test
    fun keepsPFramesThatFollowANewerIdr() {
        val q = MediaSendQueue(maxFrames = 5, maxBytes = Int.MAX_VALUE)
        q.offer(chunk(MediaWire.FLAG_KEY, 1))
        q.offer(chunk(0, 2))
        q.offer(chunk(MediaWire.FLAG_KEY, 3))
        q.offer(chunk(0, 4))
        q.offer(chunk(0, 5))
        q.offer(chunk(0, 6))
        assertEquals(listOf(MediaWire.FLAG_KEY to 1L, MediaWire.FLAG_KEY to 3L, 0 to 4L, 0 to 5L, 0 to 6L), drain(q))
        assertFalse(q.isAwaitingKeyframe)
    }

    @Test
    fun anIdrThatEvictsAnOlderIdrStillResynchronises() {
        // Making room for IDR3 drops P2 and P5 with nothing newer to resync from; IDR3 must clear
        // "awaiting keyframe" so P4 is kept.
        val q = MediaSendQueue(maxFrames = 3, maxBytes = Int.MAX_VALUE)
        q.offer(chunk(MediaWire.FLAG_KEY, 1))
        q.offer(chunk(0, 2))
        q.offer(chunk(0, 5))
        assertTrue(q.offer(chunk(MediaWire.FLAG_KEY, 3)))
        assertTrue(q.offer(chunk(0, 4)))
        assertFalse(q.isAwaitingKeyframe)
        assertEquals(listOf(MediaWire.FLAG_KEY to 1L, MediaWire.FLAG_KEY to 3L, 0 to 4L), drain(q))
    }

    @Test
    fun byteBudgetBoundsMemory() {
        val q = MediaSendQueue(maxFrames = 100, maxBytes = 64)
        q.offer(chunk(MediaWire.FLAG_KEY, 1, 30))
        for (n in 2L..20L) q.offer(chunk(0, n, 30))
        assertTrue(q.queuedBytes <= 64)
        q.offer(chunk(MediaWire.FLAG_KEY, 50, 60))
        assertTrue(q.queuedBytes <= 64)
        assertEquals(MediaWire.FLAG_KEY to 50L, drain(q).last())
    }

    @Test
    fun offerNeverBlocksWhileTheWriterIsStalled() {
        val release = CountDownLatch(1)
        val written = CopyOnWriteArrayList<Long>()
        val keyframes = AtomicInteger()
        val q = MediaSendQueue(maxFrames = 4, maxBytes = Int.MAX_VALUE)
        val sender = MediaSender(q, write = {
            release.await(5, TimeUnit.SECONDS)
            written += it.ptsUs
            true
        }, onKeyframeNeeded = { keyframes.incrementAndGet() })
        sender.start()
        val started = System.nanoTime()
        sender.offer(chunk(MediaWire.FLAG_KEY, 0))
        for (n in 1L..200L) sender.offer(chunk(if (n % 30 == 0L) MediaWire.FLAG_KEY else 0, n))
        val elapsedMs = TimeUnit.NANOSECONDS.toMillis(System.nanoTime() - started)
        assertTrue("offer blocked for $elapsedMs ms", elapsedMs < 1_000)
        assertTrue(q.size <= 4)
        assertTrue(keyframes.get() > 0)
        release.countDown()
        val deadline = System.currentTimeMillis() + 2_000
        while (q.size > 0 && System.currentTimeMillis() < deadline) Thread.sleep(5)
        sender.close()
        assertTrue(written.isNotEmpty())
        assertNull(q.take(0))
    }

    @Test
    fun failedWriteStopsTheSender() {
        val q = MediaSendQueue()
        val calls = AtomicInteger()
        val sender = MediaSender(q, write = { calls.incrementAndGet(); false }, onKeyframeNeeded = {})
        sender.start()
        sender.offer(chunk(MediaWire.FLAG_KEY, 1))
        val deadline = System.currentTimeMillis() + 2_000
        while (calls.get() == 0 && System.currentTimeMillis() < deadline) Thread.sleep(5)
        Thread.sleep(20)
        assertFalse(q.offer(chunk(MediaWire.FLAG_KEY, 2)))
        assertEquals(1, calls.get())
    }
}

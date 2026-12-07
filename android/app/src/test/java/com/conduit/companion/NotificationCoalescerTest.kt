package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Test

class NotificationCoalescerTest {
    private class Harness {
        var now = 0L
        val tasks = mutableListOf<Pair<Long, () -> Unit>>()
        val sent = mutableListOf<String>()
        val coalescer = NotificationCoalescer(
            clock = { now },
            schedule = { delay, task -> tasks += (now + delay) to task },
            sink = { sent += describe(it) },
        )

        fun advanceTo(t: Long) {
            while (true) {
                val next = tasks.filter { it.first <= t }.minByOrNull { it.first } ?: break
                tasks.remove(next)
                now = next.first
                next.second()
            }
            now = t
        }

        fun describe(e: NotificationEvent): String = when (e) {
            is NotificationEvent.Added -> "A:${e.record.key}:${e.record.title}"
            is NotificationEvent.Updated -> "U:${e.record.key}:${e.record.title}"
            is NotificationEvent.Removed -> "R:${e.ref.key}"
            is NotificationEvent.ListenerState -> "L:${e.bound}"
        }
    }

    private fun rec(key: String, title: String) = NotificationCodec.record(
        key = key, packageName = "p", appLabel = "App", id = 1, tag = null, postTimeMs = 0,
        isOngoing = false, isSensitive = false, title = title, text = "", actions = emptyList(),
    )

    private fun upd(key: String, title: String) = NotificationEvent.Updated(rec(key, title))

    @Test
    fun firstUpdateIsImmediateAndBurstCollapsesToNewest() {
        val h = Harness()
        h.coalescer.submit(upd("k", "1"))
        assertEquals(listOf("U:k:1"), h.sent)
        h.now = 50; h.coalescer.submit(upd("k", "2"))
        h.now = 100; h.coalescer.submit(upd("k", "3"))
        h.now = 200; h.coalescer.submit(upd("k", "4"))
        assertEquals(listOf("U:k:1"), h.sent)
        h.advanceTo(249)
        assertEquals(listOf("U:k:1"), h.sent)
        h.advanceTo(250)
        assertEquals(listOf("U:k:1", "U:k:4"), h.sent)
        assertEquals(0, h.coalescer.pendingCount)
    }

    @Test
    fun steadyProgressIsAtMostFourPerSecondPerKey() {
        val h = Harness()
        for (t in 0L until 1000L step 10) {
            h.advanceTo(t)
            h.coalescer.submit(upd("k", "$t"))
        }
        h.advanceTo(2000)
        val updates = h.sent.count { it.startsWith("U:k:") }
        // 1 leading push, then one per 250 ms window over the second, plus the trailing newest.
        assertEquals(5, updates)
        assertEquals("U:k:990", h.sent.last())
    }

    @Test
    fun addedAndRemovedAreImmediate() {
        val h = Harness()
        h.coalescer.submit(NotificationEvent.Added(rec("a", "x")))
        h.coalescer.submit(upd("k", "1"))
        h.now = 10; h.coalescer.submit(upd("k", "2"))
        h.coalescer.submit(NotificationEvent.Removed(NotificationRef("a", "p", 1, null)))
        assertEquals(listOf("A:a:x", "U:k:1", "R:a"), h.sent)
        h.advanceTo(300)
        assertEquals(listOf("A:a:x", "U:k:1", "R:a", "U:k:2"), h.sent)
    }

    @Test
    fun removedCancelsPendingUpdateForThatKey() {
        val h = Harness()
        h.coalescer.submit(upd("k", "1"))
        h.now = 10; h.coalescer.submit(upd("k", "2"))
        h.now = 20; h.coalescer.submit(NotificationEvent.Removed(NotificationRef("k", "p", 1, null)))
        h.advanceTo(1000)
        assertEquals(listOf("U:k:1", "R:k"), h.sent)
        assertEquals(0, h.coalescer.pendingCount)
    }

    @Test
    fun readdAfterRemoveStartsFresh() {
        val h = Harness()
        h.coalescer.submit(upd("k", "1"))
        h.now = 10; h.coalescer.submit(upd("k", "2"))
        h.now = 20; h.coalescer.submit(NotificationEvent.Removed(NotificationRef("k", "p", 1, null)))
        h.now = 30; h.coalescer.submit(NotificationEvent.Added(rec("k", "new")))
        h.now = 40; h.coalescer.submit(upd("k", "3"))
        h.advanceTo(1000)
        // The stale timer from before the removal must not send "2".
        assertEquals(listOf("U:k:1", "R:k", "A:k:new", "U:k:3"), h.sent)
    }

    @Test
    fun keysAreThrottledIndependently() {
        val h = Harness()
        h.coalescer.submit(upd("a", "1"))
        h.coalescer.submit(upd("b", "1"))
        h.now = 10; h.coalescer.submit(upd("a", "2"))
        assertEquals(listOf("U:a:1", "U:b:1"), h.sent)
        h.advanceTo(250)
        assertEquals(listOf("U:a:1", "U:b:1", "U:a:2"), h.sent)
    }

    @Test
    fun listenerStateFlushesPendingUpdatesFirst() {
        val h = Harness()
        h.coalescer.submit(upd("k", "1"))
        h.now = 10; h.coalescer.submit(upd("k", "2"))
        h.coalescer.submit(NotificationEvent.ListenerState(false))
        assertEquals(listOf("U:k:1", "U:k:2", "L:false"), h.sent)
        h.advanceTo(1000)
        assertEquals(3, h.sent.size)
    }

    @Test
    fun heldAlertingFlagSurvivesANewerNonAlertingUpdate() {
        val sent = mutableListOf<NotificationEvent>()
        var now = 0L
        val tasks = mutableListOf<() -> Unit>()
        val c = NotificationCoalescer(clock = { now }, schedule = { _, t -> tasks += t }, sink = { sent += it })
        c.submit(upd("k", "1"))
        now = 10
        c.submit(NotificationEvent.Updated(rec("k", "1").copy(isAlerting = true, postTimeMs = 10)))
        now = 20
        c.submit(NotificationEvent.Updated(rec("k", "1").copy(isAlerting = false, postTimeMs = 20)))
        now = 250
        tasks.forEach { it() }
        assertEquals(2, sent.size)
        val last = (sent[1] as NotificationEvent.Updated).record
        assertEquals(true, last.isAlerting)
        assertEquals(20L, last.postTimeMs)
    }
}

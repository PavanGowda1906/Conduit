package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import java.io.File
import java.nio.file.Files

class ScreenshotObserverBridgeTest {
    private val jpeg = byteArrayOf(0xFF.toByte(), 0xD8.toByte(), 0xFF.toByte(), 0xE0.toByte(), 0xFF.toByte(), 0xD9.toByte())

    private class FakePlatform : ScreenshotWatchPlatform {
        var baseline = ScreenshotBaseline(maxMediaId = 10, enabledAtMs = 1_000)
        var candidates: List<ScreenshotCandidate> = emptyList()
        var preview: ByteArray? = null
        var registrations = 0
        var closes = 0
        var onChange: (() -> Unit)? = null

        override fun register(onChange: () -> Unit): AutoCloseable {
            registrations++
            this.onChange = onChange
            return AutoCloseable {
                closes++
                if (this.onChange === onChange) this.onChange = null
            }
        }

        override fun captureBaseline(): ScreenshotBaseline = baseline

        override fun newCandidates(baseline: ScreenshotBaseline): List<ScreenshotCandidate> = candidates

        override fun preview(candidate: ScreenshotCandidate): ByteArray? = preview

        fun fire() {
            onChange?.invoke()
        }
    }

    private fun candidate(
        id: Long,
        relative: String? = "DCIM/Screenshots",
        name: String = "shot$id.png",
        pending: Boolean = false,
        takenMs: Long = 1_001,
    ) = ScreenshotCandidate(
        mediaId = id,
        relativePath = relative,
        vfsPath = "/$relative/$name",
        absolutePath = "/storage/emulated/0/$relative/$name",
        name = name,
        mime = "image/png",
        sizeBytes = 1_234,
        width = 1080,
        height = 2400,
        takenMs = takenMs,
        isPending = pending,
    )

    private fun waitFor(message: String, condition: () -> Boolean) {
        val deadline = System.currentTimeMillis() + 3_000
        while (System.currentTimeMillis() < deadline) {
            if (condition()) return
            Thread.sleep(10)
        }
        fail(message)
    }

    @Test
    fun registersOnlyWhileEnabledAndEmitsEachMediaIdOnce() {
        val root = Files.createTempDirectory("handoff-jail").toFile()
        val platform = FakePlatform().apply {
            preview = jpeg
            candidates = listOf(
                candidate(11),
                candidate(12, pending = true),
                candidate(13, relative = "DCIM/Camera", name = "IMG_1.jpg"),
                candidate(5),
                candidate(14, relative = "Pictures/Screenshots", name = "vivo.png"),
                candidate(15, relative = "DCIM/WhatsApp", name = "chat.png"),
                candidate(16, relative = "DCIM/100ANDRO", name = "DSC_0001.JPG"),
            )
        }
        val events = java.util.Collections.synchronizedList(mutableListOf<ScreenshotEvent>())
        val bridge = ScreenshotObserverBridge(platform, PathJail(root)) {
            events += it
            true
        }
        val owner = Any()
        try {
            assertFalse(bridge.isEnabledFor(owner))
            bridge.setScreenshotWatch(owner, true)
            assertTrue(bridge.isEnabledFor(owner))
            assertEquals(1, platform.registrations)

            waitFor("initial scan") { events.size == 4 }
            platform.fire()
            platform.fire()
            Thread.sleep(150)
            assertEquals(listOf(11L, 13L, 14L, 16L), events.map { it.mediaId })
            assertEquals("/DCIM/Screenshots/shot11.png", events[0].vfsPath)
            assertEquals("/DCIM/Camera/IMG_1.jpg", events[1].vfsPath)
            assertEquals(1080, events[0].width)

            bridge.setScreenshotWatch(owner, false)
            assertFalse(bridge.isEnabledFor(owner))
            assertEquals(1, platform.closes)
            // A late callback after stop must not emit.
            platform.fire()
            Thread.sleep(100)
            assertEquals(4, events.size)
        } finally {
            bridge.close()
            root.deleteRecursively()
        }
    }

    @Test
    fun scanFloorAdvancesSoEvictedIdsAreNeverReemitted() {
        val root = Files.createTempDirectory("handoff-jail").toFile()
        val platform = FakePlatform().apply {
            preview = jpeg
            candidates = (1L..100L).map { candidate(it) }
        }
        val events = java.util.Collections.synchronizedList(mutableListOf<ScreenshotEvent>())
        val bridge = ScreenshotObserverBridge(platform, PathJail(root)) {
            events += it
            true
        }
        try {
            bridge.setScreenshotWatch(Any(), true)
            waitFor("first scan") { events.size == 90 }
            // The 64-entry LRU has evicted the oldest ids, but the query floor advanced to 100,
            // so a duplicate MediaStore callback cannot resurface them.
            platform.fire()
            Thread.sleep(200)
            assertEquals(90, events.size)
            assertEquals(100L, events.last().mediaId)
        } finally {
            bridge.close()
            root.deleteRecursively()
        }
    }

    @Test
    fun newerOwnerReplacesWatcherAndStaleCloseDoesNotStopIt() {
        val root = Files.createTempDirectory("handoff-jail").toFile()
        val platform = FakePlatform().apply { preview = jpeg }
        val bridge = ScreenshotObserverBridge(platform, PathJail(root)) { true }
        val first = Any()
        val second = Any()
        try {
            bridge.setScreenshotWatch(first, true)
            bridge.setScreenshotWatch(second, true)
            assertEquals(2, platform.registrations)
            assertEquals(1, platform.closes)
            assertFalse(bridge.isEnabledFor(first))
            assertTrue(bridge.isEnabledFor(second))

            bridge.sessionClosed(first)
            assertEquals(1, platform.closes)
            assertTrue(bridge.isEnabledFor(second))

            bridge.sessionClosed(second)
            assertEquals(2, platform.closes)
            assertFalse(bridge.isEnabledFor(second))

            bridge.close()
            assertEquals(2, platform.closes)
        } finally {
            bridge.close()
            root.deleteRecursively()
        }
    }

    @Test
    fun rejectsEscapingPathAndInvalidPreview() {
        val root = Files.createTempDirectory("handoff-jail").toFile()
        val platform = FakePlatform().apply { preview = jpeg }
        val events = mutableListOf<ScreenshotEvent>()
        val bridge = ScreenshotObserverBridge(platform, PathJail(root)) {
            events += it
            true
        }
        try {
            platform.candidates = listOf(
                candidate(20).copy(vfsPath = "/Pictures/Screenshots/../Camera/evil.png"),
            )
            bridge.setScreenshotWatch(Any(), true)
            platform.fire()
            Thread.sleep(200)
            assertTrue(events.isEmpty())

            platform.candidates = listOf(candidate(21))
            platform.preview = byteArrayOf(1, 2, 3)
            platform.fire()
            Thread.sleep(200)
            assertTrue(events.isEmpty())

            platform.candidates = listOf(candidate(22))
            platform.preview = jpeg
            platform.fire()
            waitFor("valid preview") { events.size == 1 }
            assertEquals(22L, events.single().mediaId)
        } finally {
            bridge.close()
            root.deleteRecursively()
        }
    }

    // ---- R-57

    @Test
    fun observerCallbacksDoNotWaitOnTheBaselineQuery() {
        val root = Files.createTempDirectory("handoff-jail").toFile()
        val querying = java.util.concurrent.CountDownLatch(1)
        val release = java.util.concurrent.CountDownLatch(1)
        val platform = object : ScreenshotWatchPlatform {
            override fun register(onChange: () -> Unit): AutoCloseable = AutoCloseable { }
            override fun captureBaseline(): ScreenshotBaseline {
                querying.countDown()
                release.await(5, java.util.concurrent.TimeUnit.SECONDS)
                return ScreenshotBaseline(maxMediaId = 1, enabledAtMs = 1)
            }
            override fun newCandidates(baseline: ScreenshotBaseline): List<ScreenshotCandidate> = emptyList()
            override fun preview(candidate: ScreenshotCandidate): ByteArray? = null
        }
        val bridge = ScreenshotObserverBridge(platform, PathJail(root)) { true }
        val owner = Any()
        val enabling = Thread { bridge.setScreenshotWatch(owner, true) }.apply { start() }
        assertTrue(querying.await(2, java.util.concurrent.TimeUnit.SECONDS))
        val t0 = System.nanoTime()
        assertFalse(bridge.isEnabledFor(owner)) // takes the lock; must not block on the query
        val ms = (System.nanoTime() - t0) / 1_000_000
        assertTrue("lock waited $ms ms", ms < 500)
        release.countDown()
        enabling.join(2_000)
        assertTrue(bridge.isEnabledFor(owner))
        bridge.close()
        assertFalse(bridge.isEnabledFor(owner))
    }
}

package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

class BackgroundWorkTest {
    @Test
    fun runsTaskWhileExecutorIsAlive() {
        val executor = Executors.newSingleThreadExecutor()
        val done = CountDownLatch(1)
        assertTrue(BackgroundWork.tryExecute(executor) { done.countDown() })
        assertTrue(done.await(5, TimeUnit.SECONDS))
        executor.shutdown()
    }

    /** The 2026-12-04 crash: a refresh posted before onDestroy ran after statusReader.shutdown(). */
    @Test
    fun shutDownExecutorRejectsWithoutThrowing() {
        val executor = Executors.newSingleThreadExecutor()
        executor.shutdown()
        val ran = AtomicInteger()
        assertFalse(BackgroundWork.tryExecute(executor) { ran.incrementAndGet() })
        assertTrue(executor.awaitTermination(5, TimeUnit.SECONDS))
        assertEquals(0, ran.get())
    }
}

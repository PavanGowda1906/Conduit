package com.conduit.companion

import java.net.SocketTimeoutException
import java.util.concurrent.TimeUnit
import java.util.concurrent.locks.ReentrantLock

/**
 * R-52: the per-session write lock, with a bound on how long a writer waits for it. `soTimeout`
 * bounds only reads, so a peer that stops draining used to park every writer (including the
 * reader thread answering a PING) on this lock forever. A wait longer than [stallMs] means the
 * socket write in progress is stuck: [onStall] runs (it closes the socket streams, which also
 * unblocks the stuck writer) and the waiter gets a [SocketTimeoutException].
 *
 * Fair, so a control frame waiting behind a video frame gets the socket next.
 */
class StallBoundedLock(
    private val stallMs: Long = WRITE_STALL_MS,
    private val onStall: () -> Unit,
) {
    @PublishedApi
    internal val lock = ReentrantLock(true)

    /** Inline so callers can `return` from [block], as with `kotlin.concurrent.withLock`. */
    inline fun <T> withLock(block: () -> T): T {
        acquire()
        try {
            return block()
        } finally {
            lock.unlock()
        }
    }

    /** Takes the lock within [stallMs], or runs [onStall] and throws [SocketTimeoutException]. */
    @PublishedApi
    internal fun acquire() {
        val acquired = try {
            lock.tryLock(stallMs, TimeUnit.MILLISECONDS)
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
            throw java.io.InterruptedIOException("interrupted waiting to write")
        }
        if (!acquired) {
            runCatching { onStall() }
            throw SocketTimeoutException("write stalled for over $stallMs ms")
        }
    }

    /** For teardown: waits at most [stallMs]; runs [block] without the lock if it times out. */
    fun withLockOrForce(block: () -> Unit) {
        val acquired = runCatching { lock.tryLock(stallMs, TimeUnit.MILLISECONDS) }.getOrDefault(false)
        try {
            block()
        } finally {
            if (acquired) lock.unlock()
        }
    }

    companion object {
        /** Below the 15 s read timeout; a 256 KiB chunk needs ~2 s even at 1 Mbit/s. */
        const val WRITE_STALL_MS = 10_000L
    }
}

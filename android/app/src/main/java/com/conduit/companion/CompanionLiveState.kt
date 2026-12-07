package com.conduit.companion

import java.util.concurrent.CopyOnWriteArraySet
import java.util.concurrent.atomic.AtomicLong

/**
 * R-75: a process-wide "companion state changed" signal. The owners of state the UI shows (the
 * service, the pairing manager, the notification listener, the bridge) call [changed] where
 * they change it; the UI subscribes while it is visible and re-reads once per signal, instead of
 * guessing with timed re-reads. Listeners are held only between subscribe and unsubscribe, so a
 * destroyed activity is never called.
 */
object CompanionLiveState {
    private val version = AtomicLong(0)
    private val listeners = CopyOnWriteArraySet<() -> Unit>()

    /** Monotonic change counter (for tests and cheap "did anything change" checks). */
    val currentVersion: Long get() = version.get()

    fun changed() {
        version.incrementAndGet()
        for (l in listeners) runCatching { l() }
    }

    fun subscribe(listener: () -> Unit) {
        listeners += listener
    }

    fun unsubscribe(listener: () -> Unit) {
        listeners -= listener
    }

    internal val listenerCount: Int get() = listeners.size
}

/**
 * R-75: a read that is requested while another is in flight is queued (one re-run), never
 * dropped, so a read that sampled before the user's action cannot be the last one. Pure logic;
 * [start] launches one read and the caller reports its end with [finished].
 */
class CoalescingRefresh(private val start: () -> Boolean) {
    private var running = false
    private var again = false

    /** Asks for a read. Call on one thread (the main thread). */
    fun request() {
        if (running) {
            again = true
            return
        }
        running = start()
    }

    /** The read that [start] launched has finished; runs the queued one if any. */
    fun finished() {
        running = false
        if (again) {
            again = false
            request()
        }
    }
}

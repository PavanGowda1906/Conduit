package com.conduit.companion

/**
 * Throttles `notif.updated` pushes per notification key (HANDOFF Task 14): a progress
 * notification can re-post many times a second, and each re-post is a full record push.
 *
 * - `Added`, `Removed` and `ListenerState` go out at once.
 * - The first `Updated` for a key goes out at once; further `Updated` events for that key within
 *   [windowMs] of the last one sent are held, and only the newest is sent when the window ends
 *   (at most one push per key per window, and the last state always arrives).
 * - A `Removed` drops the pending `Updated` for its key, so a removed row is never resurrected.
 * - A `ListenerState` change first sends every pending `Updated`, so no update arrives after it.
 * - If a held update was flagged alerting (an identical re-post the Mac toasts) and a newer one
 *   replaces it inside the window, the sent record keeps `isAlerting`, so the alert is not lost.
 *
 * Not thread-safe: call every method, and run every scheduled task, on one thread (the push
 * executor). [clock] and [schedule] are injected so tests can drive time.
 */
class NotificationCoalescer(
    private val windowMs: Long = WINDOW_MS,
    private val clock: () -> Long,
    private val schedule: (delayMs: Long, task: () -> Unit) -> Unit,
    private val sink: (NotificationEvent) -> Unit,
) {
    private class KeyState(var lastSentMs: Long, var pending: NotificationEvent.Updated? = null)

    private val keys = LinkedHashMap<String, KeyState>()

    fun submit(event: NotificationEvent) {
        when (event) {
            is NotificationEvent.Added -> {
                keys.remove(event.record.key)
                sink(event)
            }
            is NotificationEvent.Removed -> {
                keys.remove(event.ref.key)
                sink(event)
            }
            is NotificationEvent.ListenerState -> {
                flushAll()
                keys.clear()
                sink(event)
            }
            is NotificationEvent.Updated -> update(event)
        }
    }

    /** Number of keys with a held update (for tests). */
    internal val pendingCount: Int get() = keys.values.count { it.pending != null }

    private fun update(event: NotificationEvent.Updated) {
        val key = event.record.key
        val now = clock()
        val state = keys[key]
        if (state == null || now - state.lastSentMs >= windowMs) {
            // A held update whose flush is late (should not happen on one thread) is superseded.
            val out = merge(state?.pending, event)
            keys[key] = KeyState(now)
            prune(now)
            sink(out)
            return
        }
        val hadPending = state.pending != null
        state.pending = merge(state.pending, event)
        if (!hadPending) {
            val delay = (state.lastSentMs + windowMs - now).coerceAtLeast(0)
            schedule(delay) { flush(key, state) }
        }
    }

    /** The newer update wins, but keeps an alerting flag the held one carried. */
    private fun merge(held: NotificationEvent.Updated?, next: NotificationEvent.Updated): NotificationEvent.Updated =
        if (held != null && held.record.isAlerting && !next.record.isAlerting) {
            NotificationEvent.Updated(next.record.copy(isAlerting = true))
        } else {
            next
        }

    private fun flush(key: String, state: KeyState) {
        // The key may have been removed, re-added or flushed since this was scheduled.
        if (keys[key] !== state) return
        val pending = state.pending ?: return
        state.pending = null
        state.lastSentMs = clock()
        sink(pending)
    }

    private fun flushAll() {
        val now = clock()
        for (state in keys.values) {
            val pending = state.pending ?: continue
            state.pending = null
            state.lastSentMs = now
            sink(pending)
        }
    }

    /** Forgets keys idle for a full window with nothing held, so the map stays small. */
    private fun prune(now: Long) {
        if (keys.size <= PRUNE_THRESHOLD) return
        val it = keys.values.iterator()
        while (it.hasNext()) {
            val s = it.next()
            if (s.pending == null && now - s.lastSentMs >= windowMs) it.remove()
        }
    }

    companion object {
        const val WINDOW_MS = 250L
        private const val PRUNE_THRESHOLD = 64
    }
}

package com.conduit.companion

import java.util.concurrent.Executors
import java.util.concurrent.ScheduledFuture
import java.util.concurrent.TimeUnit

/**
 * A USB pairing that waits for "Codes match" on the computer ([UsbPairing.PATH_HELD]). Until then it lives
 * here only: nothing is on disk, no listener knows the key, and the computer paired before keeps working. It is
 * wiped when it is refused, replaced, or [ttlMs] old.
 */
class HeldPairing(
    private val ttlMs: Long = TTL_MS,
    private val now: () -> Long = { System.nanoTime() / 1_000_000 },
    private val schedule: (Long, () -> Unit) -> () -> Unit = ::runLater,
) {
    private class Held(val creds: PairedCredentials, val deadlineMs: Long, val onEnd: () -> Unit) {
        var stopTimer: () -> Unit = {}
    }

    private val lock = Any()
    private var held: Held? = null

    /**
     * Keeps a copy of [creds] (the pairing server wipes its own). [onExpired] runs when nobody confirmed, [onEnd]
     * whenever it is no longer held: confirmed, refused, replaced or too old.
     */
    fun hold(creds: PairedCredentials, onEnd: () -> Unit = {}, onExpired: () -> Unit) {
        val next = Held(
            PairedCredentials(creds.sessionKey.copyOf(), creds.peerId, creds.deviceName, creds.sasCode),
            now() + ttlMs,
            onEnd,
        )
        synchronized(lock) {
            held?.let(::forget)
            held = next
            next.stopTimer = schedule(ttlMs) { if (dropExactly(next)) onExpired() }
        }
    }

    /** The pairing named [peerId], once; null when there is none or it is too old. The caller wipes it. */
    fun take(peerId: String): PairedCredentials? = synchronized(lock) {
        val h = held?.takeIf { it.creds.peerId == peerId } ?: return null
        held = null
        h.stopTimer()
        h.onEnd()
        if (now() < h.deadlineMs) return h.creds
        h.creds.wipe()
        null
    }

    /** Wipes the held pairing ([peerId] null: whichever it is). False when there was none. */
    fun drop(peerId: String? = null): Boolean = synchronized(lock) {
        val h = held?.takeIf { peerId == null || it.creds.peerId == peerId } ?: return false
        held = null
        forget(h)
        true
    }

    fun holds(peerId: String): Boolean = synchronized(lock) { held?.creds?.peerId == peerId }

    private fun dropExactly(h: Held): Boolean = synchronized(lock) {
        if (held !== h) return false
        held = null
        h.creds.wipe()
        h.onEnd()
        true
    }

    private fun forget(h: Held) {
        h.stopTimer()
        h.creds.wipe()
        h.onEnd()
    }

    companion object {
        /** Longer than the two minutes the computer gives its user, so its window always closes first. */
        const val TTL_MS = 150_000L

        private val timer by lazy {
            Executors.newSingleThreadScheduledExecutor { r -> Thread(r, "conduit-held-pairing").apply { isDaemon = true } }
        }

        private fun runLater(delayMs: Long, action: () -> Unit): () -> Unit {
            val f: ScheduledFuture<*> = timer.schedule(action, delayMs, TimeUnit.MILLISECONDS)
            return { f.cancel(false) }
        }
    }
}

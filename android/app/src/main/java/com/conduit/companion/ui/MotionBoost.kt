package com.conduit.companion.ui

/**
 * Task 15: holds the window's high refresh rate only while something moves. [boost] is called on
 * touch, on tab switches and when the shown status changes; after [lingerMs] with no boost the
 * window drops back to the system's default rate. Continuous decorations (the waiting screen's
 * PulseDot) never boost, so an idle screen no longer holds 120 Hz.
 *
 * Call on one thread (the main thread). [post] / [cancel] schedule the expiry check.
 */
class MotionBoost(
    private val lingerMs: Long = LINGER_MS,
    private val now: () -> Long,
    private val post: (delayMs: Long, task: Runnable) -> Unit,
    private val cancel: (Runnable) -> Unit,
    private val apply: (high: Boolean) -> Unit,
) {
    var isHigh = false
        private set
    private var until = 0L
    private var scheduled = false

    private val expiry = object : Runnable {
        override fun run() {
            scheduled = false
            val left = until - now()
            if (left > 0) {
                schedule(left)
            } else if (isHigh) {
                isHigh = false
                apply(false)
            }
        }
    }

    fun boost(durationMs: Long = lingerMs) {
        until = maxOf(until, now() + durationMs)
        if (!isHigh) {
            isHigh = true
            apply(true)
        }
        if (!scheduled) schedule(until - now())
    }

    /** Drops to the default rate now (the window is going away or into the background). */
    fun stop() {
        if (scheduled) cancel(expiry)
        scheduled = false
        until = 0L
        if (isHigh) {
            isHigh = false
            apply(false)
        }
    }

    private fun schedule(delayMs: Long) {
        scheduled = true
        post(delayMs.coerceAtLeast(1), expiry)
    }

    companion object {
        const val LINGER_MS = 1_500L
    }
}

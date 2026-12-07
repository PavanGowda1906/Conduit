package com.conduit.companion

/**
 * R-53: a stream waiting for the user on the phone (mirror consent, or the camera's "tap to
 * start" when Android refuses a background camera service) is bounded. If no prompt could be
 * shown at all the stream ends at once with `PermissionMissing`; otherwise it ends with
 * `ConsentDenied` when the prompt's lifetime passes unanswered (the prompt notification times out
 * after the same interval, and may also have been swiped away).
 *
 * Runs on the streamer's handler thread; [post] / [cancel] are that handler's.
 */
class ConsentWait(
    private val timeoutMs: Long = PROMPT_TIMEOUT_MS,
    private val post: (delayMs: Long, task: Runnable) -> Unit,
    private val cancel: (Runnable) -> Unit,
) {
    private var armed: Runnable? = null

    /**
     * Starts waiting. Returns the stop reason to finish with now, or null when the wait began
     * (then [onTimeout] runs after [timeoutMs] unless [done] is called first).
     */
    fun begin(promptShown: Boolean, onTimeout: () -> Unit): StopReason? {
        done()
        if (!promptShown) return StopReason.PermissionMissing
        val task = Runnable {
            armed = null
            onTimeout()
        }
        armed = task
        post(timeoutMs, task)
        return null
    }

    /** The user answered, the stream stopped, or it was replaced. */
    fun done() {
        armed?.let(cancel)
        armed = null
    }

    val isWaiting: Boolean get() = armed != null

    companion object {
        /** Matches the prompt notification's `setTimeoutAfter`. */
        const val PROMPT_TIMEOUT_MS = 2L * 60 * 1000

        /**
         * Whether the user can see a prompt: the heads-up notification was posted, or Conduit has
         * a visible activity (so the direct activity start was allowed). A successful
         * `startActivity` call alone proves nothing: background starts are dropped silently.
         */
        fun promptShown(notificationPosted: Boolean, appVisible: Boolean): Boolean = notificationPosted || appVisible
    }
}

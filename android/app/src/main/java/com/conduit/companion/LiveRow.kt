package com.conduit.companion

/** What something that runs on the phone is about. The numbers are the wire's (`conduit-protocol::notif::LiveKind`). */
enum class LiveKind(val code: Int) {
    OTHER(0), PROGRESS(1), TIMER(2), STOPWATCH(3), NAVIGATION(4), WORKOUT(5), LOCATION(6),
}

/**
 * An alert that tells how far something is: a download, a timer, a delivery, the way home. The computer shows these as one
 * line each and counts the clock itself, so a running timer sends nothing.
 */
data class LiveRow(
    val kind: LiveKind,
    /** How far it is, 0 to 1000; [UNDER_WAY] when the app only says that it goes on; null without a bar. */
    val permille: Int? = null,
    /** Phone clock, Unix ms: when a stopwatch began or a timer ends. Null without a clock. */
    val clockAtMs: Long? = null,
    val countsDown: Boolean = false,
    /** The few words an app gives for a narrow place ("5 min", "Gate 12"). */
    val short: String = "",
) {
    override fun toString() = "LiveRow(kind=$kind, bar=${permille != null}, clock=${clockAtMs != null}, short=${short.length})"

    companion object {
        const val UNDER_WAY = 0xFFFF
        const val FLAG_PROMOTED_ONGOING = 0x00040000

        private val KINDS = mapOf(
            "navigation" to LiveKind.NAVIGATION, "stopwatch" to LiveKind.STOPWATCH, "workout" to LiveKind.WORKOUT,
            "location_sharing" to LiveKind.LOCATION, "progress" to LiveKind.PROGRESS,
        )

        /**
         * Null for everything that only stays in the shade, such as "USB debugging" or a service's own row. Decided by what
         * the alert says of itself, never by the app's name.
         *
         * [max] is 0 without a bar. [whenMs] counts only with [showsClock]. [isPaused]: a clock that stands still,
         * which [short] words.
         */
        fun of(
            flags: Int, category: String?, isMedia: Boolean, isCall: Boolean,
            progress: Int, max: Int, isIndeterminate: Boolean,
            showsClock: Boolean, countsDown: Boolean, whenMs: Long, short: String, isPaused: Boolean = false,
        ): LiveRow? {
            if (isMedia || isCall || category == NotificationFilter.CATEGORY_CALL) return null
            val stays = NotificationFilter.isOngoing(flags)
            val bar = when {
                isIndeterminate -> UNDER_WAY
                max <= 0 -> null
                // Done: a finished download often keeps its full bar.
                progress >= max && !stays -> null
                else -> (progress.coerceIn(0, max) * 1000L / max).toInt()
            }
            val clock = whenMs.takeIf { showsClock && stays && it > 0 }
            val named = KINDS[category]?.takeIf { stays }
            val isPromoted = flags and FLAG_PROMOTED_ONGOING != 0
            val hasClock = clock != null || isPaused && stays
            if (bar == null && !hasClock && named == null && !isPromoted) return null
            val kind = named?.takeIf { it != LiveKind.PROGRESS || !hasClock } ?: when {
                hasClock && bar == null -> if (countsDown) LiveKind.TIMER else LiveKind.STOPWATCH
                bar != null -> LiveKind.PROGRESS
                else -> LiveKind.OTHER
            }
            return LiveRow(kind, bar, clock, clock != null && countsDown, Utf8.truncate(short.trim(), MAX_SHORT_LEN))
        }

        const val MAX_SHORT_LEN = 64

        /** "1:30", "1:02:05". */
        fun duration(ms: Long): String {
            val s = ms.coerceAtLeast(0) / 1000
            val (h, m) = s / 3600 to s / 60 % 60
            return if (h > 0) "%d:%02d:%02d".format(java.util.Locale.ROOT, h, m, s % 60) else "%d:%02d".format(java.util.Locale.ROOT, m, s % 60)
        }
    }
}

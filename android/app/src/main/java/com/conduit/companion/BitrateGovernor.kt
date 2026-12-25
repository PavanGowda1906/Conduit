package com.conduit.companion

/**
 * Keeps a wireless video stream live when the link cannot carry the bit rate the computer asked
 * for: quick cuts while encoded frames pile up in front of the socket, then small steps back to
 * the requested rate once it drains. Never above the request and never below a fifth of it, so
 * the picture gets softer for a moment instead of freezing. Pure; thread-safe.
 */
class BitrateGovernor(target: Int, private val clockMs: () -> Long) {
    private var target = EncoderSettings.clampBitrate(target)

    /** What the encoder should run at now. */
    @get:Synchronized
    var current = this.target
        private set

    private var lastCutMs = Long.MIN_VALUE / 2
    private var lastRaiseMs = Long.MIN_VALUE / 2
    private var lastPressureMs = Long.MIN_VALUE / 2

    private val floor: Int get() = maxOf(MediaWire.MIN_BITRATE, target / FLOOR_DIVISOR)

    /** The computer asked for [bps]; returns the rate to run at. A cut in force stays in force. */
    @Synchronized
    fun retarget(bps: Int): Int {
        val next = EncoderSettings.clampBitrate(bps)
        if (next != target) {
            current = if (current < target) minOf(current, next) else next
            target = next
            current = maxOf(current, floor)
        }
        return current
    }

    /** One frame was queued. Returns a new rate for the encoder, or null to leave it alone. */
    @Synchronized
    fun onFrameQueued(queued: Int, dropped: Boolean): Int? {
        val now = clockMs()
        if (dropped || queued >= PRESSURE_FRAMES) {
            lastPressureMs = now
            if (now - lastCutMs < CUT_INTERVAL_MS || current <= floor) return null
            lastCutMs = now
            current = maxOf(floor, (current * CUT_FACTOR).toInt())
            return current
        }
        if (current >= target || now - lastPressureMs < CALM_MS || now - lastRaiseMs < RAISE_INTERVAL_MS) return null
        lastRaiseMs = now
        current = minOf(target, current + maxOf(MIN_RAISE_BPS, target / RAISE_DIVISOR))
        return current
    }

    companion object {
        /** Frames waiting for the socket: 80 ms at 60 fps, 170 ms at 30 fps. */
        const val PRESSURE_FRAMES = 5
        const val CUT_INTERVAL_MS = 500L
        const val CUT_FACTOR = 0.7
        const val CALM_MS = 2_000L
        const val RAISE_INTERVAL_MS = 1_000L
        private const val FLOOR_DIVISOR = 5
        private const val RAISE_DIVISOR = 10
        private const val MIN_RAISE_BPS = 50_000
    }
}

/**
 * Merges keyframe requests: the first is served at once and any that follow within [minGapMs]
 * become one more at the end of the gap. A computer asking per lost frame would otherwise make
 * the encoder emit a run of large IDR frames on a link that is already behind. Thread-safe.
 */
class KeyframeThrottle(private val clockMs: () -> Long, private val minGapMs: Long = MIN_GAP_MS) {
    private var nextAllowedMs = Long.MIN_VALUE
    private var scheduled = false

    /** Milliseconds to wait before serving this request (0: now), or null: one is already due. */
    @Synchronized
    fun request(): Long? {
        if (scheduled) return null
        val now = clockMs()
        val wait = nextAllowedMs - now
        if (nextAllowedMs == Long.MIN_VALUE || wait <= 0) {
            nextAllowedMs = now + minGapMs
            return 0
        }
        scheduled = true
        return wait
    }

    /** The delayed request is being served now. */
    @Synchronized
    fun served() {
        scheduled = false
        nextAllowedMs = clockMs() + minGapMs
    }

    companion object {
        const val MIN_GAP_MS = 250L
    }
}

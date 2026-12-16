package com.conduit.companion

/**
 * Pure planner that turns a live pointer (down, moves, up) into a chain of continued
 * accessibility strokes (`GestureDescription.StrokeDescription.continueStroke`, API 26), so a drag
 * on the Mac moves the phone's content while it happens instead of arriving as one swipe.
 *
 * Rules it keeps (AOSP `GestureDescription` / `MotionEventInjector`):
 *  - every continued segment starts exactly where the previous one ended ([last]);
 *  - every segment lasts at least 1 ms;
 *  - segments are queued after the last scheduled event, so each one lasts about as long as the
 *    real time since the previous one, and the queue is never allowed to lag the pointer by more
 *    than [maxLagMs] (later segments shrink to 1 ms until it catches up);
 *  - a gesture that does not continue the chain cancels it, and so does a real finger on the
 *    phone: [onCancelled] breaks the chain and the next move starts a fresh stroke where it is;
 *  - the lift is 1 ms unless the caller asks for a hold: Android's VelocityTracker drops a
 *    fling when `ACTION_UP` comes more than 40 ms after the last move, and the Mac's Up always
 *    arrives a round trip after its last Move, so a longer lift would kill every flick.
 * Callers pass whole-pixel points: AOSP rounds touch points and requires a continued stroke to
 * start exactly where the last ended, which interpolation keeps exact only for integers.
 *
 * No Android types: [LiveInput] adapts [Segment] to `Path` + `StrokeDescription`.
 */
class StrokePlanner(
    private val maxSegmentMs: Long = 50,
    private val maxLagMs: Long = 120,
) {
    data class Point(val x: Float, val y: Float)

    /**
     * One stroke step. [continuesId] is the id of the segment it continues (null: a new stroke,
     * which cancels whatever chain is pending). [path] always starts at the previous end when
     * continuing.
     */
    data class Segment(
        val id: Long,
        val path: List<Point>,
        val durationMs: Long,
        val willContinue: Boolean,
        val continuesId: Long?,
    )

    private var nextId = 1L
    private var lastId: Long? = null
    private var chainStartId = 0L
    private var last: Point? = null
    private var lastDispatchMs = 0L
    /** When the injector will have played everything already handed to it. */
    private var scheduledUntilMs = 0L

    val isDown: Boolean get() = lastId != null

    fun down(p: Point, nowMs: Long): Segment {
        val id = nextId++
        chainStartId = id
        lastId = id
        last = p
        lastDispatchMs = nowMs
        scheduledUntilMs = nowMs + 1
        return Segment(id, listOf(p), 1, willContinue = true, continuesId = null)
    }

    /** Null when nothing moved. Starts a new stroke when the chain was cancelled. */
    fun move(points: List<Point>, nowMs: Long): Segment? {
        if (points.isEmpty()) return null
        val prev = lastId
        val from = last
        if (prev == null || from == null) {
            // The chain broke (a real touch, or a missed down): one fresh stroke from where the
            // pointer is now, held down for the moves that follow.
            val id = nextId++
            chainStartId = id
            lastId = id
            last = points.last()
            val duration = if (points.size == 1) 1L else minOf(maxSegmentMs, FRESH_STEP_MS * (points.size - 1))
            lastDispatchMs = nowMs
            scheduledUntilMs = nowMs + duration
            return Segment(id, points, duration, willContinue = true, continuesId = null)
        }
        val path = listOf(from) + points
        if (path.all { it == from }) return null
        return continueTo(prev, path, nowMs, willContinue = true)
    }

    /**
     * Lifts at [p]. [holdMs] keeps the finger still that long first (the wheel uses it so a lift
     * after movement never flings); the default 1 ms keeps a flick's velocity. Null when no
     * stroke is down (already lifted, or cancelled by the system).
     */
    fun up(p: Point, nowMs: Long, holdMs: Long = 1): Segment? {
        val prev = lastId ?: return null
        val from = last ?: return null
        val path = if (p == from) listOf(from) else listOf(from, p)
        val duration = holdMs.coerceAtLeast(1)
        scheduledUntilMs = maxOf(scheduledUntilMs, nowMs) + duration
        lastDispatchMs = nowMs
        val seg = Segment(nextId++, path, duration, willContinue = false, continuesId = prev)
        reset()
        return seg
    }

    /** Lifts at the last point. Null when nothing is down. */
    fun cancel(nowMs: Long): Segment? {
        val from = last ?: return null
        return up(from, nowMs)
    }

    /** The system cancelled segment [id]: a chain it belongs to is gone. */
    fun onCancelled(id: Long) {
        val current = lastId ?: return
        if (id in chainStartId..current) reset()
    }

    private fun continueTo(prev: Long, path: List<Point>, nowMs: Long, willContinue: Boolean): Segment {
        val elapsed = (nowMs - lastDispatchMs).coerceIn(1, maxSegmentMs)
        val lag = scheduledUntilMs - nowMs
        val duration = if (lag > maxLagMs) 1L else elapsed
        scheduledUntilMs = maxOf(scheduledUntilMs, nowMs) + duration
        lastDispatchMs = nowMs
        val id = nextId++
        lastId = id
        last = path.last()
        return Segment(id, path, duration, willContinue, continuesId = prev)
    }

    private fun reset() {
        lastId = null
        last = null
    }

    private companion object {
        /** Pace of a fresh multi-point stroke: about one 60 Hz frame per point. */
        const val FRESH_STEP_MS = 16L
    }
}

/**
 * Pure planner for a mouse wheel: each notch moves a held finger by the wheel's delta, as one
 * continued stroke, and the finger rests for [settleMs] and then [holdMs] more in place before
 * it lifts, so Android sees no fling (even if the injector is running behind) and the content
 * stops where the wheel stopped. A finger that would leave the safe area lifts the same way and
 * starts again from the anchor. Points are whole pixels.
 */
class WheelPlanner(
    private val strokes: StrokePlanner,
    private val width: Float,
    private val height: Float,
    private val edgeInset: Float = 0.12f,
    val settleMs: Long = 120,
    private val holdMs: Long = 60,
) {
    private var finger: StrokePlanner.Point? = null
    private var lastWheelMs = 0L

    /** Segments to dispatch now for one wheel step at [anchor] moving content by (dx, dy) px. */
    fun wheel(anchor: StrokePlanner.Point, dx: Float, dy: Float, nowMs: Long): List<StrokePlanner.Segment> {
        val out = ArrayList<StrokePlanner.Segment>(3)
        lastWheelMs = nowMs
        var at = finger
        if (at == null || !strokes.isDown) {
            at = safe(anchor)
            out += strokes.down(at, nowMs)
        }
        var next = whole(at.x + dx, at.y + dy)
        if (!inside(next)) {
            strokes.up(at, nowMs, holdMs)?.let { out += it }
            at = safe(anchor)
            out += strokes.down(at, nowMs)
            next = clampInside(whole(at.x + dx, at.y + dy))
        }
        strokes.move(listOf(next), nowMs)?.let { out += it }
        finger = next
        return out
    }

    /** Call [settleMs] after the last wheel step: lifts the resting finger (no fling). */
    fun settle(nowMs: Long): StrokePlanner.Segment? {
        val at = finger ?: return null
        if (nowMs - lastWheelMs < settleMs) return null
        finger = null
        return strokes.up(at, nowMs, holdMs)
    }

    /** A live pointer took over: forget the wheel finger. */
    fun abandon() {
        finger = null
    }

    private fun minX() = width * edgeInset
    private fun maxX() = width * (1 - edgeInset)
    private fun minY() = height * edgeInset
    private fun maxY() = height * (1 - edgeInset)

    private fun safe(p: StrokePlanner.Point) = whole(p.x.coerceIn(minX(), maxX()), p.y.coerceIn(minY(), maxY()))

    private fun whole(x: Float, y: Float) = StrokePlanner.Point(Math.round(x).toFloat(), Math.round(y).toFloat())

    private fun inside(p: StrokePlanner.Point) = p.x in 0f..(width - 1) && p.y in 0f..(height - 1)

    private fun clampInside(p: StrokePlanner.Point) = whole(p.x.coerceIn(0f, width - 1), p.y.coerceIn(0f, height - 1))
}

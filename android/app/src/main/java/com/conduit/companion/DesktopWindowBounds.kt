package com.conduit.companion

import java.util.concurrent.atomic.AtomicInteger
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

/**
 * Initial bounds for an app window opened on the PC Mode desktop. Passing explicit bounds makes
 * Android open the task as a resizable freeform window; without them vivo opens many apps
 * fullscreen (or letterboxed) on the virtual display.
 */
object DesktopWindowBounds {
    data class Box(val left: Int, val top: Int, val right: Int, val bottom: Int) {
        val width: Int get() = right - left
        val height: Int get() = bottom - top
    }

    /** Windows cascade through this many positions before starting over. */
    const val CASCADE_STEPS = 6

    /** Process-wide, so every launch path shares one cascade. */
    private val counter = AtomicInteger(0)

    /** The cascade index for the next window. Never negative; [next] wraps it. */
    fun nextIndex(): Int = counter.getAndIncrement() and Int.MAX_VALUE

    /**
     * Half the desktop width and 72% of its height, cascading by [stepPx] per launch, always
     * fully on the desktop. Sizes are pixels of the virtual display.
     */
    fun next(desktopWidth: Int, desktopHeight: Int, index: Int, stepPx: Int): Box {
        require(desktopWidth > 0 && desktopHeight > 0) { "empty desktop" }
        val w = max((desktopWidth * 0.5).roundToInt(), min(desktopWidth, 480))
        val h = max((desktopHeight * 0.72).roundToInt(), min(desktopHeight, 480))
        val step = Math.floorMod(index, CASCADE_STEPS) * max(stepPx, 0)
        val left = min((desktopWidth * 0.12).roundToInt() + step, desktopWidth - w)
        val top = min((desktopHeight * 0.06).roundToInt() + step, desktopHeight - h)
        return Box(max(left, 0), max(top, 0), max(left, 0) + w, max(top, 0) + h)
    }

    /**
     * Requested bounds moved fully onto the desktop. A side longer than the desktop shrinks to it;
     * a side shorter than [minSide] grows to [minSide] (or to the desktop, if that is smaller).
     * `null` for an empty desktop or an empty or inverted rectangle.
     */
    fun fit(
        left: Int,
        top: Int,
        right: Int,
        bottom: Int,
        desktopWidth: Int,
        desktopHeight: Int,
        minSide: Int = 320,
    ): Box? {
        if (desktopWidth <= 0 || desktopHeight <= 0 || right <= left || bottom <= top) return null
        val w = fitSide(right.toLong() - left, desktopWidth, minSide)
        val h = fitSide(bottom.toLong() - top, desktopHeight, minSide)
        val l = left.coerceIn(0, desktopWidth - w)
        val t = top.coerceIn(0, desktopHeight - h)
        return Box(l, t, l + w, t + h)
    }

    private fun fitSide(requested: Long, desktop: Int, minSide: Int): Int {
        val lower = min(max(minSide, 1), desktop)
        return requested.coerceIn(lower.toLong(), desktop.toLong()).toInt()
    }
}

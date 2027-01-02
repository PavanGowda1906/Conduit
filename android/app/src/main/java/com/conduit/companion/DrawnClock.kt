package com.conduit.companion

import android.app.Notification
import android.content.Context
import android.content.ContextWrapper
import android.os.SystemClock
import android.util.AttributeSet
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.Chronometer
import android.widget.TextView
import java.util.concurrent.ConcurrentHashMap

/** A clock on an alert that tells nothing of it in its own fields. */
internal class AlertClock(
    /** Unix ms: when a stopwatch began or a timer ends. Null while it stands still. */
    val atMs: Long?,
    /** What it shows while it stands still. */
    val stoppedMs: Long?,
    val countsDown: Boolean,
    /** The words beside it. */
    val words: String = "",
)

/**
 * Android's own clock app, and others, draw their timer in a layout of their own and leave the alert's fields empty. The
 * layout is built here as the phone's shade builds it, never shown, and its `Chronometer` is asked.
 */
internal object DrawnClock {
    /** Layouts without a clock, or that can't be built ("package/number"): a speed meter posts every second, and is looked at once. */
    private val without: MutableSet<String> = ConcurrentHashMap.newKeySet()

    fun of(context: Context, packageName: String, n: Notification, postedAtMs: Long): AlertClock? {
        @Suppress("DEPRECATION") val views = n.contentView ?: n.bigContentView ?: return null
        val layout = "$packageName/${views.layoutId}"
        if (layout in without) return null
        val clocks = ArrayList<AskedChronometer>()
        // Another app's layout: whatever it breaks (a class that is missing here, one nested without end) breaks only this line.
        val root = try {
            views.apply(Inflating(context, clocks), null)
        } catch (_: Throwable) {
            null
        }
        if (root == null || clocks.isEmpty()) {
            if (without.size < MAX_LAYOUTS) without += layout
            return null
        }
        val clock = clocks.firstOrNull { it.visibility == View.VISIBLE } ?: return null
        val at = clock.base - SystemClock.elapsedRealtime() + System.currentTimeMillis()
        val isRunning = clock.isStarted()
        val stopped = if (clock.isCountDown) at - postedAtMs else postedAtMs - at
        return AlertClock(at.takeIf { isRunning }, stopped.takeIf { !isRunning }, clock.isCountDown, words(root).orEmpty())
    }

    private fun words(v: View): String? = when {
        v.visibility != View.VISIBLE || v is Chronometer -> null
        v is TextView -> v.text?.toString()?.trim()?.takeIf { it.isNotEmpty() }
        v is ViewGroup -> (0 until v.childCount).firstNotNullOfOrNull { words(v.getChildAt(it)) }
        else -> null
    }

    private const val MAX_LAYOUTS = 500

    /** Says whether it runs: Android tells only a listener, and only of one that is on the screen. */
    private class AskedChronometer(context: Context, attrs: AttributeSet?) : Chronometer(context, attrs) {
        override fun isShown() = true

        fun isStarted(): Boolean {
            var ticks = false
            setOnChronometerTickListener { ticks = true }
            dispatchWindowVisibilityChanged(View.VISIBLE)
            dispatchWindowVisibilityChanged(View.GONE)
            setOnChronometerTickListener(null)
            return ticks
        }
    }

    private class Inflating(context: Context, private val clocks: MutableList<AskedChronometer>) : ContextWrapper(context) {
        private val inflater = LayoutInflater.from(context).cloneInContext(this).apply {
            factory2 = object : LayoutInflater.Factory2 {
                override fun onCreateView(parent: View?, name: String, context: Context, attrs: AttributeSet) = onCreateView(name, context, attrs)
                override fun onCreateView(name: String, context: Context, attrs: AttributeSet): View? =
                    if (name == "Chronometer" || name == "android.widget.Chronometer") AskedChronometer(context, attrs).also(clocks::add) else null
            }
        }

        override fun getSystemService(name: String): Any? = if (name == LAYOUT_INFLATER_SERVICE) inflater else super.getSystemService(name)
    }
}

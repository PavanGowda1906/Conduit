package com.conduit.companion

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/**
 * Takes the look of the PC Mode desktop from the computer (see [DesktopStyle]). The manifest guards it
 * with DUMP, so only the adb shell can send it. A broadcast instead of an extra of the activity:
 * delivering an intent to the desktop brings it to the front and hides every window.
 */
class DesktopStyleReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != DesktopStyle.ACTION) return
        val display = if (intent.hasExtra(DesktopStyle.EXTRA_DISPLAY)) intent.getIntExtra(DesktopStyle.EXTRA_DISPLAY, 0) else null
        DesktopStyle.parse(display, intent.getStringExtra(DesktopStyle.EXTRA_COLORS))?.let(DesktopStyles::set)
    }
}

/** The last look the computer asked for. In memory only: every PC Mode session has a new display id. Main thread. */
internal object DesktopStyles {
    private var latest: DesktopStyle? = null
    private val listeners = LinkedHashSet<() -> Unit>()

    fun set(style: DesktopStyle) {
        if (latest == style) return
        latest = style
        listeners.toList().forEach { it() }
    }

    /** The look of the desktop on [displayId]; `null` is the first one, with clock and pill. */
    fun of(displayId: Int): DesktopStyle? = latest?.takeIf { it.displayId == displayId }

    fun listen(l: () -> Unit) {
        listeners += l
    }

    fun unlisten(l: () -> Unit) {
        listeners -= l
    }
}

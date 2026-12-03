package com.conduit.companion

import android.content.Context
import android.hardware.display.DisplayManager
import android.view.Display
import android.view.Surface

/**
 * Current size of the default display in its present rotation, in the pixels that both
 * `VirtualDisplay` capture and accessibility gestures use. Built from `Display.Mode` (the active
 * resolution, which follows the user's resolution setting) and `Display.getRotation()`, so it
 * works from a service context without `WindowManager` or deprecated metrics.
 */
object ScreenGeometry {
    fun size(context: Context): EncoderSettings.Size {
        val dm = context.getSystemService(DisplayManager::class.java)
        val d = dm?.getDisplay(Display.DEFAULT_DISPLAY) ?: return EncoderSettings.Size(1080, 2400)
        val mode = d.mode
        return oriented(mode.physicalWidth, mode.physicalHeight, d.rotation)
    }

    /** Pure: swaps the natural-orientation mode size when the display is rotated 90 / 270. */
    fun oriented(naturalWidth: Int, naturalHeight: Int, rotation: Int): EncoderSettings.Size {
        val w = naturalWidth.coerceAtLeast(1)
        val h = naturalHeight.coerceAtLeast(1)
        return if (rotation == Surface.ROTATION_90 || rotation == Surface.ROTATION_270) {
            EncoderSettings.Size(h, w)
        } else {
            EncoderSettings.Size(w, h)
        }
    }
}

package com.conduit.companion.ui

import android.app.Activity
import android.os.Build
import android.provider.Settings
import android.view.Display
import androidx.compose.animation.core.FiniteAnimationSpec
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.runtime.Composable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.staticCompositionLocalOf

/**
 * Material 3 Expressive spring tokens, identical to the macOS `MotionTokens` (stiffness k,
 * damping ratio ζ; the Mac derives c = 2ζ√k for the same curve). Compose drives springs from the
 * display's vsync clock using elapsed time, so the same motion runs at 60, 90, 120 or 144 Hz
 * without any frame-count assumptions.
 */
object PixelMotion {
    /** Tile press / morph, switch thumb, chips, pill expansion. */
    fun <T> fastSpatial(): FiniteAnimationSpec<T> = spatial(stiffness = 800f, ratio = 0.6f)

    /** Nav pill glide, card insertion / recoil, FAB expand. */
    fun <T> defaultSpatial(): FiniteAnimationSpec<T> = spatial(stiffness = 380f, ratio = 0.8f)

    /** Tab content transitions, sheets. */
    fun <T> slowSpatial(): FiniteAnimationSpec<T> = spatial(stiffness = 200f, ratio = 0.8f)

    /** Hover / press overlays, outlined ↔ filled icon swaps. */
    fun <T> fastEffects(): FiniteAnimationSpec<T> = spring(Spring.DampingRatioNoBouncy, 3800f)

    /** Active fills, theme transitions. */
    fun <T> defaultEffects(): FiniteAnimationSpec<T> = spring(Spring.DampingRatioNoBouncy, 1600f)

    /** Large cross-fades. */
    fun <T> slowEffects(): FiniteAnimationSpec<T> = spring(Spring.DampingRatioNoBouncy, 800f)

    /** Set from [DisplayMotion.reduceMotion]; spatial springs stop overshooting when true. */
    @Volatile
    var reduceMotion: Boolean = false

    private fun <T> spatial(stiffness: Float, ratio: Float): FiniteAnimationSpec<T> =
        spring(if (reduceMotion) Spring.DampingRatioNoBouncy else ratio, stiffness)
}

/** Reduce-motion and refresh-rate helpers for companion activities. */
object DisplayMotion {
    /** "Remove animations" (animator duration scale 0) counts as reduce motion. */
    fun reduceMotion(activity: Activity): Boolean {
        val scale = Settings.Global.getFloat(activity.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f)
        return scale == 0f
    }

    /**
     * Asks for the display's fastest refresh rate at the current resolution (90 / 120 / 144 Hz…)
     * while this window is visible. Many phones (vivo, Xiaomi, OPPO) keep apps at 60 Hz unless
     * the window asks, and springs then visibly step. The system can still lower the rate when idle.
     */
    fun preferHighRefreshRate(activity: Activity) {
        val display: Display = (if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) activity.display else null)
            ?: @Suppress("DEPRECATION") activity.windowManager.defaultDisplay
        val current = display.mode
        val best = display.supportedModes
            .filter { it.physicalWidth == current.physicalWidth && it.physicalHeight == current.physicalHeight }
            .maxByOrNull { it.refreshRate } ?: return
        val attrs = activity.window.attributes
        attrs.preferredDisplayModeId = best.modeId
        attrs.preferredRefreshRate = best.refreshRate
        activity.window.attributes = attrs
        if (Build.VERSION.SDK_INT >= 35) {
            // Android 15+ frame-rate voting: keep touch boost so flings and springs start fast.
            activity.window.setFrameRateBoostOnTouchEnabled(true)
        }
    }

    /** Highest refresh rate the current display mode family supports (for the About row). */
    fun maxRefreshRate(activity: Activity): Float {
        val display: Display = (if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) activity.display else null)
            ?: @Suppress("DEPRECATION") activity.windowManager.defaultDisplay
        return display.supportedModes.maxOfOrNull { it.refreshRate } ?: display.refreshRate
    }
}

/** Whether continuous decorations (pulses) may animate. */
val LocalReduceMotion = staticCompositionLocalOf { false }

@Composable
@ReadOnlyComposable
fun reduceMotion(): Boolean = LocalReduceMotion.current

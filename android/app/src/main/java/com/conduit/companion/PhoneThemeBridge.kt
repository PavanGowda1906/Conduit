package com.conduit.companion

import android.app.WallpaperColors
import android.app.WallpaperManager
import android.content.ComponentCallbacks
import android.content.Context
import android.content.res.Configuration
import android.os.Build
import android.os.Handler
import android.os.Looper
import androidx.annotation.RequiresApi

/**
 * Reads the Material You system palette (Android 12+) and reports changes, so the Mac can theme
 * itself from the phone. Changes are detected through configuration changes (the system applies
 * a new palette as a resource overlay) and wallpaper color changes, debounced so one theme switch
 * produces one push. Reads only public `android.R.color.system_*` resources; no permissions.
 */
class PhoneThemeBridge(context: Context, private val onChange: (PhoneTheme) -> Unit) {
    private val app = context.applicationContext
    private val main = Handler(Looper.getMainLooper())
    private val recheck = Runnable { publishIfChanged() }
    private var started = false

    @Volatile
    private var last: PhoneTheme? = null

    private val callbacks = object : ComponentCallbacks {
        override fun onConfigurationChanged(newConfig: Configuration) = scheduleRecheck()

        @Deprecated("Required by ComponentCallbacks")
        override fun onLowMemory() = Unit
    }

    private val wallpaperListener = WallpaperManager.OnColorsChangedListener { _: WallpaperColors?, _: Int ->
        scheduleRecheck()
    }

    /** Current palette; cheap (65 resource lookups), safe from any thread. */
    fun current(): PhoneTheme = read(app)

    fun start() {
        main.post {
            if (started) return@post
            started = true
            last = current()
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                app.registerComponentCallbacks(callbacks)
                runCatching { WallpaperManager.getInstance(app).addOnColorsChangedListener(wallpaperListener, main) }
            }
        }
    }

    fun stop() {
        main.post {
            if (!started) return@post
            started = false
            main.removeCallbacks(recheck)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                runCatching { app.unregisterComponentCallbacks(callbacks) }
                runCatching { WallpaperManager.getInstance(app).removeOnColorsChangedListener(wallpaperListener) }
            }
        }
    }

    private fun scheduleRecheck() {
        // The overlay with the new palette lands a moment after the wallpaper / style change.
        main.removeCallbacks(recheck)
        main.postDelayed(recheck, RECHECK_DELAY_MS)
    }

    private fun publishIfChanged() {
        val now = current()
        if (now == last) return
        last = now
        onChange(now)
    }

    companion object {
        /** The phone's palette right now, without registering for changes. */
        fun read(context: Context): PhoneTheme {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return PhoneTheme.UNAVAILABLE
            return runCatching { readColors(context) }.getOrDefault(PhoneTheme.UNAVAILABLE)
        }

        @RequiresApi(Build.VERSION_CODES.S)
        private fun readColors(context: Context): PhoneTheme {
            val res = context.resources
            return PhoneTheme.of(IntArray(PhoneTheme.COLORS) { res.getColor(COLOR_IDS[it], null) })
        }

        private const val RECHECK_DELAY_MS = 750L

        /** Palette-major: accent1, accent2, accent3, neutral1, neutral2 × tones 0…1000. */
        @RequiresApi(Build.VERSION_CODES.S)
        private val COLOR_IDS = intArrayOf(
            android.R.color.system_accent1_0, android.R.color.system_accent1_10, android.R.color.system_accent1_50,
            android.R.color.system_accent1_100, android.R.color.system_accent1_200, android.R.color.system_accent1_300,
            android.R.color.system_accent1_400, android.R.color.system_accent1_500, android.R.color.system_accent1_600,
            android.R.color.system_accent1_700, android.R.color.system_accent1_800, android.R.color.system_accent1_900,
            android.R.color.system_accent1_1000,
            android.R.color.system_accent2_0, android.R.color.system_accent2_10, android.R.color.system_accent2_50,
            android.R.color.system_accent2_100, android.R.color.system_accent2_200, android.R.color.system_accent2_300,
            android.R.color.system_accent2_400, android.R.color.system_accent2_500, android.R.color.system_accent2_600,
            android.R.color.system_accent2_700, android.R.color.system_accent2_800, android.R.color.system_accent2_900,
            android.R.color.system_accent2_1000,
            android.R.color.system_accent3_0, android.R.color.system_accent3_10, android.R.color.system_accent3_50,
            android.R.color.system_accent3_100, android.R.color.system_accent3_200, android.R.color.system_accent3_300,
            android.R.color.system_accent3_400, android.R.color.system_accent3_500, android.R.color.system_accent3_600,
            android.R.color.system_accent3_700, android.R.color.system_accent3_800, android.R.color.system_accent3_900,
            android.R.color.system_accent3_1000,
            android.R.color.system_neutral1_0, android.R.color.system_neutral1_10, android.R.color.system_neutral1_50,
            android.R.color.system_neutral1_100, android.R.color.system_neutral1_200, android.R.color.system_neutral1_300,
            android.R.color.system_neutral1_400, android.R.color.system_neutral1_500, android.R.color.system_neutral1_600,
            android.R.color.system_neutral1_700, android.R.color.system_neutral1_800, android.R.color.system_neutral1_900,
            android.R.color.system_neutral1_1000,
            android.R.color.system_neutral2_0, android.R.color.system_neutral2_10, android.R.color.system_neutral2_50,
            android.R.color.system_neutral2_100, android.R.color.system_neutral2_200, android.R.color.system_neutral2_300,
            android.R.color.system_neutral2_400, android.R.color.system_neutral2_500, android.R.color.system_neutral2_600,
            android.R.color.system_neutral2_700, android.R.color.system_neutral2_800, android.R.color.system_neutral2_900,
            android.R.color.system_neutral2_1000,
        )
    }
}

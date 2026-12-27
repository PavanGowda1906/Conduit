package com.conduit.companion

import android.app.Activity
import android.os.Build
import android.os.Bundle

/**
 * Launch-with-bounds trampoline for PC Mode. The Mac starts it on the PC Mode display with a
 * package and optional bounds (see [DesktopLaunchRequest]), from the App Drawer or a pinned
 * taskbar app. It opens that app's launcher activity on the same display with
 * `ActivityOptions.setLaunchBounds` ([DesktopLauncher]), so the task becomes a resizable freeform window. vivo honours
 * launch bounds only while the display is in freeform mode, and a plain shell launch without them
 * opens apps fullscreen, with File Manager letterboxed (probe CP2-3).
 *
 * This is a separate translucent activity because delivering an intent to the singleTask home
 * [DesktopActivity] brings the desktop to the front and hides every freeform window (probe P6c).
 * The manifest guards it with DUMP, so only the adb shell and the system can start it. It shows
 * nothing, logs nothing and finishes at once.
 */
class DesktopLaunchActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Any failure only drops this launch; an uncaught exception would kill the companion process.
        runCatching { launch() }
        finishSilently()
    }

    private fun launch() {
        val request = DesktopLaunchRequest.parse(
            packageName = intent.getStringExtra(DesktopLaunchRequest.EXTRA_PACKAGE),
            left = intExtra(DesktopLaunchRequest.EXTRA_LEFT),
            top = intExtra(DesktopLaunchRequest.EXTRA_TOP),
            right = intExtra(DesktopLaunchRequest.EXTRA_RIGHT),
            bottom = intExtra(DesktopLaunchRequest.EXTRA_BOTTOM),
            ownPackage = packageName,
        ) ?: return
        DesktopLauncher(this).open(request)
    }

    /**
     * An int extra, or `null` when it is absent. A present extra of another type reads as
     * `Int.MIN_VALUE`, which [DesktopLaunchRequest.parse] refuses as out of range.
     */
    private fun intExtra(name: String): Int? =
        if (intent.hasExtra(name)) intent.getIntExtra(name, Int.MIN_VALUE) else null

    @Suppress("DEPRECATION")
    private fun finishSilently() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            overrideActivityTransition(Activity.OVERRIDE_TRANSITION_CLOSE, 0, 0)
            finish()
        } else {
            finish()
            overridePendingTransition(0, 0)
        }
    }
}

package com.conduit.companion

import android.app.Activity
import android.app.ActivityOptions
import android.content.ComponentName
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.pm.PackageManager
import android.content.pm.ResolveInfo
import android.graphics.Rect
import android.os.Build
import android.os.Bundle
import android.util.DisplayMetrics
import android.view.Display

/**
 * Launch-with-bounds trampoline for PC Mode. The Mac starts it on the PC Mode display with a
 * package and optional bounds (see [DesktopLaunchRequest]), from the App Drawer or a pinned
 * taskbar app. It opens that app's launcher activity on the same display with
 * `ActivityOptions.setLaunchBounds`, so the task becomes a resizable freeform window. vivo honours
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
        val displayId = currentDisplayId()
        // Never open freeform windows on the phone's own screen.
        if (displayId == Display.DEFAULT_DISPLAY) return
        val desktop = displayBounds()
        if (desktop.width() <= 0 || desktop.height() <= 0) return
        val target = launcherActivity(request.packageName) ?: return

        val step = (40 * resources.displayMetrics.density).toInt()
        val b = DesktopLaunchRequest.resolveBounds(
            request,
            desktop.width(),
            desktop.height(),
            DesktopWindowBounds.nextIndex(),
            step,
        )
        // No setPackage: the Mac focuses windows with this same intent shape, so Android brings the
        // existing task to the front instead of stacking a second root activity.
        val appIntent = Intent(Intent.ACTION_MAIN)
            .addCategory(Intent.CATEGORY_LAUNCHER)
            .setComponent(ComponentName(target.packageName, target.name))
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        val options = ActivityOptions.makeBasic()
            .setLaunchDisplayId(displayId)
            .setLaunchBounds(Rect(b.left, b.top, b.right, b.bottom))
        startActivity(appIntent, options.toBundle())
    }

    /**
     * An int extra, or `null` when it is absent. A present extra of another type reads as
     * `Int.MIN_VALUE`, which [DesktopLaunchRequest.parse] refuses as out of range.
     */
    private fun intExtra(name: String): Int? =
        if (intent.hasExtra(name)) intent.getIntExtra(name, Int.MIN_VALUE) else null

    @Suppress("DEPRECATION")
    private fun currentDisplayId(): Int =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            display?.displayId ?: Display.DEFAULT_DISPLAY
        } else {
            windowManager.defaultDisplay.displayId
        }

    /** The whole display. This activity's own window may be a small freeform box. */
    @Suppress("DEPRECATION")
    private fun displayBounds(): Rect =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            windowManager.maximumWindowMetrics.bounds
        } else {
            val metrics = DisplayMetrics()
            windowManager.defaultDisplay.getRealMetrics(metrics)
            Rect(0, 0, metrics.widthPixels, metrics.heightPixels)
        }

    /** The package's launcher activity, or `null` when it has none. */
    @Suppress("DEPRECATION")
    private fun launcherActivity(pkg: String): ActivityInfo? {
        val pm = packageManager
        val query = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER).setPackage(pkg)
        val best: ResolveInfo? = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            pm.resolveActivity(query, PackageManager.ResolveInfoFlags.of(0))
        } else {
            pm.resolveActivity(query, 0)
        }
        val direct = best?.activityInfo
        if (direct != null && direct.packageName == pkg) return direct
        // A package with several launcher activities resolves to the system chooser. Take the
        // first one instead, as PackageManager.getLaunchIntentForPackage does.
        val all: List<ResolveInfo> = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            pm.queryIntentActivities(query, PackageManager.ResolveInfoFlags.of(0))
        } else {
            pm.queryIntentActivities(query, 0)
        }
        return all.firstOrNull { it.activityInfo?.packageName == pkg }?.activityInfo
    }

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

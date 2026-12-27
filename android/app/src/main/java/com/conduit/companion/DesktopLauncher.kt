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
import android.util.DisplayMetrics
import android.view.Display

/** Opens apps as freeform windows on the PC Mode display that [activity] is on. */
internal class DesktopLauncher(private val activity: Activity) {
    /** Nothing happens on the phone's own screen, and for an app without a launcher activity. */
    fun open(request: DesktopLaunchRequest) {
        val displayId = displayId()
        // Never open freeform windows on the phone's own screen.
        if (displayId == Display.DEFAULT_DISPLAY) return
        val desktop = displayBounds()
        if (desktop.width() <= 0 || desktop.height() <= 0) return
        val target = launcherActivity(activity.packageManager, request.packageName) ?: return

        val step = (40 * activity.resources.displayMetrics.density).toInt()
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
        activity.startActivity(appIntent, options.toBundle())
    }

    @Suppress("DEPRECATION") // Activity.getDisplay() is API 30; minSdk is 29.
    fun displayId(): Int =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            activity.display?.displayId ?: Display.DEFAULT_DISPLAY
        } else {
            activity.windowManager.defaultDisplay.displayId
        }

    /** The whole display. The activity's own window may be a small freeform box. */
    @Suppress("DEPRECATION")
    private fun displayBounds(): Rect =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            activity.windowManager.maximumWindowMetrics.bounds
        } else {
            val metrics = DisplayMetrics()
            activity.windowManager.defaultDisplay.getRealMetrics(metrics)
            Rect(0, 0, metrics.widthPixels, metrics.heightPixels)
        }

    companion object {
        /** The package's launcher activity, or `null` when it has none. */
        @Suppress("DEPRECATION")
        fun launcherActivity(pm: PackageManager, pkg: String): ActivityInfo? {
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
    }
}

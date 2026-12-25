package com.conduit.companion

import android.content.Context
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.pm.PackageInfo
import android.content.pm.PackageManager
import android.content.pm.ResolveInfo
import android.graphics.Bitmap
import android.graphics.Canvas
import android.os.Build
import android.util.LruCache
import java.io.ByteArrayOutputStream

/**
 * Launchable apps from `PackageManager.queryIntentActivities(MAIN/LAUNCHER)`. The manifest's
 * `<queries>` entry makes exactly those apps visible on Android 11+ without
 * `QUERY_ALL_PACKAGES`. Icons are rendered to 96x96 ARGB PNGs and kept in an in-memory LRU keyed
 * by `package@lastUpdateTime`, so an app update re-renders its icon.
 */
class AppsBridge(context: Context) : AppsBackend {
    private val app = context.applicationContext
    private val pm: PackageManager = app.packageManager
    private val cache = object : LruCache<String, ByteArray>(ICON_CACHE_BYTES) {
        override fun sizeOf(key: String, value: ByteArray) = value.size
    }

    override fun list(includeSystem: Boolean): List<AppEntry> {
        val seen = HashSet<String>()
        val out = ArrayList<AppEntry>()
        for (ri in launchers()) {
            val ai = ri.activityInfo?.applicationInfo ?: continue
            val pkg = ai.packageName ?: continue
            if (pkg == app.packageName || !PackageNames.isValid(pkg) || !seen.add(pkg)) continue
            val isSystem = ai.flags and ApplicationInfo.FLAG_SYSTEM != 0
            if (isSystem && !includeSystem) continue
            val info = packageInfo(pkg) ?: continue
            val label = runCatching { ai.loadLabel(pm).toString() }.getOrNull()?.takeIf { it.isNotBlank() } ?: pkg
            val category = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) ai.category else AppEntry.CATEGORY_UNDEFINED
            out += AppEntry(pkg, label, info.versionName.orEmpty(), isSystem, info.lastUpdateTime, category)
        }
        return AppCatalog.sortAndCap(out)
    }

    override fun icons(packages: List<String>): List<AppIcon> {
        val out = ArrayList<AppIcon>(packages.size)
        for (pkg in packages.distinct()) {
            val info = packageInfo(pkg) ?: continue
            val key = "$pkg@${info.lastUpdateTime}"
            val png = cache.get(key) ?: render(pkg)?.also { cache.put(key, it) } ?: continue
            out += AppIcon(pkg, png)
        }
        return out
    }

    @Suppress("DEPRECATION")
    private fun launchers(): List<ResolveInfo> {
        val intent = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER)
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            pm.queryIntentActivities(intent, PackageManager.ResolveInfoFlags.of(0))
        } else {
            pm.queryIntentActivities(intent, 0)
        }
    }

    @Suppress("DEPRECATION")
    private fun packageInfo(pkg: String): PackageInfo? = try {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            pm.getPackageInfo(pkg, PackageManager.PackageInfoFlags.of(0))
        } else {
            pm.getPackageInfo(pkg, 0)
        }
    } catch (_: PackageManager.NameNotFoundException) {
        null // uninstalled, or not visible to us
    }

    /** Draws the launcher icon (adaptive icons included) into a transparent 96x96 PNG, or null. */
    private fun render(pkg: String): ByteArray? {
        val drawable = try {
            pm.getApplicationIcon(pkg)
        } catch (_: PackageManager.NameNotFoundException) {
            return null
        }
        val bmp = Bitmap.createBitmap(ICON_PX, ICON_PX, Bitmap.Config.ARGB_8888)
        return try {
            val d = drawable.mutate()
            d.setBounds(0, 0, ICON_PX, ICON_PX)
            d.draw(Canvas(bmp))
            val out = ByteArrayOutputStream(16 * 1024)
            if (!bmp.compress(Bitmap.CompressFormat.PNG, 100, out)) return null
            out.toByteArray().takeIf(AppsCameraCodec::isPng)
        } catch (_: RuntimeException) {
            null // a broken third-party drawable must not fail the batch
        } finally {
            bmp.recycle()
        }
    }

    private companion object {
        const val ICON_PX = 96
        const val ICON_CACHE_BYTES = 4 * 1024 * 1024
    }
}

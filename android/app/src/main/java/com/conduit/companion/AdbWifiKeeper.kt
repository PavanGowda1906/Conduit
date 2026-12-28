package com.conduit.companion

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.os.Build
import android.provider.Settings

/**
 * Turns Android's Wireless debugging back on after a reboot (Android switches it off at boot), so
 * the Mac can re-arm adbd's shared port 5555 over it with no cable (HANDOFF 10.7e).
 *
 * Runs when the paired Mac's session arrives over the LAN (so only on a network where that Mac
 * is, never on every Wi-Fi the phone joins), and only when all of these hold: the user granted
 * `WRITE_SECURE_SETTINGS` over adb on purpose (`pm grant`), Wireless scrcpy is on in the phone
 * app (the F-18 switch, not latched off), the phone is paired, and it is on Wi-Fi. The setting is
 * read back (rule 9): when Android turns it off again (a network not marked "Always allow", where
 * it asks the user instead), the keeper stops trying until the next boot.
 */
object AdbWifiKeeper {
    /** `Settings.Global.ADB_WIFI_ENABLED` (hidden constant). */
    const val SETTING = "adb_wifi_enabled"

    /** Android reset the setting this boot: leave it alone until the process restarts (a reboot). */
    @Volatile
    private var refusedThisBoot = false

    /** Pure decision, unit-tested. */
    fun shouldEnable(
        hasPermission: Boolean,
        bridgeEnabled: Boolean,
        userRevoked: Boolean,
        paired: Boolean,
        onWifi: Boolean,
        enabledNow: Boolean,
        refused: Boolean = false,
    ): Boolean = hasPermission && bridgeEnabled && !userRevoked && paired && onWifi && !enabledNow && !refused

    /** After writing 1: did it stay on? Anything but "1" read back means Android said no. */
    fun heldAfterWrite(readBack: Int?): Boolean = readBack == 1

    /** Blocking (Settings IPC and the store): call off the main thread. */
    fun ensure(context: Context) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return // Android 11 brought Wireless debugging
        val appCtx = context.applicationContext
        val hasPermission = appCtx.checkSelfPermission(Manifest.permission.WRITE_SECURE_SETTINGS) ==
            PackageManager.PERMISSION_GRANTED
        if (!hasPermission) return
        val store = PrefsAdbBridgeStore(appCtx)
        val resolver = appCtx.contentResolver
        val enabledNow = runCatching { Settings.Global.getInt(resolver, SETTING, 0) == 1 }.getOrDefault(false)
        val decide = shouldEnable(
            hasPermission = true,
            bridgeEnabled = runCatching { store.load().enabled }.getOrDefault(false),
            userRevoked = runCatching { store.loadUserRevoked() }.getOrDefault(true),
            paired = SecureKeyStore(appCtx.filesDir).hasStoredCredentials(),
            onWifi = isOnWifi(appCtx),
            enabledNow = enabledNow,
            refused = refusedThisBoot,
        )
        if (!decide) return
        if (runCatching { Settings.Global.putInt(resolver, SETTING, 1) }.isFailure) return
        // Android checks the network asynchronously and clears the setting if it is not trusted.
        try {
            Thread.sleep(READ_BACK_DELAY_MS)
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
            return
        }
        val readBack = runCatching { Settings.Global.getInt(resolver, SETTING, 0) }.getOrNull()
        if (!heldAfterWrite(readBack)) refusedThisBoot = true
    }

    private const val READ_BACK_DELAY_MS = 3_000L

    @Suppress("DEPRECATION")
    private fun isOnWifi(context: Context): Boolean {
        val cm = context.getSystemService(ConnectivityManager::class.java) ?: return false
        return cm.allNetworks.any { cm.getNetworkCapabilities(it)?.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) == true }
    }
}

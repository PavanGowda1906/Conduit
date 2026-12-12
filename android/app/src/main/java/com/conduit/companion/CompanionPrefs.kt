package com.conduit.companion

import android.content.Context
import android.content.SharedPreferences
import android.provider.Settings

/**
 * Everything the companion keeps in `conduit_prefs`: Wireless Mode, "turned off by you", Pause,
 * and the ADB bridge store. Split out of `CompanionService`'s companion object (audit 4.3); the
 * side effects of changing these (rebinds, revokes, notifications) stay in the service.
 */
object CompanionPrefs {
    private const val PREFS_NAME = "conduit_prefs"
    private const val KEY_WIRELESS_ENABLED = "wireless_enabled"
    private const val KEY_USER_DISABLED = "user_disabled"
    private const val KEY_PAUSED = "connections_paused"

    fun prefs(context: Context): SharedPreferences =
        context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    fun isWirelessEnabled(context: Context): Boolean = prefs(context).getBoolean(KEY_WIRELESS_ENABLED, false)

    /** The stored Wireless Mode choice, or null when nothing was ever written. */
    fun storedWirelessEnabled(context: Context): Boolean? {
        val p = prefs(context)
        return if (p.contains(KEY_WIRELESS_ENABLED)) p.getBoolean(KEY_WIRELESS_ENABLED, false) else null
    }

    /**
     * Writes `wireless_enabled`. [commitNow] blocks on disk (call off the main thread) so the
     * flag survives the process being killed right after pairing.
     */
    fun persistWirelessEnabled(context: Context, enabled: Boolean, commitNow: Boolean) {
        val editor = prefs(context).edit().putBoolean(KEY_WIRELESS_ENABLED, enabled)
        if (commitNow) editor.commit() else editor.apply()
        CompanionLiveState.changed()
    }

    /** The user turned Conduit off in the app; only the app (not the Mac) turns it back on. */
    fun isUserDisabled(context: Context): Boolean = prefs(context).getBoolean(KEY_USER_DISABLED, false)

    fun setUserDisabled(context: Context, value: Boolean) {
        prefs(context).edit().putBoolean(KEY_USER_DISABLED, value).apply()
    }

    /** Connections refused until the user taps Resume (survives restarts). */
    @Volatile
    var paused: Boolean = false
        private set

    @Volatile
    private var pausedLoaded = false

    fun loadPaused(context: Context): Boolean {
        if (!pausedLoaded) {
            paused = prefs(context).getBoolean(KEY_PAUSED, false)
            pausedLoaded = true
        }
        return paused
    }

    fun storePaused(context: Context, value: Boolean) {
        paused = value
        pausedLoaded = true
        prefs(context).edit().putBoolean(KEY_PAUSED, value).apply()
    }
}

/**
 * `wireless_scrcpy_enabled`, the armed port and the phone's kill-switch latch in `conduit_prefs`.
 * Written with commit(): revoking must be on disk before unpair returns. Anything invalid on
 * disk reads as off, and a port armed during an earlier boot reads as not armed ([AdbBridgeBoot]).
 */
internal class PrefsAdbBridgeStore(context: Context) : AdbBridgeStore {
    private val prefs = CompanionPrefs.prefs(context)
    private val resolver = context.applicationContext.contentResolver

    private fun currentBoot(): Int? =
        runCatching { Settings.Global.getInt(resolver, Settings.Global.BOOT_COUNT, -1) }
            .getOrNull()?.takeIf { it >= 0 }

    override fun load(): AdbBridgeStatus {
        val enabled = prefs.getBoolean(KEY_ENABLED, false)
        val port = prefs.getInt(KEY_ARMED_PORT, 0)
        val armed = port.takeIf { enabled && AdbBridgeWire.isValidArmedPort(it) }
        val stored = AdbBridgeStatus(enabled, armed)
        val armedBoot = prefs.getInt(KEY_ARMED_BOOT, -1).takeIf { it >= 0 }
        val fresh = AdbBridgeBoot.reconcile(stored, armedBoot, currentBoot())
        if (fresh != stored) save(fresh)
        return fresh
    }

    override fun save(status: AdbBridgeStatus) {
        val boot = if (status.armedPort != null) currentBoot() ?: -1 else -1
        prefs.edit()
            .putBoolean(KEY_ENABLED, status.enabled)
            .putInt(KEY_ARMED_PORT, status.armedPort ?: 0)
            .putInt(KEY_ARMED_BOOT, boot)
            .commit()
    }

    override fun loadUserRevoked(): Boolean = prefs.getBoolean(KEY_USER_REVOKED, false)

    override fun saveUserRevoked(revoked: Boolean) {
        prefs.edit().putBoolean(KEY_USER_REVOKED, revoked).commit()
    }

    private companion object {
        const val KEY_ENABLED = "wireless_scrcpy_enabled"
        const val KEY_ARMED_PORT = "adb_bridge_armed_port"

        /** `Settings.Global.BOOT_COUNT` when the port was armed. */
        const val KEY_ARMED_BOOT = "adb_bridge_armed_boot"

        /** F-18: the user turned Wireless scrcpy off on the phone; only the phone turns it back on. */
        const val KEY_USER_REVOKED = "bridge_user_revoked"
    }
}

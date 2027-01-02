package com.conduit.companion

import android.content.ContentResolver
import android.content.Context
import android.content.SharedPreferences
import android.os.SystemClock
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
    private const val KEY_SAVER_DONE = "makers_saver_done"
    private const val KEY_CLIP_NOTICE = "clipboard_notice"
    private const val KEY_TOUCHPAD_NATURAL = "touchpad_natural_scrolling"
    private const val KEY_TOUCHPAD_SPEED = "touchpad_speed"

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
    /** The user has seen to the maker's own battery saver ([MakersSaver]); nothing on the phone tells. */
    fun isSaverDone(context: Context): Boolean = prefs(context).getBoolean(KEY_SAVER_DONE, false)

    fun setSaverDone(context: Context) = prefs(context).edit().putBoolean(KEY_SAVER_DONE, true).apply()

    fun isUserDisabled(context: Context): Boolean = prefs(context).getBoolean(KEY_USER_DISABLED, false)

    fun setUserDisabled(context: Context, value: Boolean) {
        prefs(context).edit().putBoolean(KEY_USER_DISABLED, value).apply()
    }

    /** Say when the computer puts something on the clipboard. Off: a computer may send every copy. */
    fun clipNotice(context: Context): Boolean = prefs(context).getBoolean(KEY_CLIP_NOTICE, false)

    fun setClipNotice(context: Context, value: Boolean) = prefs(context).edit().putBoolean(KEY_CLIP_NOTICE, value).apply()

    /** The touchpad scrolls like this phone's own pages (true) or the other way round. */
    fun touchpadNatural(context: Context): Boolean = prefs(context).getBoolean(KEY_TOUCHPAD_NATURAL, true)

    fun touchpadSpeed(context: Context): Float = prefs(context).getFloat(KEY_TOUCHPAD_SPEED, 1f)

    fun setTouchpad(context: Context, natural: Boolean, speed: Float) =
        prefs(context).edit().putBoolean(KEY_TOUCHPAD_NATURAL, natural).putFloat(KEY_TOUCHPAD_SPEED, speed).apply()

    @Volatile
    private var pause: ConnectionPause? = null

    /** "Disconnect" on this phone: survives the process, a restart and a change of the clock. */
    fun pause(context: Context): ConnectionPause = pause ?: synchronized(this) {
        pause ?: run {
            val resolver = context.applicationContext.contentResolver
            // Constant for as long as this process lives.
            val boot = bootCount(resolver)
            ConnectionPause(PrefsPauseStore(prefs(context))) {
                PauseNow(SystemClock.elapsedRealtime(), System.currentTimeMillis(), boot)
            }.also { pause = it }
        }
    }

    fun isPaused(context: Context): Boolean = pause(context).isPaused

    internal fun bootCount(resolver: ContentResolver): Int? =
        runCatching { Settings.Global.getInt(resolver, Settings.Global.BOOT_COUNT, -1) }
            .getOrNull()?.takeIf { it >= 0 }
}

/**
 * The pause in `conduit_prefs`. Versions before 2026-12-22 paused for good (`connections_paused`): an
 * update never lifts such a pause by itself, it becomes [PauseState.UntilResumed] at the first read.
 * Anything unreadable is no pause.
 */
internal class PrefsPauseStore(private val prefs: SharedPreferences) : PauseStore {
    override fun load(): PauseState {
        if (prefs.contains(KEY_OLD_PAUSED)) {
            val paused = prefs.getBoolean(KEY_OLD_PAUSED, false)
            prefs.edit().remove(KEY_OLD_PAUSED).apply()
            if (paused && !prefs.contains(KEY_KIND)) save(PauseState.UntilResumed)
        }
        return when (prefs.getInt(KEY_KIND, KIND_NONE)) {
            KIND_TIMED -> PauseState.Timed(
                PauseAnchor(
                    prefs.getLong(KEY_LEFT, 0),
                    PauseNow(
                        prefs.getLong(KEY_ELAPSED, 0),
                        prefs.getLong(KEY_WALL, 0),
                        prefs.getInt(KEY_BOOT, -1).takeIf { it >= 0 },
                    ),
                ),
            )
            KIND_UNTIL_RESUMED -> PauseState.UntilResumed
            else -> PauseState.None
        }
    }

    override fun save(state: PauseState) {
        val editor = prefs.edit()
        when (state) {
            PauseState.None -> KEYS.forEach(editor::remove)
            PauseState.UntilResumed -> {
                KEYS.forEach(editor::remove)
                editor.putInt(KEY_KIND, KIND_UNTIL_RESUMED)
            }
            is PauseState.Timed -> editor
                .putInt(KEY_KIND, KIND_TIMED)
                .putLong(KEY_LEFT, state.anchor.leftMs)
                .putLong(KEY_ELAPSED, state.anchor.at.elapsedMs)
                .putLong(KEY_WALL, state.anchor.at.wallMs)
                .putInt(KEY_BOOT, state.anchor.at.boot ?: -1)
        }
        editor.apply()
    }

    internal companion object {
        const val KEY_OLD_PAUSED = "connections_paused"
        const val KEY_KIND = "pause_kind"
        const val KEY_LEFT = "pause_left_ms"
        const val KEY_ELAPSED = "pause_at_elapsed_ms"
        const val KEY_WALL = "pause_at_wall_ms"
        const val KEY_BOOT = "pause_at_boot"
        const val KIND_NONE = 0
        const val KIND_TIMED = 1
        const val KIND_UNTIL_RESUMED = 2
        val KEYS = listOf(KEY_KIND, KEY_LEFT, KEY_ELAPSED, KEY_WALL, KEY_BOOT)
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

    private fun currentBoot(): Int? = CompanionPrefs.bootCount(resolver)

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

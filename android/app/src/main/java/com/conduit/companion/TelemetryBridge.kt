@file:Suppress("DEPRECATION") // Legacy pre-API-31 telephony plus its deprecated import.

package com.conduit.companion

import android.Manifest
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.media.AudioAttributes
import android.media.AudioManager
import android.media.MediaMetadata
import android.media.Rating
import android.media.Ringtone
import android.media.RingtoneManager
import android.media.session.MediaController
import android.media.session.MediaSessionManager
import android.media.session.PlaybackState
import android.net.Uri
import android.os.BatteryManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.provider.ContactsContract
import android.telecom.TelecomManager
import android.telephony.PhoneNumberUtils
import android.telephony.PhoneStateListener
import android.telephony.TelephonyCallback
import android.telephony.TelephonyManager
import androidx.core.content.ContextCompat
import java.util.Locale
import java.util.concurrent.Executors

/*
 * Live telemetry: battery, Now Playing, opt-in call awareness and Find My Phone ring.
 * Pure state logic (BatteryReader, BatteryPushGate, CallTracker, RingController) has no Android
 * dependencies so it is unit-tested on the JVM. Nothing here logs or stores media metadata,
 * phone numbers or clipboard data.
 */

// ---------------------------------------------------------------- battery

object BatteryReader {
    private const val STATUS_CHARGING = 2
    private const val STATUS_FULL = 5
    private const val PLUGGED_AC = 1
    private const val PLUGGED_USB = 2
    private const val PLUGGED_WIRELESS = 4
    private const val PLUGGED_DOCK = 8

    /** Values of an `ACTION_BATTERY_CHANGED` broadcast. */
    fun fromValues(level: Int, scale: Int, status: Int, plugged: Int, tempTenthsC: Int): BatteryState {
        val pct = if (level < 0 || scale <= 0) 0 else (level * 100L / scale).toInt().coerceIn(0, 100)
        val source = when {
            plugged and PLUGGED_WIRELESS != 0 -> ChargeSource.Wireless
            plugged and PLUGGED_AC != 0 || plugged and PLUGGED_DOCK != 0 -> ChargeSource.Ac
            plugged and PLUGGED_USB != 0 -> ChargeSource.Usb
            else -> ChargeSource.None
        }
        return BatteryState(
            levelPct = pct,
            isCharging = status == STATUS_CHARGING || status == STATUS_FULL,
            chargeSource = source,
            tempTenthsC = tempTenthsC.coerceIn(Short.MIN_VALUE.toInt(), Short.MAX_VALUE.toInt()),
        )
    }

    fun fromIntent(i: Intent) = fromValues(
        level = i.getIntExtra(BatteryManager.EXTRA_LEVEL, -1),
        scale = i.getIntExtra(BatteryManager.EXTRA_SCALE, 100),
        status = i.getIntExtra(BatteryManager.EXTRA_STATUS, -1),
        plugged = i.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0),
        tempTenthsC = i.getIntExtra(BatteryManager.EXTRA_TEMPERATURE, 0),
    )
}

/**
 * Throttles `telemetry.battery` pushes: only level / charging / source changes count (the system
 * also broadcasts for voltage and temperature wiggles), at most one push per [minIntervalMs].
 */
class BatteryPushGate(private val minIntervalMs: Long) {
    private var lastPushed: BatteryState? = null
    private var lastPushAt = Long.MIN_VALUE / 2

    private fun same(a: BatteryState, b: BatteryState) =
        a.levelPct == b.levelPct && a.isCharging == b.isCharging && a.chargeSource == b.chargeSource

    /** `-1`: nothing to push. `0`: push now (recorded). `>0`: re-offer after that many ms. */
    @Synchronized
    fun offer(state: BatteryState, nowMs: Long): Long {
        val prev = lastPushed
        if (prev != null && same(prev, state)) return -1
        val wait = lastPushAt + minIntervalMs - nowMs
        if (prev != null && wait > 0) return wait
        lastPushed = state
        lastPushAt = nowMs
        return 0
    }
}

// ---------------------------------------------------------------- calls

class CallAwarenessPrefs(context: Context) {
    private val prefs = context.applicationContext.getSharedPreferences("conduit_prefs", Context.MODE_PRIVATE)

    /** Strictly off until the user switches it on in the app. */
    var enabled: Boolean
        get() = prefs.getBoolean(KEY, false)
        set(v) = prefs.edit().putBoolean(KEY, v).apply()

    /** Look up who is calling ([CallAlert]). Off until the user switches it on. */
    var lookUpCaller: Boolean
        get() = prefs.getBoolean(KEY_LOOK_UP, false)
        set(v) = prefs.edit().putBoolean(KEY_LOOK_UP, v).apply()

    /** Whether the phone's own alert said who was calling at the last call that rang; null before the first. */
    var alertSaysIt: Boolean?
        get() = if (prefs.contains(KEY_ALERT_SAYS_IT)) prefs.getBoolean(KEY_ALERT_SAYS_IT, false) else null
        set(v) {
            if (v != null && v != alertSaysIt) prefs.edit().putBoolean(KEY_ALERT_SAYS_IT, v).apply()
        }

    private companion object {
        const val KEY = "call_awareness_enabled"
        const val KEY_LOOK_UP = "call_look_up_caller"
        const val KEY_ALERT_SAYS_IT = "call_alert_says_who"
    }
}

/**
 * Phase bookkeeping for [CallStateMonitor]; remembers direction, never a number.
 * R-66: written on the main thread, read on the RPC and push threads, so the three facts are one
 * immutable [Call] published through a volatile field: a reader never sees a mixed triple.
 */
class CallTracker {
    data class Call(val phase: CallPhase, val isIncoming: Boolean, val sinceMs: Long)

    @Volatile
    var current = IDLE
        private set

    val phase: CallPhase get() = current.phase
    val isIncoming: Boolean get() = current.isIncoming
    val sinceMs: Long get() = current.sinceMs

    /** Returns true when the observable state changed. */
    @Synchronized
    fun update(next: CallPhase, nowMs: Long): Boolean {
        val prev = current
        if (next == prev.phase) return false
        val incoming = when (next) {
            CallPhase.Ringing -> true
            CallPhase.OffHook -> prev.phase == CallPhase.Ringing // answered keeps "incoming"
            CallPhase.Idle -> false
        }
        current = Call(next, incoming, if (next == CallPhase.Idle) 0 else nowMs)
        return true
    }

    @Synchronized
    fun reset() {
        current = IDLE
    }

    private companion object {
        val IDLE = Call(CallPhase.Idle, false, 0)
    }
}

/**
 * Opt-in call awareness. Off by default; only reports idle / ringing / off-hook plus direction. Who is calling is a
 * second switch of its own ([CallAwarenessPrefs.lookUpCaller]) and goes out as an alert ([CallAlert]).
 * Permissions are requested by the user from [MainActivity] and re-checked here on every use.
 */
class CallStateMonitor(
    context: Context,
    private val prefs: CallAwarenessPrefs,
    /** In order, off the main thread. */
    private val inBackground: (() -> Unit) -> Unit,
    private val onChange: () -> Unit,
) {
    private val app = context.applicationContext
    private val main = Handler(Looper.getMainLooper())
    private val tracker = CallTracker()
    private val telephony: TelephonyManager? = app.getSystemService(TelephonyManager::class.java)
    private var callback: Any? = null
    /** Main thread only. */
    private var ringingSince = 0L

    /** The one place Android tells the number: only with Call logs allowed. */
    private val numbers = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            val alert = NotificationRelayService.callAlert
            // [onPhase] may have ended a short call before this one even said that it rang.
            if (intent.getStringExtra(TelephonyManager.EXTRA_STATE) == TelephonyManager.EXTRA_STATE_IDLE) return inBackground(alert::stop)
            val number = intent.getStringExtra(TelephonyManager.EXTRA_INCOMING_NUMBER)
            inBackground { alert.call(number, ::alertFor) }
        }
    }
    private var numbersRegistered = false

    private fun has(permission: String) = ContextCompat.checkSelfPermission(app, permission) == PackageManager.PERMISSION_GRANTED

    private val supported get() = app.packageManager.hasSystemFeature(PackageManager.FEATURE_TELEPHONY) && telephony != null

    fun state(): CallState {
        val enabled = prefs.enabled
        val perm = has(Manifest.permission.READ_PHONE_STATE)
        val active = enabled && perm && supported
        val call = tracker.current // one snapshot (R-66)
        val phase = if (active) call.phase else CallPhase.Idle
        return CallState(
            supported = supported,
            permissionGranted = perm,
            enabled = enabled,
            canControl = active && has(Manifest.permission.ANSWER_PHONE_CALLS) && phase != CallPhase.Idle,
            phase = phase,
            isIncoming = active && call.isIncoming,
            sinceMs = if (active) call.sinceMs else 0,
        )
    }

    /** Starts or stops listening so it matches the user's choice and the granted permission. */
    @Synchronized
    fun refresh() {
        val shouldListen = prefs.enabled && has(Manifest.permission.READ_PHONE_STATE) && supported
        if (shouldListen && callback == null) register() else if (!shouldListen && callback != null) unregister()
        listenForNumbers(callback != null && prefs.lookUpCaller && has(Manifest.permission.READ_CALL_LOG))
        onChange()
    }

    @Synchronized
    fun stop() {
        if (callback != null) unregister()
        listenForNumbers(false)
    }

    private fun listenForNumbers(want: Boolean) {
        if (want == numbersRegistered) return
        numbersRegistered = want
        if (want) {
            // Only the system may send this one, so nobody can make up a caller.
            val calls = IntentFilter(TelephonyManager.ACTION_PHONE_STATE_CHANGED)
            ContextCompat.registerReceiver(app, numbers, calls, ContextCompat.RECEIVER_EXPORTED)
        } else {
            runCatching { app.unregisterReceiver(numbers) }
            inBackground { NotificationRelayService.callAlert.stop() }
        }
    }

    private fun alertFor(number: String): NotificationRecord {
        val phoneApp = app.getSystemService(TelecomManager::class.java)?.defaultDialerPackage ?: "com.android.phone"
        val pm = app.packageManager
        val label = runCatching { pm.getApplicationLabel(pm.getApplicationInfo(phoneApp, 0)).toString() }.getOrDefault("Phone")
        return CallAlert.record(contactName(number) ?: readable(number), phoneApp, label, System.currentTimeMillis())
    }

    /** The saved name, if the user allows Contacts. */
    private fun contactName(number: String): String? {
        if (!has(Manifest.permission.READ_CONTACTS)) return null
        val ask = Uri.withAppendedPath(ContactsContract.PhoneLookup.CONTENT_FILTER_URI, Uri.encode(number))
        return runCatching {
            app.contentResolver.query(ask, arrayOf(ContactsContract.PhoneLookup.DISPLAY_NAME), null, null, null)
                ?.use { if (it.moveToFirst()) it.getString(0) else null }
        }.getOrNull()?.takeIf { it.isNotBlank() }
    }

    /** Spaced as people write it in the country the phone is in. */
    private fun readable(number: String): String {
        val country = telephony?.networkCountryIso?.takeIf { it.isNotBlank() } ?: telephony?.simCountryIso.orEmpty()
        return PhoneNumberUtils.formatNumber(number, country.uppercase(Locale.ROOT)) ?: number
    }

    private fun onPhase(code: Int) {
        val phase = when (code) {
            TelephonyManager.CALL_STATE_RINGING -> CallPhase.Ringing
            TelephonyManager.CALL_STATE_OFFHOOK -> CallPhase.OffHook
            else -> CallPhase.Idle
        }
        val wasIncoming = tracker.isIncoming
        if (!tracker.update(phase, System.currentTimeMillis())) return
        when (phase) {
            CallPhase.Ringing -> ringingSince = SystemClock.elapsedRealtime()
            CallPhase.Idle -> {
                val rang = wasIncoming && SystemClock.elapsedRealtime() - ringingSince > ALERT_COMES_WITHIN_MS
                inBackground { NotificationRelayService.callAlert.over(rang) }
            }
            CallPhase.OffHook -> Unit
        }
        onChange()
    }

    @Suppress("DEPRECATION")
    private fun register() {
        val tm = telephony ?: return
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                val cb = object : TelephonyCallback(), TelephonyCallback.CallStateListener {
                    override fun onCallStateChanged(state: Int) = onPhase(state)
                }
                tm.registerTelephonyCallback(ContextCompat.getMainExecutor(app), cb)
                callback = cb
            } else {
                val l = object : PhoneStateListener() {
                    // The number argument is ignored: it comes by broadcast on every Android, if the user allows it.
                    @Deprecated("legacy callback")
                    override fun onCallStateChanged(state: Int, phoneNumber: String?) = onPhase(state)
                }
                callback = l
                main.post { runCatching { tm.listen(l, PhoneStateListener.LISTEN_CALL_STATE) } }
            }
        } catch (_: SecurityException) {
            callback = null
        }
    }

    @Suppress("DEPRECATION")
    private fun unregister() {
        val cb = callback
        callback = null
        tracker.reset()
        val tm = telephony ?: return
        runCatching {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                (cb as? TelephonyCallback)?.let { tm.unregisterTelephonyCallback(it) }
            } else {
                (cb as? PhoneStateListener)?.let { l -> main.post { runCatching { tm.listen(l, PhoneStateListener.LISTEN_NONE) } } }
            }
        }
    }

    @Suppress("DEPRECATION")
    fun answer() {
        val s = state()
        if (!s.enabled || !s.permissionGranted) throw DeviceException(Rpc.STATUS_FORBIDDEN, "call awareness is off")
        if (!has(Manifest.permission.ANSWER_PHONE_CALLS)) throw DeviceException(Rpc.STATUS_FORBIDDEN, "answer permission missing")
        if (s.phase != CallPhase.Ringing) throw DeviceException(Rpc.STATUS_CONFLICT, "no ringing call")
        try {
            app.getSystemService(TelecomManager::class.java).acceptRingingCall()
        } catch (_: SecurityException) {
            throw DeviceException(Rpc.STATUS_FORBIDDEN, "answer permission missing")
        }
    }

    @Suppress("DEPRECATION")
    fun end() {
        val s = state()
        if (!s.enabled || !s.permissionGranted) throw DeviceException(Rpc.STATUS_FORBIDDEN, "call awareness is off")
        if (!has(Manifest.permission.ANSWER_PHONE_CALLS)) throw DeviceException(Rpc.STATUS_FORBIDDEN, "end permission missing")
        if (s.phase == CallPhase.Idle) throw DeviceException(Rpc.STATUS_CONFLICT, "no active call")
        val ended = try {
            app.getSystemService(TelecomManager::class.java).endCall()
        } catch (_: SecurityException) {
            throw DeviceException(Rpc.STATUS_FORBIDDEN, "end permission missing")
        }
        if (!ended) throw DeviceException(Rpc.STATUS_CONFLICT, "call could not be ended")
    }

    private companion object {
        /** The phone's own alert comes with the first ring. */
        const val ALERT_COMES_WITHIN_MS = 3_000L
    }
}

// ---------------------------------------------------------------- ring

interface RingPlatform {
    val alarmVolume: Int
    val alarmMaxVolume: Int
    fun setAlarmVolume(volume: Int)

    /** Starts the looping alarm sound; throws [DeviceException] when no sound is available. */
    fun startSound()
    fun stopSound()

    /** Runs [task] after [delayMs]; the returned function cancels it. */
    fun schedule(delayMs: Long, task: () -> Unit): () -> Unit

    /**
     * R-54: durable copy of the pre-ring volume, so a process death while ringing cannot leave
     * the alarm at maximum. Written before the volume is raised, cleared after it is restored.
     */
    fun persistSavedVolume(volume: Int?) {}

    /** The pre-ring volume a previous process saved and never restored, if any. */
    fun persistedSavedVolume(): Int? = null
}

/**
 * Find My Phone. Raises the alarm volume while ringing and restores the volume that was set
 * before the first ring on every exit path: stop, timeout, start error and [destroy].
 */
class RingController(
    private val platform: RingPlatform,
    private val onChange: (Boolean) -> Unit = {},
) {
    // R-57: start/stop serialize on this object (ringtone and volume calls), but readers such as
    // the service notification builder read this volatile and never wait on that work.
    @Volatile
    private var ringing = false
    private var savedVolume: Int? = null
    private var cancelTimer: (() -> Unit)? = null

    val isRinging: Boolean get() = ringing

    /**
     * R-54: at service start, restores the alarm volume a previous process raised and could not
     * put back (crash, OEM kill or force-stop while ringing). No-op while this process rings.
     */
    fun recoverAfterRestart() {
        synchronized(this) {
            if (ringing || savedVolume != null) return
            val v = platform.persistedSavedVolume() ?: return
            runCatching { platform.setAlarmVolume(v) }
            platform.persistSavedVolume(null)
        }
    }

    /** Returns the effective (clamped) duration. */
    fun start(requestedMs: Long): Long {
        val ms = DeviceCodec.clampRingDuration(requestedMs)
        val started: Boolean
        synchronized(this) {
            cancelTimer?.invoke()
            cancelTimer = null
            if (savedVolume == null) {
                // A volume left over from a dead process is the true original, not the current max.
                val original = platform.persistedSavedVolume() ?: platform.alarmVolume
                savedVolume = original
                platform.persistSavedVolume(original)
            }
            try {
                platform.setAlarmVolume(platform.alarmMaxVolume)
                if (!ringing) platform.startSound()
            } catch (e: RuntimeException) {
                runCatching { platform.stopSound() }
                restoreVolume()
                throw if (e is DeviceException) e else DeviceException(Rpc.STATUS_INTERNAL, "ring failed")
            }
            started = !ringing
            ringing = true
            cancelTimer = platform.schedule(ms) { stop() }
        }
        if (started) onChange(true)
        return ms
    }

    /** Idempotent. Returns true if a ring was active. */
    fun stop(): Boolean {
        val was: Boolean
        synchronized(this) {
            cancelTimer?.invoke()
            cancelTimer = null
            was = ringing
            ringing = false
            try {
                if (was) runCatching { platform.stopSound() }
            } finally {
                restoreVolume()
            }
        }
        if (was) onChange(false)
        return was
    }

    /** Service teardown. */
    fun destroy() {
        stop()
    }

    private fun restoreVolume() {
        val v = savedVolume ?: return
        savedVolume = null
        runCatching { platform.setAlarmVolume(v) }
        runCatching { platform.persistSavedVolume(null) }
    }
}

class AndroidRingPlatform(context: Context) : RingPlatform {
    private val app = context.applicationContext
    private val audio = app.getSystemService(AudioManager::class.java)
    private val main = Handler(Looper.getMainLooper())
    private var ringtone: Ringtone? = null

    private val prefs = app.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    override val alarmVolume: Int get() = audio.getStreamVolume(AudioManager.STREAM_ALARM)

    // Saving commits (on disk before the volume goes up; the ring RPC thread). Clearing applies:
    // the timeout stop runs on the main thread, and a lost clear only re-applies the original.
    override fun persistSavedVolume(volume: Int?) {
        if (volume == null) {
            prefs.edit().remove(KEY_SAVED_ALARM_VOLUME).apply()
        } else {
            prefs.edit().putInt(KEY_SAVED_ALARM_VOLUME, volume).commit()
        }
    }

    override fun persistedSavedVolume(): Int? =
        if (prefs.contains(KEY_SAVED_ALARM_VOLUME)) prefs.getInt(KEY_SAVED_ALARM_VOLUME, 0) else null
    override val alarmMaxVolume: Int get() = audio.getStreamMaxVolume(AudioManager.STREAM_ALARM)

    override fun setAlarmVolume(volume: Int) {
        try {
            audio.setStreamVolume(AudioManager.STREAM_ALARM, volume, 0)
        } catch (_: SecurityException) {
            // Do Not Disturb policy can refuse volume changes; the alarm still rings at the current level.
        }
    }

    override fun startSound() {
        val uri = RingtoneManager.getDefaultUri(RingtoneManager.TYPE_ALARM)
            ?: RingtoneManager.getDefaultUri(RingtoneManager.TYPE_RINGTONE)
            ?: throw DeviceException(Rpc.STATUS_UNAVAILABLE, "no alarm sound")
        val r = RingtoneManager.getRingtone(app, uri) ?: throw DeviceException(Rpc.STATUS_UNAVAILABLE, "no alarm sound")
        r.audioAttributes = AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_ALARM)
            .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
            .build()
        r.isLooping = true
        r.play()
        ringtone = r
    }

    override fun stopSound() {
        ringtone?.stop()
        ringtone = null
    }

    override fun schedule(delayMs: Long, task: () -> Unit): () -> Unit {
        val r = Runnable { task() }
        main.postDelayed(r, delayMs)
        return { main.removeCallbacks(r) }
    }

    private companion object {
        const val PREFS = "conduit_ring"
        const val KEY_SAVED_ALARM_VOLUME = "saved_alarm_volume"
    }
}

// ---------------------------------------------------------------- media

/** Now Playing through the system `MediaSessionManager`, using the user-granted notification listener. */
class MediaBridge(context: Context, private val onChange: () -> Unit, private val onVolumeChange: () -> Unit) {
    private val app = context.applicationContext
    private val main = Handler(Looper.getMainLooper())
    private val manager = app.getSystemService(MediaSessionManager::class.java)
    private val audio = app.getSystemService(AudioManager::class.java)
    private val component = ComponentName(app, NotificationRelayService::class.java)
    @Volatile
    private var registered = false

    @Volatile
    private var sessions: List<Session> = emptyList()
    private val debounced = Runnable { onChange() }
    private val volumeDebounced = Runnable { onVolumeChange() }

    private val sessionsListener = MediaSessionManager.OnActiveSessionsChangedListener { list ->
        attach(list.orEmpty())
        schedule()
    }

    /**
     * The phone's own volume keys, mute, and another output (earbuds have a volume of their own): a
     * local session reports no change for them.
     */
    private val volumeReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            val stream = intent.getIntExtra(EXTRA_VOLUME_STREAM_TYPE, -1)
            if (stream == AudioManager.STREAM_MUSIC && sessions.isNotEmpty()) scheduleVolume()
        }
    }

    /** One session that Android lists, with the id of its picture. */
    private inner class Session(val controller: MediaController) : MediaController.Callback() {
        val pictureIds = PictureIds()

        /** Announced so far. Only the main thread writes it. */
        @Volatile
        var metadataChanges = 0
            private set

        override fun onMetadataChanged(metadata: MediaMetadata?) {
            metadataChanges++
            schedule()
        }
        override fun onPlaybackStateChanged(state: PlaybackState?) = schedule()
        override fun onSessionDestroyed() = schedule()
        override fun onAudioInfoChanged(info: MediaController.PlaybackInfo) = scheduleVolume()
    }

    /** The session that plays now, read once: everything built from it describes the same app. */
    private inner class Playing(val session: Session) {
        val controller get() = session.controller
        val packageName = controller.packageName.orEmpty()

        /** Read before [metadata], see [PictureIds.id]. */
        val metadataChange = session.metadataChanges
        val metadata: MediaMetadata? = controller.metadata
        val playback: PlaybackState? = controller.playbackState
        val buttons = playback?.customActions.orEmpty().map { PlayerButton(it.action, it.name?.toString().orEmpty(), it.icon) }

        fun reading() = PlayerReading(
            packageName = packageName,
            playback = playback?.state ?: PlaybackState.STATE_NONE,
            positionMs = playback?.position ?: 0,
            positionAtMs = playback?.lastPositionUpdateTime ?: 0,
            speed = playback?.playbackSpeed ?: 0f,
            appSpeed = appSpeed(),
            actions = (playback?.actions ?: 0).let {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) it else it and PlaybackState.ACTION_SET_PLAYBACK_SPEED.inv()
            },
            durationMs = metadata?.getLong(MediaMetadata.METADATA_KEY_DURATION) ?: -1,
            ratingType = controller.ratingType,
            userRating = metadata?.getRating(MediaMetadata.METADATA_KEY_USER_RATING)
                ?.let { UserRating(it.ratingStyle, it.isRated, it.hasHeart() || it.isThumbUp) },
            volume = volume(),
            buttons = buttons,
            isLocal = isLocal(controller.playbackInfo),
        )

        /**
         * The app fills this bundle, so reading it may throw. Before Android 13 one read unpacks all of it,
         * and Android logs the names of the app's own classes in there: older phones do without.
         */
        private fun appSpeed(): Float {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return 0f
            return runCatching { playback?.extras?.getFloat(EXTRA_CHOSEN_SPEED) }.getOrNull() ?: 0f
        }

        private fun volume(): PlayerVolume {
            val info = controller.playbackInfo ?: return PlayerVolume.NONE
            return PlayerRules.volume(
                isLocal = isLocal(info),
                control = info.volumeControl,
                own = PlayerVolume(info.currentVolume, info.maxVolume),
                stream = PlayerVolume(
                    audio.getStreamVolume(AudioManager.STREAM_MUSIC), audio.getStreamMaxVolume(AudioManager.STREAM_MUSIC),
                ),
                isStreamFixed = audio.isVolumeFixed,
            )
        }
    }

    private fun schedule() = debounce(debounced)

    private fun scheduleVolume() = debounce(volumeDebounced)

    private fun debounce(task: Runnable) {
        main.removeCallbacks(task)
        main.postDelayed(task, DEBOUNCE_MS)
    }

    /** Idempotent; succeeds only once the user has granted notification access. */
    fun ensureStarted() {
        main.post { startOnMain() }
    }

    private fun startOnMain() {
        if (registered || !NotificationRelayService.isGranted(app)) return
        try {
            manager.addOnActiveSessionsChangedListener(sessionsListener, component, main)
            registered = true
            attach(manager.getActiveSessions(component))
            ContextCompat.registerReceiver(
                app, volumeReceiver, IntentFilter().apply { VOLUME_ACTIONS.forEach(::addAction) }, ContextCompat.RECEIVER_NOT_EXPORTED,
            )
            schedule()
        } catch (_: SecurityException) {
            registered = false
        }
    }

    fun stop() {
        main.post {
            main.removeCallbacks(debounced)
            main.removeCallbacks(volumeDebounced)
            if (registered) {
                runCatching { manager.removeOnActiveSessionsChangedListener(sessionsListener) }
                runCatching { app.unregisterReceiver(volumeReceiver) }
            }
            registered = false
            replaceSessions(emptyList())
        }
    }

    private fun attach(list: List<MediaController>) =
        replaceSessions(list.map(::Session).onEach { it.controller.registerCallback(it, main) })

    /** In one step: other threads read the list too, and must not find it empty while music plays. */
    private fun replaceSessions(new: List<Session>) {
        val old = sessions
        sessions = new
        old.forEach { runCatching { it.controller.unregisterCallback(it) } }
    }

    private fun active(): Session? {
        val list = if (registered) sessions else emptyList()
        return list.firstOrNull { it.controller.playbackState?.state == PlaybackState.STATE_PLAYING }
            ?: list.firstOrNull { it.controller.metadata != null }
    }

    private fun playing(): Playing? = active()?.let { Playing(it) }

    /** Sends both records of one change, about one session. Not on the main thread. */
    fun pushChange(pushes: PlaybackPushes) {
        val p = playing()
        pushes.changed(state(p, false)) { player(p) }
    }

    fun state(includeArtwork: Boolean): MediaState = state(playing(), includeArtwork)

    private fun state(p: Playing?, includeArtwork: Boolean): MediaState {
        val md = (p ?: return MediaState.NONE).metadata
        val pb = p.playback
        val actions = pb?.actions ?: 0L
        val title = md?.getString(MediaMetadata.METADATA_KEY_TITLE) ?: md?.getString(MediaMetadata.METADATA_KEY_DISPLAY_TITLE).orEmpty()
        val artist = md?.getString(MediaMetadata.METADATA_KEY_ARTIST)
            ?: md?.getString(MediaMetadata.METADATA_KEY_ALBUM_ARTIST) ?: md?.getString(MediaMetadata.METADATA_KEY_DISPLAY_SUBTITLE).orEmpty()
        return MediaState(
            available = true,
            packageName = p.packageName,
            title = title,
            artist = artist,
            album = md?.getString(MediaMetadata.METADATA_KEY_ALBUM).orEmpty(),
            isPlaying = pb?.state == PlaybackState.STATE_PLAYING || pb?.state == PlaybackState.STATE_BUFFERING,
            canNext = actions and PlaybackState.ACTION_SKIP_TO_NEXT != 0L,
            canPrev = actions and PlaybackState.ACTION_SKIP_TO_PREVIOUS != 0L,
            artworkJpeg = if (includeArtwork) {
                md?.let(PlayerPictures::of)
                    ?.let { PlayerPictures.jpeg(it, DeviceCodec.MAX_ARTWORK_PX, DeviceCodec.MAX_ARTWORK_BYTES, quality = 85) }
            } else {
                null
            },
        )
    }

    /** Not on the main thread: it may have to look at a new picture. */
    fun player(): PlayerState = player(playing())

    private fun player(p: Playing?): PlayerState {
        val reading = (p ?: return PlayerState.NONE).reading()
        val track = state(p, false).let { TrackKey(it.title, it.artist, it.album, reading.durationMs) }
        val artworkId = p.session.pictureIds.id(track, p.metadataChange) {
            p.metadata?.let(PlayerPictures::of)?.let(PlayerPictures::id) ?: 0
        }
        return PlayerRules.state(reading, artworkId, SystemClock.elapsedRealtime())
    }

    private fun requireAccess() {
        if (!NotificationRelayService.isGranted(app)) throw DeviceException(Rpc.STATUS_UNAVAILABLE, "notification access off")
    }

    fun control(action: Int) {
        requireAccess()
        val t = (active() ?: throw DeviceException(Rpc.STATUS_NOT_FOUND, "no media session")).controller.transportControls
        when (action) {
            DeviceCodec.MEDIA_PLAY -> t.play()
            DeviceCodec.MEDIA_PAUSE -> t.pause()
            DeviceCodec.MEDIA_NEXT -> t.skipToNext()
            DeviceCodec.MEDIA_PREV -> t.skipToPrevious()
            else -> throw ProtocolException("unknown media action")
        }
    }

    /** The calls only hand the request to Android and return; the app's answer comes as a push. */
    fun command(command: PlayerCommand) {
        requireAccess()
        val p = playing() ?: throw DeviceException(Rpc.STATUS_NOT_FOUND, "no media session")
        if (p.packageName != command.packageName) throw DeviceException(Rpc.STATUS_CONFLICT, "another app plays")
        val reading = p.reading()
        val call = PlayerRules.call(command.action, reading) ?: throw DeviceException(Rpc.STATUS_CONFLICT, "not offered")
        val t = p.controller.transportControls
        PlayerRules.wakingSeek(call, reading)?.let(t::seekTo)
        when (call) {
            is PlayerCall.Seek -> t.seekTo(call.positionMs)
            is PlayerCall.Button -> p.playback?.customActions?.getOrNull(call.index)?.let { t.sendCustomAction(it, it.extras) }
            is PlayerCall.Heart -> t.setRating(Rating.newHeartRating(call.on))
            is PlayerCall.Thumb ->
                t.setRating(call.up?.let(Rating::newThumbRating) ?: Rating.newUnratedRating(Rating.RATING_THUMB_UP_DOWN))
            // Android 9 has no way to ask for it: [reading] then does not offer it.
            is PlayerCall.Speed -> if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) t.setPlaybackSpeed(call.factor)
            // No flags in either: no volume panel on the phone.
            is PlayerCall.Volume -> p.controller.setVolumeTo(call.value, 0)
            is PlayerCall.PhoneVolume -> setPhoneVolume(p.controller, call.value)
        }
    }

    private fun isLocal(info: MediaController.PlaybackInfo?) =
        info?.playbackType == MediaController.PlaybackInfo.PLAYBACK_TYPE_LOCAL

    /**
     * Sets the stream itself, to see whether it moved: `setVolumeTo` never tells. OriginOS drops a volume
     * change by an app that is neither on the screen nor just touched, whatever its permissions. 403 then:
     * the Mac has another way when adb is on.
     */
    private fun setPhoneVolume(controller: MediaController, value: Int) {
        val stream = controller.playbackInfo?.audioAttributes?.volumeControlStream?.takeIf { it >= 0 } ?: AudioManager.STREAM_MUSIC
        val before = audio.getStreamVolume(stream)
        try {
            audio.setStreamVolume(stream, value, 0)
        } catch (_: SecurityException) {
            // Do Not Disturb guards some streams, though not the media one.
            throw DeviceException(Rpc.STATUS_FORBIDDEN, "volume refused")
        }
        if (PlayerRules.isVolumeIgnored(before, value, audio.getStreamVolume(stream))) {
            throw DeviceException(Rpc.STATUS_FORBIDDEN, "volume ignored")
        }
    }

    /** Only an icon that the playing app shows right now: this is no way to read other apps' resources. */
    fun icon(packageName: String, icon: Int): ByteArray {
        val p = playing()
        return PlayerRules.icon(packageName, icon, p?.packageName, p?.buttons.orEmpty()) { PlayerPictures.icon(app, packageName, icon) }
    }

    /** The picture of this moment with its own id, whatever the last record said. */
    fun artwork(maxEdgePx: Int): PlayerArtwork {
        val picture = playing()?.metadata?.let(PlayerPictures::of)
        val id = picture?.let(PlayerPictures::id) ?: 0
        val jpeg = if (picture != null && id != 0) {
            PlayerPictures.jpeg(picture, maxEdgePx.coerceIn(1, PlayerCodec.ARTWORK_EDGE), PlayerCodec.MAX_ARTWORK_BYTES, quality = 90)
        } else {
            null
        }
        return PlayerArtwork(id, jpeg ?: throw DeviceException(Rpc.STATUS_NOT_FOUND, "no artwork"))
    }

    private companion object {
        const val DEBOUNCE_MS = 150L

        // From AudioManager, hidden by the SDK. All three carry the extra.
        val VOLUME_ACTIONS = listOf(
            "android.media.VOLUME_CHANGED_ACTION",
            "android.media.STREAM_MUTE_CHANGED_ACTION",
            "android.media.STREAM_DEVICES_CHANGED_ACTION",
        )
        const val EXTRA_VOLUME_STREAM_TYPE = "android.media.EXTRA_VOLUME_STREAM_TYPE"

        /** Media3's `EXTRAS_KEY_PLAYBACK_SPEED_COMPAT`, the same in ExoPlayer 2. */
        const val EXTRA_CHOSEN_SPEED = "EXO_SPEED"
    }
}

// ---------------------------------------------------------------- orchestration

/**
 * Owns the telemetry sources and turns changes into live pushes. [push] is called on a single
 * background thread (socket writes are not allowed on the main thread) and may drop the event
 * when no Mac is attached; the Mac re-syncs with `telemetry.get` on every connect.
 */
class TelemetryBridge(
    context: Context,
    private val push: (TelemetryPush) -> Unit,
    private val onRingChanged: (Boolean) -> Unit,
) {
    private val app = context.applicationContext
    private val main = Handler(Looper.getMainLooper())
    private val executor = Executors.newSingleThreadExecutor { r -> Thread(r, "conduit-telemetry-push").apply { isDaemon = true } }
    private val gate = BatteryPushGate(BATTERY_MIN_INTERVAL_MS)
    private val pending = Runnable { offerBattery() }

    @Volatile
    private var battery: BatteryState = BatteryState(0, false, ChargeSource.None, 0)
    private var receiverRegistered = false

    val prefs = CallAwarenessPrefs(app)
    val ring: RingController = RingController(AndroidRingPlatform(app)) { ringing ->
        emit(TelemetryPush.Ring(ringing))
        onRingChanged(ringing)
    }
    private val playback = PlaybackPushes(push, SystemClock::elapsedRealtime)
    val media: MediaBridge = MediaBridge(
        app,
        onChange = { inBackground { media.pushChange(playback) } },
        onVolumeChange = { inBackground { playback.playerChanged(media::player) } },
    )
    val call: CallStateMonitor = CallStateMonitor(app, prefs, ::inBackground) {
        emit(TelemetryPush.Call(call.state()))
        callAudio.set(call.state().phase == CallPhase.OffHook)
        inBackground(callControls::changed)
    }
    val callControls: CallControlsBridge = CallControlsBridge(
        PhoneAudioLine(AndroidPhoneAudio(app)),
        state = { call.state() },
        isAllowed = { CallControlsBridge.isAllowed(app) },
        handedOver = { CallControlService.current },
        push = { push(TelemetryPush.CallControls(it)) },
    )
    private val callAudio: PhoneAudioWatch = PhoneAudioWatch(app) { inBackground(callControls::changed) }
    val theme: PhoneThemeBridge = PhoneThemeBridge(app) { emit(TelemetryPush.Theme(it)) }

    private val batteryReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            battery = BatteryReader.fromIntent(intent)
            offerBattery()
        }
    }

    private fun emit(p: TelemetryPush) = inBackground { push(p) }

    private fun inBackground(task: () -> Unit) {
        // F-51: a push racing stop()'s shutdown is dropped, not thrown.
        BackgroundWork.tryExecute(executor) { runCatching { task() } }
    }

    private fun offerBattery() {
        main.removeCallbacks(pending)
        when (val wait = gate.offer(battery, System.currentTimeMillis())) {
            -1L -> Unit
            0L -> emit(TelemetryPush.Battery(battery))
            else -> main.postDelayed(pending, wait)
        }
    }

    fun start() {
        // R-54: put back an alarm volume a previous process left raised. Off the main thread.
        BackgroundWork.tryExecute(executor) { ring.recoverAfterRestart() }
        main.post {
            if (!receiverRegistered) {
                val sticky = ContextCompat.registerReceiver(
                    app, batteryReceiver, IntentFilter(Intent.ACTION_BATTERY_CHANGED), ContextCompat.RECEIVER_NOT_EXPORTED,
                )
                receiverRegistered = true
                sticky?.let { battery = BatteryReader.fromIntent(it) }
                // Seed the gate so the first real change after connect is what gets pushed.
                gate.offer(battery, System.currentTimeMillis())
            }
        }
        media.ensureStarted()
        CallControlService.onChange = { inBackground(callControls::changed) }
        call.refresh()
        theme.start()
    }

    /** Re-evaluates sources that depend on user grants (called when a Mac attaches or settings change). */
    fun refreshSources() {
        media.ensureStarted()
        call.refresh()
    }

    fun stop() {
        main.post {
            main.removeCallbacks(pending)
            if (receiverRegistered) runCatching { app.unregisterReceiver(batteryReceiver) }
            receiverRegistered = false
        }
        media.stop()
        CallControlService.onChange = null
        call.stop()
        callAudio.set(false)
        // Nobody is left to do it when the call ends.
        inBackground { callControls.letGo() }
        theme.stop()
        ring.destroy()
        executor.shutdown()
    }

    fun snapshot(includeArtwork: Boolean): TelemetrySnapshot {
        media.ensureStarted()
        return TelemetrySnapshot(battery, media.state(includeArtwork), call.state(), ring.isRinging)
    }

    fun player(): PlayerState {
        media.ensureStarted()
        return playback.answer(media::player)
    }

    private companion object {
        const val BATTERY_MIN_INTERVAL_MS = 2_000L
    }
}

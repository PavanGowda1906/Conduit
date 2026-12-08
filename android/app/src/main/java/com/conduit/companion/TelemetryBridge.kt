@file:Suppress("DEPRECATION") // Legacy pre-API-31 telephony plus its deprecated import.

package com.conduit.companion

import android.Manifest
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.media.AudioAttributes
import android.media.AudioManager
import android.media.MediaMetadata
import android.media.Ringtone
import android.media.RingtoneManager
import android.media.session.MediaController
import android.media.session.MediaSessionManager
import android.media.session.PlaybackState
import android.os.BatteryManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.telecom.TelecomManager
import android.telephony.PhoneStateListener
import android.telephony.TelephonyCallback
import android.telephony.TelephonyManager
import androidx.core.content.ContextCompat
import java.io.ByteArrayOutputStream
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

    private companion object {
        const val KEY = "call_awareness_enabled"
    }
}

/**
 * Phase bookkeeping for [CallStateMonitor]; remembers direction without ever seeing a number.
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
 * Opt-in call awareness. Off by default; only reports idle / ringing / off-hook plus direction.
 * Permissions are requested by the user from [MainActivity] and re-checked here on every use.
 */
class CallStateMonitor(
    context: Context,
    private val prefs: CallAwarenessPrefs,
    private val onChange: () -> Unit,
) {
    private val app = context.applicationContext
    private val main = Handler(Looper.getMainLooper())
    private val tracker = CallTracker()
    private val telephony: TelephonyManager? = app.getSystemService(TelephonyManager::class.java)
    private var callback: Any? = null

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
        onChange()
    }

    fun stop() {
        synchronized(this) { if (callback != null) unregister() }
    }

    private fun onPhase(code: Int) {
        val phase = when (code) {
            TelephonyManager.CALL_STATE_RINGING -> CallPhase.Ringing
            TelephonyManager.CALL_STATE_OFFHOOK -> CallPhase.OffHook
            else -> CallPhase.Idle
        }
        if (tracker.update(phase, System.currentTimeMillis())) onChange()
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
                    // The number argument is deliberately ignored.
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
class MediaBridge(context: Context, private val onChange: () -> Unit) {
    private val app = context.applicationContext
    private val main = Handler(Looper.getMainLooper())
    private val manager = app.getSystemService(MediaSessionManager::class.java)
    private val component = ComponentName(app, NotificationRelayService::class.java)
    @Volatile
    private var registered = false

    @Volatile
    private var controllers: List<MediaController> = emptyList()
    private val debounced = Runnable { onChange() }

    private val sessionsListener = MediaSessionManager.OnActiveSessionsChangedListener { list ->
        attach(list.orEmpty())
        schedule()
    }

    private val controllerCallback = object : MediaController.Callback() {
        override fun onMetadataChanged(metadata: MediaMetadata?) = schedule()
        override fun onPlaybackStateChanged(state: PlaybackState?) = schedule()
        override fun onSessionDestroyed() = schedule()
    }

    private fun schedule() {
        main.removeCallbacks(debounced)
        main.postDelayed(debounced, DEBOUNCE_MS)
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
            schedule()
        } catch (_: SecurityException) {
            registered = false
        }
    }

    fun stop() {
        main.post {
            main.removeCallbacks(debounced)
            if (registered) runCatching { manager.removeOnActiveSessionsChangedListener(sessionsListener) }
            registered = false
            detach()
        }
    }

    private fun detach() {
        controllers.forEach { runCatching { it.unregisterCallback(controllerCallback) } }
        controllers = emptyList()
    }

    private fun attach(list: List<MediaController>) {
        detach()
        controllers = list
        list.forEach { it.registerCallback(controllerCallback, main) }
    }

    private fun active(): MediaController? {
        val list = if (registered) controllers else emptyList()
        return list.firstOrNull { it.playbackState?.state == PlaybackState.STATE_PLAYING }
            ?: list.firstOrNull { it.metadata != null }
    }

    fun state(includeArtwork: Boolean): MediaState {
        val c = active() ?: return MediaState.NONE
        val md = c.metadata
        val pb = c.playbackState
        val actions = pb?.actions ?: 0L
        val title = md?.getString(MediaMetadata.METADATA_KEY_TITLE) ?: md?.getString(MediaMetadata.METADATA_KEY_DISPLAY_TITLE).orEmpty()
        val artist = md?.getString(MediaMetadata.METADATA_KEY_ARTIST)
            ?: md?.getString(MediaMetadata.METADATA_KEY_ALBUM_ARTIST) ?: md?.getString(MediaMetadata.METADATA_KEY_DISPLAY_SUBTITLE).orEmpty()
        return MediaState(
            available = true,
            packageName = c.packageName.orEmpty(),
            title = title,
            artist = artist,
            album = md?.getString(MediaMetadata.METADATA_KEY_ALBUM).orEmpty(),
            isPlaying = pb?.state == PlaybackState.STATE_PLAYING || pb?.state == PlaybackState.STATE_BUFFERING,
            canNext = actions and PlaybackState.ACTION_SKIP_TO_NEXT != 0L,
            canPrev = actions and PlaybackState.ACTION_SKIP_TO_PREVIOUS != 0L,
            artworkJpeg = if (includeArtwork) md?.let(::artwork) else null,
        )
    }

    fun control(action: Int) {
        if (!NotificationRelayService.isGranted(app)) throw DeviceException(Rpc.STATUS_UNAVAILABLE, "notification access off")
        val t = (active() ?: throw DeviceException(Rpc.STATUS_NOT_FOUND, "no media session")).transportControls
        when (action) {
            DeviceCodec.MEDIA_PLAY -> t.play()
            DeviceCodec.MEDIA_PAUSE -> t.pause()
            DeviceCodec.MEDIA_NEXT -> t.skipToNext()
            DeviceCodec.MEDIA_PREV -> t.skipToPrevious()
            else -> throw ProtocolException("unknown media action")
        }
    }

    /** Scales to <= 256 px and JPEG-encodes under 96 KiB, or returns null. */
    private fun artwork(md: MediaMetadata): ByteArray? {
        val src = md.getBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART)
            ?: md.getBitmap(MediaMetadata.METADATA_KEY_ART)
            ?: md.getBitmap(MediaMetadata.METADATA_KEY_DISPLAY_ICON)
            ?: return null
        if (src.width <= 0 || src.height <= 0) return null
        val scale = minOf(1f, DeviceCodec.MAX_ARTWORK_PX.toFloat() / maxOf(src.width, src.height))
        val w = maxOf(1, (src.width * scale).toInt())
        val h = maxOf(1, (src.height * scale).toInt())
        val flat = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
        try {
            val canvas = Canvas(flat)
            canvas.drawColor(Color.WHITE) // JPEG has no alpha
            canvas.drawBitmap(Bitmap.createScaledBitmap(src, w, h, true), 0f, 0f, null)
            var quality = 85
            while (quality >= 30) {
                val out = ByteArrayOutputStream()
                flat.compress(Bitmap.CompressFormat.JPEG, quality, out)
                if (out.size() <= DeviceCodec.MAX_ARTWORK_BYTES) return out.toByteArray()
                quality -= 15
            }
            return null
        } finally {
            flat.recycle()
        }
    }

    private companion object {
        const val DEBOUNCE_MS = 150L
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
    val media: MediaBridge = MediaBridge(app) { emit(TelemetryPush.Media(media.state(false))) }
    val call: CallStateMonitor = CallStateMonitor(app, prefs) { emit(TelemetryPush.Call(call.state())) }
    val theme: PhoneThemeBridge = PhoneThemeBridge(app) { emit(TelemetryPush.Theme(it)) }

    private val batteryReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            battery = BatteryReader.fromIntent(intent)
            offerBattery()
        }
    }

    private fun emit(p: TelemetryPush) {
        // F-51: a push racing stop()'s shutdown is dropped, not thrown.
        BackgroundWork.tryExecute(executor) { runCatching { push(p) } }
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
        call.stop()
        theme.stop()
        ring.destroy()
        executor.shutdown()
    }

    fun snapshot(includeArtwork: Boolean): TelemetrySnapshot {
        media.ensureStarted()
        return TelemetrySnapshot(battery, media.state(includeArtwork), call.state(), ring.isRinging)
    }

    private companion object {
        const val BATTERY_MIN_INTERVAL_MS = 2_000L
    }
}

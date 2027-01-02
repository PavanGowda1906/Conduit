package com.conduit.companion

import android.app.Notification
import android.app.PendingIntent
import android.app.Service
import android.content.ComponentName
import android.content.Context
import android.content.BroadcastReceiver
import android.content.Intent
import android.content.IntentFilter
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.wifi.WifiManager
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.Environment
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.SystemClock
import android.widget.Toast
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import java.io.IOException
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.security.SecureRandom
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger

/**
 * Foreground (`connectedDevice`) service serving the Conduit protocol on port `27777`.
 * Binds strictly to `127.0.0.1:27777` by default (`adb forward`). When Wireless Mode is enabled
 * AND paired credentials exist, binds `0.0.0.0:27777` guarded by [LanAccessGuard] and
 * advertises `_conduit._tcp` via [NsdAdvertiser]. One authenticated client at a time; a new
 * connection replaces the old one so a reconnecting Mac never gets stuck behind a dead socket.
 */
class CompanionService : Service() {
    private val random = SecureRandom()
    /** Monotonic clock: setting the phone's clock back must not lengthen a lockout. */
    private val accessGuard = LanAccessGuard(clockMs = SystemClock::elapsedRealtime)
    /** Loopback is exempt from [accessGuard]'s slots (it carries USB), so it has its own cap (F-07). */
    private val loopbackLimiter = HandshakeLimiter()
    /** One Keystore decrypt per admission epoch, not per connection (F-07). */
    private val secretCache = SecretCache {
        SecureKeyStore(filesDir).load()?.let { creds ->
            try {
                creds.sessionKey.copyOf()
            } finally {
                creds.wipe()
            }
        }
    }
    /** Set on the main thread, read on the accept thread (R-55). */
    @Volatile
    private var nsdAdvertiser: NsdAdvertiser? = null
    /** BLE "here are my addresses" for the paired Mac (anywhere-link Phase 1); follows the LAN listener. */
    @Volatile
    private var bleBeacon: BleBeacon? = null

    /** This service's accept loop owns [listenerStatus] while it runs (R-55). */
    private val listenerOwner = Any()

    @Volatile
    private var running = false
    @Volatile
    private var serverSocket: ServerSocket? = null
    private var acceptThread: Thread? = null
    /** Bumped on every rebind request; the accept loop rebinds whenever it changes. */
    private val bindGeneration = AtomicInteger(0)
    private var telemetryBridge: TelemetryBridge? = null
    private var deviceBackend: DeviceBackend = DeviceBackend.Unavailable
    private var shareBackend: ShareBackend = ShareBackend.Unavailable
    private var mediaCoordinator: WirelessMediaCoordinator? = null
    private var cameraStreamer: WirelessCameraStreamer? = null
    private var mirrorStreamer: WirelessMirrorStreamer? = null
    /** Extra foreground-service types held only while a wireless stream needs them. */
    @Volatile
    private var cameraTypeHeld = false

    @Volatile
    private var projectionTypeHeld = false

    /** A wireless camera stream holds the camera right now; shown on the ongoing notification (F-27). */
    @Volatile
    private var cameraStreaming = false
    private val fgsLock = Any()
    private val mainHandler = Handler(Looper.getMainLooper())
    private val lanChanges = LanChangeTracker()

    /** Reads interfaces off the main thread after a burst of network callbacks. */
    private val networkWorker = Executors.newSingleThreadExecutor { r ->
        Thread(r, "conduit-network").apply { isDaemon = true }
    }

    /**
     * The network settled: announce the phone again if it can be reached on other addresses now.
     * The listener itself stays open. It is bound to every interface (or to loopback), so it needs
     * no rebind, and closing it here refused the computer in the very moment it came back.
     */
    private val networkSettled = Runnable {
        BackgroundWork.tryExecute(networkWorker) {
            if (lanChanges.settle(NetworkAddressHelper.lanAddressKeys())) nsdAdvertiser?.reannounce()
        }
    }

    /** `startForeground` succeeded in this run ([revive] asks again while it has not). */
    @Volatile
    private var promoted = false

    /** Sweeps stale share staging on a timer (F-17); the deletes run off the main thread. */
    private val shareSweep = object : Runnable {
        override fun run() {
            if (!running) return
            val staging = ShareHandoff.staging(this@CompanionService)
            Thread({ runCatching { staging.sweep() } }, "conduit-share-sweep").apply {
                isDaemon = true
                start()
            }
            mainHandler.postDelayed(this, ShareStaging.SWEEP_INTERVAL_MS)
        }
    }

    /** Title, text and buttons of the ongoing notification as last built. */
    private var shownOngoing: Any? = null

    /** The computer came or went, or its name became known: post the ongoing notification again if it says something else now. */
    private val ongoingRefresh = Runnable {
        val before = shownOngoing
        if (running) buildNotification().let { if (shownOngoing != before) post(it) }
    }
    private val ongoingChanged: () -> Unit = {
        mainHandler.removeCallbacks(ongoingRefresh)
        mainHandler.post(ongoingRefresh)
    }

    /** The last [pauseTick] saw a pause. */
    @Volatile
    private var pauseShown = false

    /**
     * Keeps the minutes on the notification and the screens current, and tells the computer when
     * the pause is over. Whether a connection is refused never depends on it (the clock is asked).
     */
    private val pauseTick: Runnable = object : Runnable {
        override fun run() {
            mainHandler.removeCallbacks(this)
            if (!running) return
            val state = CompanionPrefs.pause(this@CompanionService).checkpoint()
            val over = pauseShown && state == PauseState.None
            if (!pauseShown && state == PauseState.None) return
            pauseShown = state != PauseState.None
            updateNotification(telemetryBridge?.ring?.isRinging == true)
            CompanionLiveState.changed()
            if (state is PauseState.Timed) mainHandler.postDelayed(this, PauseClock.nextChangeMs(state.anchor.leftMs))
            // The computer asks only every few seconds while paused: a fresh announcement on
            // Wi-Fi makes it try at once.
            if (over) BackgroundWork.tryExecute(networkWorker) { nsdAdvertiser?.reannounce() }
        }
    }
    private var networkCallback: ConnectivityManager.NetworkCallback? = null
    private var apStateReceiver: BroadcastReceiver? = null
    /** Screen on/off and unlock: a running mirror re-sends its state with the lock flag. */
    private var lockReceiver: BroadcastReceiver? = null
    private var appsBridge: AppsBridge? = null
    private var cameraBridge: CameraOrientationBridge? = null
    private var screenshotBridge: ScreenshotObserverBridge? = null
    @Volatile
    private var cachedAppVersion: String = "0"

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        running = true
        isRunning = true
        activeInstance = this
        ShareNotice.clearLeftovers(this)
        listenerStatus.claim(listenerOwner)
        accessGuard.clear()
        bridgeInstance = AdbBridgeController(PrefsAdbBridgeStore(this), onSessionsChanged = CompanionLiveState::changed) { status ->
            // Keep the Mac's view current when the switch or port changes from either side.
            sessions.current?.sendPush(AdbBridgeWire.TOPIC_STATE, AdbBridgeWire.encodeStatus(status))
            CompanionLiveState.changed()
        }
        nsdAdvertiser = NsdAdvertiser(this, loadSecret = ::loadPairedSecret)
        bleBeacon = BleBeacon(
            this,
            loadSecret = ::loadPairedSecret,
            candidates = { NetworkAddressHelper.lanReportIps().map { BleCandidate(it, PORT) } },
        )
        val telemetry = TelemetryBridge(
            context = this,
            push = { event -> sessions.current?.pushTelemetry(event) },
            onRingChanged = ::updateNotification,
        )
        telemetryBridge = telemetry
        telemetryInstance = telemetry
        deviceBackend = DefaultDeviceBackend(ClipboardBridge(AndroidClipboardPlatform(this), ::showClipReceived), telemetry)
        telemetry.start()
        registerNetworkWatchers()
        appsBridge = AppsBridge(this)
        cameraBridge = CameraOrientationBridge(this)
        @Suppress("DEPRECATION") // the canonical root of primary shared storage
        val storage = Environment.getExternalStorageDirectory()
        val jail = PathJail(storage)
        // Staged share-sheet files never outlive a service run.
        val staging = ShareHandoff.staging(this)
        staging.clear()
        shareBackend = AndroidShareBackend(this, staging, jail)
        screenshotBridge = ScreenshotObserverBridge(
            platform = AndroidScreenshotWatchPlatform(this, jail),
            jail = jail,
            emit = { event -> sessions.current?.pushScreenshot(event) ?: false },
        )
        val camera = WirelessCameraStreamer(
            this,
            promote = { on ->
                // Set first: a successful re-promotion rebuilds the notification from this flag.
                cameraStreaming = on
                val ok = setStreamingType(camera = on)
                if (!ok) {
                    if (on) cameraStreaming = false
                    // A refused re-promotion posts nothing itself, and another refresh may have
                    // shown the flag meanwhile: repost so the row matches the camera state.
                    updateNotification(false)
                }
                ok
            },
            // Only a notification is offered here (no activity start), so only it counts (R-53).
            needsPhoneTap = { postMediaPrompt(MEDIA_CAMERA_PROMPT_ID, CameraStreamActivity::class.java, 0) },
            clearPhoneTap = { cancelMediaPrompt(MEDIA_CAMERA_PROMPT_ID) },
        )
        val mirror = WirelessMirrorStreamer(
            this,
            promote = { on -> setStreamingType(projection = on) },
            requestConsent = { id -> launchMirrorConsent(id) },
            clearConsentPrompt = {
                synchronized(consentLock) {
                    consentPendingStream = 0
                    cancelMediaPrompt(MEDIA_MIRROR_PROMPT_ID)
                }
            },
        )
        cameraStreamer = camera
        mirrorStreamer = mirror
        mediaCoordinator = WirelessMediaCoordinator(
            camera, mirror, AccessibilityInputPlatform,
            phoneLocked = { getSystemService(android.app.KeyguardManager::class.java)?.isKeyguardLocked == true },
        )
        registerLockWatcher()
        mainHandler.postDelayed(shareSweep, ShareStaging.SWEEP_INTERVAL_MS)
        CompanionLiveState.subscribe(ongoingChanged)
        // The notification names the computer, also when Android started Conduit without the app.
        if (!PairingSessionManager.currentSnapshot().loaded) PairingSessionManager.refreshAsync(this)
        pauseTick.run()
    }

    /** `connectedDevice` always; `camera` / `mediaProjection` only while a wireless stream runs. */
    private fun foregroundTypes(): Int {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return 0
        var t = ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE
        if (projectionTypeHeld) t = t or ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION
        if (cameraTypeHeld && Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            t = t or ServiceInfo.FOREGROUND_SERVICE_TYPE_CAMERA
        }
        return t
    }

    /**
     * Re-promotes the running foreground service with the extra type turned on or off. Returns
     * false when Android refuses it (no permission, or a while-in-use type from the background on
     * Android 14+), in which case the previous types stay in force.
     */
    private fun setStreamingType(camera: Boolean? = null, projection: Boolean? = null): Boolean = synchronized(fgsLock) {
        val prevCamera = cameraTypeHeld
        val prevProjection = projectionTypeHeld
        camera?.let { cameraTypeHeld = it }
        projection?.let { projectionTypeHeld = it }
        try {
            ServiceCompat.startForeground(this, NOTIFICATION_ID, buildNotification(), foregroundTypes())
            promoted = true
            true
        } catch (_: SecurityException) {
            cameraTypeHeld = prevCamera
            projectionTypeHeld = prevProjection
            false
        } catch (_: IllegalStateException) {
            // ForegroundServiceStartNotAllowedException / InvalidForegroundServiceTypeException.
            cameraTypeHeld = prevCamera
            projectionTypeHeld = prevProjection
            false
        }
    }

    /** Guards [consentPendingStream] so a late notification never posts after the answer. */
    private val consentLock = Any()

    /** The stream whose consent screen is out and unanswered; 0 when none. */
    private var consentPendingStream = 0

    /** The stream whose [MirrorConsentActivity] actually opened (Android did not block it). */
    @Volatile
    private var consentOpenedStream = 0

    /**
     * Android blocks activity starts from the background. When Conduit Input (the accessibility
     * service) is on, the consent screen is started from its context: the system binds it with
     * `BIND_ALLOW_BACKGROUND_ACTIVITY_STARTS`, and with `PROJECT_MEDIA` granted once over USB
     * the consent then completes with no dialog at all. The heads-up notification follows only
     * when the activity never opened within [CONSENT_PROMPT_DELAY_MS] (an OEM that still blocked
     * the start); when that notification cannot be shown either, the stream ends at once as
     * `PermissionMissing` (R-53) instead of waiting out the consent timeout. Without the
     * service, the screen is started directly (works while Conduit is foreground) and offered as
     * a notification at once.
     */
    private fun launchMirrorConsent(streamId: Int): Boolean {
        // A sleeping screen captures as black: wake it, like Office Kit does. The keyguard stays;
        // the user unlocks through the mirror. Only the authenticated paired Mac gets here.
        wakeScreenForMirror()
        val intent = Intent(this, MirrorConsentActivity::class.java)
            .putExtra(MirrorConsentActivity.EXTRA_STREAM_ID, streamId)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_NO_ANIMATION)
        val visible = appVisible()
        synchronized(consentLock) { consentPendingStream = streamId }
        val viaInput = ConduitInputAccessibilityService.instance
            ?.let { svc -> runCatching { svc.startActivity(intent) }.isSuccess } == true
        if (viaInput) {
            mainHandler.postDelayed({
                val unshown = synchronized(consentLock) {
                    if (consentPendingStream != streamId || consentOpenedStream == streamId) {
                        false
                    } else {
                        !postMediaPrompt(MEDIA_MIRROR_PROMPT_ID, MirrorConsentActivity::class.java, streamId)
                    }
                }
                if (unshown) mirrorStreamer?.consentPromptUnavailable(streamId)
            }, CONSENT_PROMPT_DELAY_MS)
            return true
        }
        runCatching { startActivity(intent) }
        val posted = postMediaPrompt(MEDIA_MIRROR_PROMPT_ID, MirrorConsentActivity::class.java, streamId)
        // R-53: report "nothing shown" instead of waiting forever in AwaitingConsent.
        return ConsentWait.promptShown(notificationPosted = posted, appVisible = visible)
    }

    /** A copy of the paired session secret, or null; the caller wipes it. */
    private fun loadPairedSecret(): ByteArray? =
        SecureKeyStore(filesDir).load()?.let { creds ->
            try {
                creds.sessionKey.copyOf()
            } finally {
                creds.wipe()
            }
        }

    /** Turns the display on if it is off; the system's own timeout turns it off again. */
    @Suppress("DEPRECATION") // SCREEN_BRIGHT_WAKE_LOCK + ACQUIRE_CAUSES_WAKEUP is still the only service-side wake.
    private fun wakeScreenForMirror() {
        val pm = getSystemService(android.os.PowerManager::class.java) ?: return
        if (pm.isInteractive) return
        runCatching {
            pm.newWakeLock(
                android.os.PowerManager.SCREEN_BRIGHT_WAKE_LOCK or android.os.PowerManager.ACQUIRE_CAUSES_WAKEUP,
                "conduit:mirror-wake",
            ).acquire(MIRROR_WAKE_MS)
        }
    }

    /**
     * Conduit has a foreground activity, so a direct activity start is not blocked. Must be
     * IMPORTANCE_FOREGROUND (100): this process always holds a foreground service, which alone
     * reports IMPORTANCE_FOREGROUND_SERVICE (125) and does not allow background activity starts.
     */
    private fun appVisible(): Boolean {
        val info = android.app.ActivityManager.RunningAppProcessInfo()
        android.app.ActivityManager.getMyMemoryState(info)
        return info.importance <= android.app.ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND
    }

    /** Posts the heads-up prompt; false when notifications are off or the post was refused. */
    private fun postMediaPrompt(id: Int, activity: Class<*>, streamId: Int): Boolean {
        val nm = NotificationManagerCompat.from(this)
        if (!nm.areNotificationsEnabled()) return false
        val channel = getSystemService(android.app.NotificationManager::class.java)
        if (channel?.getNotificationChannel(MEDIA_CHANNEL_ID) == null) {
            channel?.createNotificationChannel(
                android.app.NotificationChannel(
                    MEDIA_CHANNEL_ID, getString(R.string.media_channel_name), android.app.NotificationManager.IMPORTANCE_HIGH,
                ),
            )
        }
        val open = Intent(this, activity)
            .putExtra(MirrorConsentActivity.EXTRA_STREAM_ID, streamId)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        val tap = PendingIntent.getActivity(this, id, open, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        val camera = id == MEDIA_CAMERA_PROMPT_ID
        val n = NotificationCompat.Builder(this, MEDIA_CHANNEL_ID)
            .setSmallIcon(if (camera) android.R.drawable.ic_menu_camera else android.R.drawable.ic_menu_slideshow)
            .setContentTitle(getString(if (camera) R.string.media_camera_prompt_title else R.string.media_mirror_prompt_title))
            .setContentText(getString(if (camera) R.string.media_camera_prompt_text else R.string.media_mirror_prompt_text))
            .setContentIntent(tap)
            .setAutoCancel(true)
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setCategory(NotificationCompat.CATEGORY_CALL)
            .setTimeoutAfter(MEDIA_PROMPT_TIMEOUT_MS)
            .build()
        return try {
            nm.notify(id, n)
            true
        } catch (_: SecurityException) {
            // POST_NOTIFICATIONS revoked: the stream ends as PermissionMissing (R-53).
            false
        }
    }

    private fun cancelMediaPrompt(id: Int) {
        NotificationManagerCompat.from(this).cancel(id)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val type = foregroundTypes()
        if (intent?.action == ACTION_STOP_RING) telemetryBridge?.ring?.stop()
        if (intent?.action == ACTION_STOP_CAMERA) {
            // Tells the Mac over the session socket, so never on the main thread.
            mediaCoordinator?.let { coordinator ->
                Thread({ coordinator.stopCameraFromPhone() }, "conduit-stop-camera").apply {
                    isDaemon = true
                    start()
                }
            }
        }
        // startForegroundService() requires startForeground() before any stop, even when refusing.
        // A sticky restart from the background can be refused (F-29): stop cleanly instead of crashing.
        if (ForegroundStart.attempt { ServiceCompat.startForeground(this, NOTIFICATION_ID, buildNotification(), type) }) {
            promoted = true
        } else if (!promoted && !RevivalPolicy.mayServeUnpromoted(
                startedForForeground = intent != null && intent.action != ACTION_REVIVE,
                listenerBound = NotificationRelayService.bound,
            )
        ) {
            stopSelf(startId)
            return START_NOT_STICKY
        }
        // F-50: no intent extra can undo "turned off by you" (the service is exported to DUMP
        // holders). The app's own starts clear the flag in-process before starting ([start],
        // [startByUser]); the Mac's adb `am start-foreground-service` and sticky restarts cannot.
        if (CompanionPrefs.isUserDisabled(this)) {
            ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
            stopSelf(startId)
            return START_NOT_STICKY
        }
        startServerIfNeeded()
        if (intent?.action == ACTION_RELOAD_WIRELESS) {
            // Fresh pairing: drop any session still keyed to the previous secret, then rebind
            // :27777 on 0.0.0.0 and (re)advertise NSD so the Mac can dial in immediately.
            if (intent.getBooleanExtra(EXTRA_CREDENTIALS_CHANGED, false)) {
                accessGuard.clear()
                // Detach now so only the stale session is closed; close() can wait on an
                // in-flight write, so it never runs on the main thread. Revoking also refuses any
                // handshake that started with the previous key (R-50).
                val stale = sessions.revokeAndDetach()
                secretCache.wipe()
                Thread({
                    closeRevoked(stale)
                    // A new pairing never inherits the previous one's bridge switch or port.
                    revokeAdbBridge(this)
                }, "conduit-reload").apply {
                    isDaemon = true
                    start()
                }
            }
            triggerRebind(disconnectLanSessions = false)
        }
        telemetryBridge?.refreshSources()
        NotificationRelayService.requestRebindIfNeeded(this)
        // Not in the foreground: the notification listener brings it back, not a restart loop.
        return if (promoted) START_STICKY else START_NOT_STICKY
    }

    override fun onDestroy() {
        running = false
        isRunning = false
        listenerStatus.publish(listenerOwner, ListenerState.Stopped)
        if (activeInstance === this) activeInstance = null
        unregisterNetworkWatchers()
        lockReceiver?.let { runCatching { unregisterReceiver(it) } }
        lockReceiver = null
        networkWorker.shutdown()
        // Removed with the foreground state; a run that never got it posted the row itself.
        if (!promoted) NotificationManagerCompat.from(this).cancel(NOTIFICATION_ID)
        mainHandler.removeCallbacks(shareSweep)
        mainHandler.removeCallbacks(pauseTick)
        CompanionLiveState.unsubscribe(ongoingChanged)
        mainHandler.removeCallbacks(ongoingRefresh)
        nsdAdvertiser?.stop()
        nsdAdvertiser = null
        bleBeacon?.stop()
        bleBeacon = null
        accessGuard.clear()
        runCatching { serverSocket?.close() }
        sessions.revokeAndDetach()?.close()
        secretCache.wipe()
        // Settings are kept; the sessions cannot outlive the service.
        bridgeInstance?.closeAllSessions()
        bridgeInstance = null
        // Restores the alarm volume if a ring is active.
        telemetryBridge?.stop()
        if (telemetryInstance === telemetryBridge) telemetryInstance = null
        telemetryBridge = null
        cameraBridge?.destroy()
        cameraBridge = null
        screenshotBridge?.close()
        screenshotBridge = null
        appsBridge = null
        ClipImageProvider.clear()
        mediaCoordinator?.stopAll()
        mediaCoordinator = null
        cameraStreamer?.release()
        cameraStreamer = null
        mirrorStreamer?.release()
        mirrorStreamer = null
        ShareHandoff.staging(this).clear()
        shareBackend = ShareBackend.Unavailable
        super.onDestroy()
    }

    private fun buildNotification(): Notification {
        val pause = CompanionPrefs.pause(this).current()
        val pairing = PairingSessionManager.currentSnapshot()
        val (state, actions) = OngoingNotificationModel.select(
            ringing = telemetryBridge?.ring?.isRinging == true,
            cameraActive = cameraStreaming,
            paused = pause != PauseState.None,
            connected = sessions.shownRouteIsLan() != null,
            bindFailing = listenerStatus.state is ListenerState.BindFailing,
            paired = pairing.isPaired || !pairing.loaded,
        )
        val minutes = (pause as? PauseState.Timed)?.let { PauseClock.minutesLeft(it.anchor.leftMs) }
        val (title, text) = OngoingNotificationModel.lines(state, pairing.deviceName, minutes)
        shownOngoing = Triple(title, text, actions)
        val builder = NotificationCompat.Builder(this, CHANNEL_ID)
            .setContentTitle(title)
            .setContentText(text)
            .setSmallIcon(R.drawable.ic_conduit)
            .setContentIntent(openApp())
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setPriority(NotificationCompat.PRIORITY_LOW)
        for (action in actions) {
            when (action) {
                OngoingAction.StopRinging -> builder.addAction(0, getString(R.string.action_stop_ringing), serviceAction(0, ACTION_STOP_RING))
                // Explicit intent to this service, immutable (F-27).
                OngoingAction.StopCamera -> builder.addAction(0, getString(R.string.action_stop_camera), serviceAction(2, ACTION_STOP_CAMERA))
                OngoingAction.Reconnect -> builder.addAction(
                    0, getString(R.string.action_reconnect),
                    PendingIntent.getBroadcast(
                        this, 3,
                        Intent(this, ReconnectReceiver::class.java).setAction(ReconnectReceiver.ACTION_RECONNECT),
                        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
                    ),
                )
                OngoingAction.SendClipboard -> {
                    val sendClipboard = PendingIntent.getActivity(
                        this, 1,
                        Intent(this, ClipboardPushActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
                    )
                    builder.addAction(0, getString(R.string.action_send_clipboard), sendClipboard)
                }
            }
        }
        return builder.build()
    }

    /** As from the launcher: an open Conduit comes to the front instead of starting a second time. */
    private fun openApp(): PendingIntent = PendingIntent.getActivity(
        this, 4, Intent.makeMainActivity(ComponentName(this, MainActivity::class.java)).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
        PendingIntent.FLAG_IMMUTABLE,
    )

    private fun serviceAction(requestCode: Int, action: String): PendingIntent = PendingIntent.getService(
        this, requestCode,
        Intent(this, CompanionService::class.java).setAction(action),
        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )

    /** A short message that the computer put something on the clipboard here, never what. */
    private fun showClipReceived(image: Boolean) {
        if (!CompanionPrefs.clipNotice(this)) return
        val text = if (image) R.string.clipboard_received_image else R.string.clipboard_received_text
        mainHandler.post { Toast.makeText(applicationContext, text, Toast.LENGTH_SHORT).show() }
    }

    /** Swaps the ongoing row to show (or drop) the "Stop ringing" action. */
    private fun updateNotification(@Suppress("UNUSED_PARAMETER") ringing: Boolean) {
        if (running) post(buildNotification())
    }

    private fun post(ongoing: Notification) {
        try {
            NotificationManagerCompat.from(this).notify(NOTIFICATION_ID, ongoing)
        } catch (_: SecurityException) {
            // POST_NOTIFICATIONS revoked; the ring still stops on timeout or from the Mac.
        }
    }

    @Synchronized
    private fun startServerIfNeeded() {
        if (acceptThread?.isAlive == true) return
        // No key read here: the accept loop's first load also migrates a legacy session.key (R-51).
        val keyStore = SecureKeyStore(filesDir)
        cachedAppVersion = appVersion()
        acceptThread = Thread({ acceptLoop(keyStore) }, "conduit-accept").also {
            it.isDaemon = true
            it.start()
        }
    }

    private fun appVersion(): String =
        runCatching { packageManager.getPackageInfo(packageName, 0).versionName }.getOrNull() ?: "0"

    private fun acceptLoop(keyStore: SecureKeyStore) {
        var bindFailures = 0
        while (running) {
            val generation = bindGeneration.get()
            val creds = keyStore.load()
            val peerId = creds?.peerId
            creds?.wipe()
            val wireless = CompanionPrefs.isWirelessEnabled(this)
            val lanEnabled = wireless && !peerId.isNullOrBlank()
            // Paired, but the credentials did not load this time (a keystore hiccup): the loopback
            // bind below is temporary, so try again soon instead of staying off the LAN until the
            // next network change.
            if (wireless && creds == null && keyStore.hasStoredCredentials()) {
                mainHandler.removeCallbacks(credentialsRetry)
                mainHandler.postDelayed(credentialsRetry, CREDENTIALS_RETRY_MS)
            }

            val server = try {
                ServerSocket().apply {
                    reuseAddress = true
                    if (lanEnabled) {
                        bind(InetSocketAddress(PORT), 8)
                    } else {
                        bind(InetSocketAddress(LOOPBACK, PORT), 2)
                    }
                }
            } catch (_: IOException) {
                // R-55: a closed port is shown as such, not as "waiting for your Mac".
                bindFailures += 1
                if (listenerStatus.publish(listenerOwner, ListenerState.BindFailing(bindFailures)) && bindFailures == 1) {
                    updateNotification(telemetryBridge?.ring?.isRinging == true)
                }
                nsdAdvertiser?.stop()
                bleBeacon?.sync(enabled = false)
                sleepQuietly(BIND_RETRY_MS)
                continue
            }
            serverSocket = server
            if (bindGeneration.get() != generation) {
                // A rebind was requested while binding (e.g. credentials just saved): start over.
                serverSocket = null
                runCatching { server.close() }
                continue
            }
            bindFailures = 0
            // Advertise only once the listener is actually accepting on the LAN.
            listenerStatus.publish(listenerOwner, if (lanEnabled) ListenerState.Lan else ListenerState.Loopback)
            nsdAdvertiser?.sync(enabled = lanEnabled, peerId = peerId, port = PORT)
            bleBeacon?.sync(enabled = lanEnabled)
            updateNotification(telemetryBridge?.ring?.isRinging == true)
            try {
                while (running) {
                    val client = server.accept()
                    val remoteAddr = client.inetAddress
                    val loopback = remoteAddr?.isLoopbackAddress == true
                    if (!lanEnabled && !loopback) {
                        runCatching { client.close() }
                        continue
                    }
                    // F-08: the wildcard bind also hears cellular and VPN interfaces; only a peer
                    // on a Wi-Fi, hotspot or Ethernet subnet gets as far as the handshake.
                    if (!loopback && !NetworkAddressHelper.isLanPeer(client.localAddress, remoteAddr)) {
                        runCatching { client.close() }
                        continue
                    }
                    val (admit, permit) = accessGuard.admit(remoteAddr)
                    if (admit != LanAccessGuard.AdmitResult.LOOPBACK &&
                        admit != LanAccessGuard.AdmitResult.LAN_PERMIT
                    ) {
                        runCatching { client.close() }
                        continue
                    }
                    if (admit == LanAccessGuard.AdmitResult.LOOPBACK && !loopbackLimiter.tryAcquire()) {
                        // Too many unauthenticated loopback handshakes at once (F-07).
                        runCatching { client.close() }
                        continue
                    }
                    val paused = CompanionPrefs.isPaused(this)
                    // The timer stands still while the phone sleeps; the clock does not.
                    if (!paused && pauseShown) mainHandler.post(pauseTick)
                    if (paused) {
                        // Disconnected from the phone: answer the Mac's reconnects with "paused"
                        // (it waits quietly instead of asking to re-pair) until the pause ends. Admitted
                        // through the same LAN guard and unauthenticated-slot limit as a session.
                        Thread({
                            try {
                                if (!refusePaused(client)) accessGuard.recordIncomplete(remoteAddr)
                            } finally {
                                releaseAdmission(admit, permit)
                            }
                        }, "conduit-paused").apply {
                            isDaemon = true
                            start()
                        }
                        continue
                    }
                    Thread({ serve(client, remoteAddr, admit, permit) }, "conduit-session").apply {
                        isDaemon = true
                        start()
                    }
                }
            } catch (_: IOException) {
                // socket closed (service stopping or rebinding LAN <-> loopback); loop rebinds if still running
            } finally {
                if (serverSocket === server) serverSocket = null
                runCatching { server.close() }
            }
        }
        listenerStatus.publish(listenerOwner, ListenerState.Stopped)
        nsdAdvertiser?.stop()
        bleBeacon?.sync(enabled = false)
    }

    /** Gives back the unauthenticated slot [admit] took: the LAN guard's or the loopback cap's. */
    private fun releaseAdmission(admit: LanAccessGuard.AdmitResult, permit: LanAccessGuard.Permit?) {
        if (admit == LanAccessGuard.AdmitResult.LOOPBACK) {
            loopbackLimiter.release()
        } else {
            accessGuard.releaseUnauthSlot(permit)
        }
    }

    /** False when the peer went away or never asked for anything. */
    private fun refusePaused(socket: Socket): Boolean = try {
        socket.soTimeout = PRE_AUTH_TIMEOUT_MS
        PreAuthRefusal.answerPaused(socket.getInputStream(), socket.getOutputStream())
    } catch (_: IOException) {
        false
    } finally {
        runCatching { socket.close() }
    }

    private fun serve(
        socket: Socket,
        remoteAddr: InetAddress?,
        admit: LanAccessGuard.AdmitResult,
        permit: LanAccessGuard.Permit?,
    ) {
        val slotReleased = AtomicBoolean(false)
        fun releaseSlotOnce() {
            if (slotReleased.compareAndSet(false, true)) {
                releaseAdmission(admit, permit)
            }
        }

        // The admission token is taken before the key is read (R-50): a revoke after this point
        // makes the session uninstallable even if its handshake succeeds.
        val token = sessions.token()
        val secret = secretCache.copyFor(token)
        if (secret == null) {
            releaseSlotOnce()
            runCatching { socket.close() }
            return
        }

        val isLanSocket = admit == LanAccessGuard.AdmitResult.LAN_PERMIT
        var authCompleted = false
        try {
            SessionSocket.tune(socket)
            // Strict 3s pre-auth read deadline; elevated to 15s only after Protocol v3 mutual auth succeeds.
            socket.soTimeout = PRE_AUTH_TIMEOUT_MS
            val input = socket.getInputStream()
            val output = socket.getOutputStream()
            // Authenticate first: the role comes from the authenticated transcript, and only then
            // do we decide whether this socket gets the RPC surface or the ADB bridge.
            val auth = SessionAuth.accept(secret, input, output, ByteArray(Auth.NONCE_LEN).also(random::nextBytes))
            authCompleted = true
            releaseSlotOnce()
            accessGuard.recordSuccess(remoteAddr)
            runCatching { socket.soTimeout = READ_TIMEOUT_MS }
            when (auth.role) {
                SessionRole.Control ->
                    serveControl(auth.aead, input, output, isLanSocket, isLanSocket && NetworkAddressHelper.isEthernet(socket.localAddress), token)
                SessionRole.AdbBridge -> serveBridge(auth.aead, input, output, token)
            }
        } catch (e: IOException) {
            // Timeouts, AuthException and ProtocolException are all IOExceptions (audit 4.3).
            if (!authCompleted && running) {
                if (HandshakeFailure.counts(e)) {
                    accessGuard.recordFailure(remoteAddr)
                } else {
                    accessGuard.recordIncomplete(remoteAddr)
                }
            }
        } finally {
            releaseSlotOnce()
            java.util.Arrays.fill(secret, 0)
            runCatching { socket.close() }
        }
    }

    /** The one live Control session; a newer one replaces it once authenticated. */
    private fun serveControl(
        aead: AeadSession,
        input: java.io.InputStream,
        output: java.io.OutputStream,
        isLan: Boolean,
        overCable: Boolean,
        token: Int,
    ) {
        if (!isAdmitted(token)) {
            aead.close()
            return
        }
        val session = CompanionSession(
            input = input,
            output = output,
            // Already authenticated by SessionAuth; the session never sees the secret.
            authenticate = { aead },
            // Refused (and closed) when Unpair, Pause, a new pairing or a stop came in meanwhile.
            onAuthenticated = { next -> if (!swapSession(next, isLan, overCable, token)) next.close() },
            backend = NotificationRelayService.backend(this),
            vfs = AndroidVfsBackend.create(this),
            device = deviceBackend,
            apps = appsBridge ?: AppsBackend.Unavailable,
            camera = cameraBridge ?: CameraBackend.Unavailable,
            handoff = screenshotBridge ?: ScreenshotHandoffBackend.Unavailable,
            share = shareBackend,
            media = mediaCoordinator ?: MediaBackend.Unavailable,
            helloProvider = ::helloBody,
            bridge = bridgeInstance ?: AdbBridgeBackend.Unavailable,
            lanStatus = ::lanStatusBody,
        )
        try {
            session.run()
        } finally {
            // Forgotten first: a replaced or dead session must not look alive while it is torn down.
            sessions.clear(session)
            session.close()
            // The screens show the last route for a moment ([SessionRegistry.shownRouteIsLan]).
            mainHandler.postDelayed(CompanionLiveState::changed, SessionRegistry.RECONNECT_GRACE_MS + 50)
        }
    }

    /**
     * An ADB bridge session. It runs alongside the Control session and never touches
     * [swapSession], so opening the bridge cannot disconnect the Mac's control tunnel.
     */
    private fun serveBridge(aead: AeadSession, input: java.io.InputStream, output: java.io.OutputStream, token: Int) {
        val controller = bridgeInstance
        if (controller == null || !isAdmitted(token)) {
            aead.close()
            return
        }
        val session = AdbBridgeSession(
            aead = aead,
            input = input,
            output = output,
            policy = controller::status,
            connect = ::connectToLocalAdbd,
            onClosed = controller::unregister,
        )
        controller.register(session)
        try {
            // A revoke that landed between the check above and register() has already drained the
            // controller, so check again rather than hold sessionLock across register (R-50).
            if (!isAdmitted(token)) return
            session.run()
        } finally {
            session.close()
        }
    }

    /** The only place bridge bytes leave the session: the phone's own loopback, nothing else. */
    private fun connectToLocalAdbd(port: Int): Socket {
        require(AdbBridgeWire.isValidArmedPort(port)) { "armed port out of range" }
        val socket = Socket()
        try {
            socket.tcpNoDelay = true
            socket.connect(InetSocketAddress(LOOPBACK, port), BRIDGE_CONNECT_TIMEOUT_MS)
        } catch (e: IOException) {
            runCatching { socket.close() }
            throw e
        }
        return socket
    }

    /**
     * `sys.lan`, read per call: the listener is on every interface (including a SoftAP `ap0`,
     * whether or not `wlan0` is up) only while Wireless Mode is on and the phone is paired.
     */
    private fun lanStatusBody(): ByteArray {
        val listening = listenerStatus.isLanListening
        return LanStatusCodec.encode(
            LanStatusCodec.LanStatus(
                wirelessEnabled = CompanionPrefs.isWirelessEnabled(this),
                listening = listening,
                port = PORT,
                hosts = if (listening) NetworkAddressHelper.lanReportIps() else emptyList(),
            ),
        )
    }

    /** Built per call so capabilities and bridge status are always current. */
    private fun helloBody(): ByteArray = Rpc.encodeHello(
        Build.VERSION.SDK_INT,
        cachedAppVersion,
        Build.MODEL.orEmpty().take(Rpc.MAX_TEXT_LEN / 2),
        Rpc.CAP_SESSION_ROLES or Rpc.CAP_ADB_BRIDGE or Rpc.CAP_LIVE_INPUT or Rpc.CAP_PLAYER or
            (if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) Rpc.CAP_KEYBOARD else 0),
        bridgeInstance?.status() ?: AdbBridgeStatus.DISABLED,
    )

    /**
     * Wi-Fi joins/leaves, Ethernet, and Mobile Hotspot (SoftAP) changes re-announce
     * `_conduit._tcp`, so the Mac can reach the phone without restarting the app. Bursts of events
     * are collapsed into one look at the addresses ([networkSettled]).
     */
    private fun registerNetworkWatchers() {
        BackgroundWork.tryExecute(networkWorker) { lanChanges.start(NetworkAddressHelper.lanAddressKeys()) }
        val cm = getSystemService(ConnectivityManager::class.java)
        if (cm != null) {
            val callback = object : ConnectivityManager.NetworkCallback() {
                override fun onAvailable(network: Network) = networkEvent()
                override fun onLost(network: Network) {
                    lanChanges.networkLost()
                    networkEvent()
                }
                override fun onLinkPropertiesChanged(network: Network, linkProperties: android.net.LinkProperties) =
                    networkEvent()
            }
            val request = NetworkRequest.Builder()
                .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
                .addTransportType(NetworkCapabilities.TRANSPORT_ETHERNET)
                .build()
            if (runCatching { cm.registerNetworkCallback(request, callback) }.isSuccess) networkCallback = callback
        }
        val receiver = object : BroadcastReceiver() {
            override fun onReceive(context: Context?, intent: Intent?) = networkEvent()
        }
        val filter = IntentFilter().apply {
            addAction(ACTION_WIFI_AP_STATE_CHANGED)
            addAction(ACTION_TETHER_STATE_CHANGED)
            addAction(WifiManager.WIFI_STATE_CHANGED_ACTION)
        }
        if (runCatching {
                ContextCompat.registerReceiver(this, receiver, filter, ContextCompat.RECEIVER_NOT_EXPORTED)
            }.isSuccess
        ) {
            apStateReceiver = receiver
        }
    }

    /** [AdbWifiKeeper] off the main thread; a no-op without the adb-granted permission. */
    private fun keepAdbWifi() {
        val appCtx = applicationContext
        Thread({ runCatching { AdbWifiKeeper.ensure(appCtx) } }, "conduit-adb-wifi").apply {
            isDaemon = true
            start()
        }
    }

    private fun registerLockWatcher() {
        val receiver = object : BroadcastReceiver() {
            override fun onReceive(context: Context?, intent: Intent?) {
                // Sends on the session socket: never on the main thread (NetworkOnMainThread).
                if (intent?.action == Intent.ACTION_SCREEN_ON) {
                    // Rotation timers stop while the CPU sleeps: catch up on the advert tags.
                    bleBeacon?.rotateIfDue()
                    val nsd = nsdAdvertiser
                    if (nsd != null) {
                        Thread({ runCatching { nsd.rotateIfDue() } }, "conduit-nsd-rotate").apply {
                            isDaemon = true
                            start()
                        }
                    }
                }
                val coordinator = mediaCoordinator ?: return
                Thread({ runCatching { coordinator.lockChanged() } }, "conduit-lock-state").apply {
                    isDaemon = true
                    start()
                }
            }
        }
        val filter = IntentFilter().apply {
            addAction(Intent.ACTION_SCREEN_ON)
            addAction(Intent.ACTION_SCREEN_OFF)
            addAction(Intent.ACTION_USER_PRESENT)
        }
        // System broadcasts: exported is required to hear them; they carry nothing private.
        if (runCatching { ContextCompat.registerReceiver(this, receiver, filter, ContextCompat.RECEIVER_EXPORTED) }.isSuccess) {
            lockReceiver = receiver
        }
    }

    private fun unregisterNetworkWatchers() {
        mainHandler.removeCallbacks(networkSettled)
        networkCallback?.let { cb ->
            runCatching { getSystemService(ConnectivityManager::class.java)?.unregisterNetworkCallback(cb) }
        }
        networkCallback = null
        apStateReceiver?.let { runCatching { unregisterReceiver(it) } }
        apStateReceiver = null
    }

    /** Re-runs the bind after credentials failed to load (see [acceptLoop]). */
    private val credentialsRetry = Runnable { if (running) triggerRebind(disconnectLanSessions = false) }

    private fun networkEvent() {
        mainHandler.removeCallbacks(networkSettled)
        mainHandler.postDelayed(networkSettled, NETWORK_SETTLE_MS)
    }

    private fun triggerRebind(disconnectLanSessions: Boolean) {
        if (disconnectLanSessions) {
            // F-54: callers run on the main thread; close() can wait on an in-flight write.
            closeInBackground(sessions.detachLan(), revoked = true)
        }
        secretCache.wipe()
        bindGeneration.incrementAndGet()
        runCatching { serverSocket?.close() }
    }

    /** Whether a session holding admission [token] may still be served (R-50). */
    private fun isAdmitted(token: Int): Boolean = sessions.mayServe(token, CompanionPrefs.isPaused(this), running)

    /** Installs [next] unless its admission [token] was revoked meanwhile; false means refused. */
    private fun swapSession(next: CompanionSession, isLan: Boolean, overCable: Boolean, token: Int): Boolean =
        when (val result = sessions.install(next, isLan, token, CompanionPrefs.isPaused(this), running, overCable)) {
            SessionRegistry.Install.Refused -> false
            is SessionRegistry.Install.Installed -> {
                // Never on this thread: it is about to serve the new session, and closing the old
                // one can wait on a stalled write and deletes its unfinished uploads.
                closeInBackground(result.replaced)
                // The paired Mac reached this phone over the LAN: Wireless debugging (10.7e) only
                // on a network where that Mac is, never on any Wi-Fi the phone joins.
                if (isLan) keepAdbWifi()
                true
            }
        }

    private fun sleepQuietly(ms: Long) {
        try {
            Thread.sleep(ms)
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
        }
    }

    companion object {
        const val PORT = 27777
        const val CHANNEL_ID = "conduit_connection"
        /** Id of the ongoing service row (filtered out of the notification relay). */
        const val NOTIFICATION_ID = 1
        const val ACTION_STOP_RING = "com.conduit.companion.action.STOP_RING"
        const val ACTION_STOP_CAMERA = "com.conduit.companion.action.STOP_CAMERA"
        /** [revive]: never promises a foreground start, so Android may refuse it without a crash. */
        private const val ACTION_REVIVE = "com.conduit.companion.action.REVIVE"
        /** Re-reads Wireless Mode + credentials and rebinds the listener / NSD immediately. */
        const val ACTION_RELOAD_WIRELESS = "com.conduit.companion.action.RELOAD_WIRELESS"
        const val EXTRA_CREDENTIALS_CHANGED = "com.conduit.companion.extra.CREDENTIALS_CHANGED"
        private const val BIND_RETRY_MS = 1_000L
        private const val NETWORK_SETTLE_MS = 750L
        private const val CREDENTIALS_RETRY_MS = 5_000L
        private const val MEDIA_CHANNEL_ID = "conduit_media"
        private const val MEDIA_MIRROR_PROMPT_ID = 2001
        /** How long a consent started through Conduit Input may take before the notification shows. */
        private const val CONSENT_PROMPT_DELAY_MS = 2_500L
        private const val MIRROR_WAKE_MS = 1_000L
        private const val MEDIA_CAMERA_PROMPT_ID = 2002
        private const val MEDIA_PROMPT_TIMEOUT_MS = ConsentWait.PROMPT_TIMEOUT_MS
        // Protected system broadcasts; the SDK has no public constants for them.
        private const val ACTION_WIFI_AP_STATE_CHANGED = "android.net.wifi.WIFI_AP_STATE_CHANGED"
        private const val ACTION_TETHER_STATE_CHANGED = "android.net.conn.TETHER_STATE_CHANGED"
        private const val PRE_AUTH_TIMEOUT_MS = 3_000
        private const val READ_TIMEOUT_MS = 15_000
        /** Loopback connect to adbd: refused instantly when nothing listens, so keep it short. */
        private const val BRIDGE_CONNECT_TIMEOUT_MS = 2_000
        private val LOOPBACK: InetAddress = InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1))

        /** The live Control session and its admission epoch (audit 4.3: [SessionRegistry]). */
        private val sessions = SessionRegistry.shared

        /** The `:27777` listener's state, owned by the running service's accept loop (R-55). */
        private val listenerStatus = ListenerStatus()

        @Volatile
        private var bridgeInstance: AdbBridgeController? = null

        /** The running service's bridge controller, or one over the stored state when it is down. */
        private fun bridge(context: Context): AdbBridgeController =
            bridgeInstance ?: AdbBridgeController(PrefsAdbBridgeStore(context))

        /**
         * Unpair, re-pair or key wipe: closes every bridge session, forgets the armed port and
         * turns `wireless_scrcpy_enabled` off, whether or not the service is running.
         * Blocks on disk, so call it off the main thread.
         */
        fun revokeAdbBridge(context: Context) {
            bridge(context).revoke()
        }

        /**
         * The phone's Wireless scrcpy kill switch (F-18): like [revokeAdbBridge], and latched,
         * so the Mac cannot turn it back on until [allowAdbBridge]. Blocks on disk.
         */
        fun userTurnOffAdbBridge(context: Context) {
            bridge(context).userTurnOff()
        }

        /** The user turned Wireless scrcpy back on on the phone (clears the F-18 latch). Blocks on disk. */
        fun allowAdbBridge(context: Context) {
            bridge(context).userAllow()
        }

        /** Current bridge state for the app's own UI; reads storage when the service is down. */
        fun adbBridgeStatus(context: Context): AdbBridgeStatus = bridge(context).status()

        /** The phone's kill switch is latched off (F-18). */
        fun adbBridgeUserRevoked(context: Context): Boolean = bridge(context).isUserRevoked

        /** Live bridge sessions from the Mac (0 when the service is down). */
        fun adbBridgeSessionCount(): Int = bridgeInstance?.sessionCount ?: 0

        @Volatile
        private var activeInstance: CompanionService? = null

        /** The listener accepts on the LAN right now. */
        val isLanListening: Boolean get() = listenerStatus.isLanListening

        /** The Find My Phone alarm is playing (the paired computer asked for it). */
        val isRinging: Boolean get() = activeInstance?.telemetryBridge?.ring?.isRinging == true

        /** Kind of the wireless media stream that is live right now, if any. */
        val activeMediaKind: MediaKind? get() = activeInstance?.mediaCoordinator?.activeKind

        /** Stops the Find My Phone alarm from the app (same path as the notification action). */
        fun stopRinging(context: Context) {
            if (!isRunning) return
            runCatching {
                context.startService(Intent(context, CompanionService::class.java).setAction(ACTION_STOP_RING))
            }
        }

        /** Ends a camera stream from the app (same path as the notification action). */
        fun stopCameraFromApp(context: Context) {
            if (!isRunning) return
            runCatching {
                context.startService(Intent(context, CompanionService::class.java).setAction(ACTION_STOP_CAMERA))
            }
        }

        /** What the app shows: the live route, or the one of a moment ago while the computer reconnects. */
        val shownRouteIsLan: Boolean? get() = sessions.shownRouteIsLan()
        val shownRouteIsCable: Boolean get() = sessions.shownRouteIsCable()

        @Volatile
        var isRunning = false
            private set(value) {
                val changed = field != value
                field = value
                if (changed) CompanionLiveState.changed()
            }

        @Volatile
        private var telemetryInstance: TelemetryBridge? = null

        /** Closes a session the user (or a new pairing) ended; nothing of it may be picked up again. */
        private fun closeRevoked(session: CompanionSession?) {
            session?.close()
            activeInstance?.mediaCoordinator?.forgetSuspendedMirror()
        }

        /** Closes [session] on a daemon thread: close() can wait on an in-flight write (F-54). */
        private fun closeInBackground(session: CompanionSession?, revoked: Boolean = false) {
            if (session == null && !revoked) return
            Thread({ if (revoked) closeRevoked(session) else session?.close() }, "conduit-close").apply {
                isDaemon = true
                start()
            }
        }

        /**
         * "Disconnect": drops the current session and refuses new ones for [PauseClock.DURATION_MS],
         * or with [untilResumed] until the user reconnects on this phone.
         */
        fun pauseConnections(context: Context, untilResumed: Boolean) {
            val pause = CompanionPrefs.pause(context)
            if (untilResumed) pause.pauseUntilResumed() else pause.pauseForAWhile()
            // Flag first, then revoke: a handshake in flight can no longer install (R-50).
            val stale = sessions.revokeAndDetach()
            // Closing waits on in-flight writes, so never on the main thread.
            Thread({
                closeRevoked(stale)
                // Pause stops every connection from this computer, bridge included.
                bridgeInstance?.closeAllSessions()
            }, "conduit-pause").apply {
                isDaemon = true
                start()
            }
            pauseChanged()
        }

        /** Ends a pause early (or a "stay disconnected"). */
        fun resumeConnections(context: Context) {
            CompanionPrefs.pause(context).resume()
            pauseChanged()
        }

        private fun pauseChanged() {
            activeInstance?.let { it.mainHandler.post(it.pauseTick) }
            CompanionLiveState.changed()
        }

        /** Starts the service on the user's behalf (clears "turned off" and resumes connections). */
        fun startByUser(context: Context) {
            CompanionPrefs.setUserDisabled(context, false)
            if (CompanionPrefs.isPaused(context)) resumeConnections(context)
            val appCtx = context.applicationContext
            ContextCompat.startForegroundService(appCtx, Intent(appCtx, CompanionService::class.java))
        }

        /**
         * Brings the service back after Android ended the process, or into the foreground when it
         * runs without that. Does nothing when it is not wanted ([RevivalPolicy]). From the
         * background Android may refuse the foreground start (unless Conduit's battery use is
         * unrestricted); the plain start still works while the notification listener is bound.
         */
        fun revive(context: Context) {
            val appCtx = context.applicationContext
            val running = isRunning && activeInstance?.promoted == true
            if (!RevivalPolicy.shouldRevive(running, CompanionPrefs.isUserDisabled(appCtx), SecureKeyStore(appCtx.filesDir).hasStoredCredentials())) return
            runCatching { appCtx.startService(Intent(appCtx, CompanionService::class.java).setAction(ACTION_REVIVE)) }
        }

        /** Stops the service and keeps it off until [startByUser]. */
        fun stopByUser(context: Context) {
            CompanionPrefs.setUserDisabled(context, true)
            val appCtx = context.applicationContext
            appCtx.stopService(Intent(appCtx, CompanionService::class.java))
        }

        fun setWirelessEnabled(context: Context, enabled: Boolean) {
            CompanionPrefs.persistWirelessEnabled(context, enabled, commitNow = false)
            onWirelessSettingsChanged(context)
        }

        /**
         * Starts the foreground service (no-op if running). With [reloadWireless] it also forces an
         * immediate LAN rebind on `:27777` + NSD re-advertise; [credentialsChanged] additionally
         * drops sessions authenticated with the previous key.
         */
        fun start(context: Context, reloadWireless: Boolean = false, credentialsChanged: Boolean = false) {
            val appCtx = context.applicationContext
            // Only called for user actions (pairing), so it also clears "turned off by you",
            // in-process: no intent extra carries that (F-50).
            CompanionPrefs.setUserDisabled(appCtx, false)
            val intent = Intent(appCtx, CompanionService::class.java)
            if (reloadWireless) {
                intent.action = ACTION_RELOAD_WIRELESS
                intent.putExtra(EXTRA_CREDENTIALS_CHANGED, credentialsChanged)
            }
            ContextCompat.startForegroundService(appCtx, intent)
        }

        /**
         * Like [start] for a pairing the Mac made over USB: never clears "turned off by you"
         * (F-50), and a start the system refuses from the background is not an error (the Mac's
         * adb hook starts the service next).
         */
        fun startFromMac(context: Context, reloadWireless: Boolean, credentialsChanged: Boolean) {
            val appCtx = context.applicationContext
            if (CompanionPrefs.isUserDisabled(appCtx)) return
            val intent = Intent(appCtx, CompanionService::class.java)
            if (reloadWireless) {
                intent.action = ACTION_RELOAD_WIRELESS
                intent.putExtra(EXTRA_CREDENTIALS_CHANGED, credentialsChanged)
            }
            runCatching { ContextCompat.startForegroundService(appCtx, intent) }
        }

        /**
         * A reverse-dial QR pairing is waiting (plan 1.3): the paired beacon steps aside so the
         * Mac reads the pairing beacon's GATT answer, not this pairing's (same service UUID).
         */
        fun suspendPairedBeacon(suspend: Boolean) {
            val beacon = activeInstance?.bleBeacon ?: return
            if (suspend) beacon.stop() else beacon.sync(enabled = isLanListening)
        }

        /** "Nearby devices" was granted or revoked: the beacon follows the listener again. */
        fun onNearbyPermissionChanged() {
            activeInstance?.bleBeacon?.sync(enabled = isLanListening)
        }

        fun onWirelessSettingsChanged(context: Context) {
            val enabled = CompanionPrefs.isWirelessEnabled(context)
            activeInstance?.let { instance ->
                if (!enabled) {
                    instance.nsdAdvertiser?.stop()
                    instance.bleBeacon?.stop()
                    // Bridge sessions ride the LAN listener that is about to go loopback-only.
                    Thread({ bridgeInstance?.closeAllSessions() }, "conduit-bridge-off").apply {
                        isDaemon = true
                        start()
                    }
                }
                instance.triggerRebind(disconnectLanSessions = !enabled)
            }
        }

        /** Called by the app screen after the user changes Call Awareness or its permissions. */
        fun onCallAwarenessChanged() {
            telemetryInstance?.refreshSources()
        }

        /** An authenticated Mac is attached right now (USB or Wi-Fi). */
        val isClientConnected: Boolean get() = sessions.isClientConnected

        /** Live notification push to the attached Mac; false when none is attached. */
        fun pushNotification(event: NotificationEvent): Boolean = sessions.current?.pushNotification(event) ?: false

        /** From [MirrorConsentActivity]: the one-time screen-capture consent for [streamId]. */
        /** [MirrorConsentActivity] opened: no fallback notification is needed for [streamId]. */
        fun onMirrorConsentOpened(streamId: Int) {
            activeInstance?.consentOpenedStream = streamId
        }

        fun onMirrorConsent(streamId: Int, resultCode: Int, data: Intent?) {
            activeInstance?.mirrorStreamer?.onConsent(streamId, resultCode, data)
        }

        /** From [CameraStreamActivity] while Conduit is in the foreground. */
        fun resumePendingCamera() {
            activeInstance?.cameraStreamer?.resumePending()
        }

        /** Pushes a phone -> Mac share to the active session; false when no Mac is connected. */
        fun pushShare(event: ShareEvent): Boolean = sessions.current?.pushShare(event) ?: false

        /**
         * Call right after new pairing credentials are saved (QR or code), off the main thread:
         * sessions and handshakes keyed to the previous secret are revoked at once, before the
         * reload intent reaches the service (which may be refused from the background).
         */
        fun onCredentialsSaved(context: Context) {
            // The newest pairing wins: an older one still waiting for "Codes match" must not replace it later.
            PairingSessionManager.dropHeld()
            // Pairing is asking for a connection: an older "Disconnect" must not refuse it.
            if (CompanionPrefs.isPaused(context)) resumeConnections(context)
            val stale = sessions.revokeAndDetach()
            activeInstance?.secretCache?.wipe()
            // The beacon re-keys from the new secret at the next listener bind.
            activeInstance?.bleBeacon?.stop()
            closeRevoked(stale)
            // A new pairing never inherits the previous one's bridge switch or port.
            revokeAdbBridge(context)
        }

        /**
         * Immediately severs active sessions (control and ADB bridge), stops the LAN listener and
         * NSD, turns the bridge off, forgets the armed port, and wipes credentials. This is the
         * only production caller of [SecureKeyStore.wipe]. Blocks on disk: call it off the main thread.
         */
        fun unpair(context: Context) {
            PairingSessionManager.cancel()
            // Key first, then revoke (R-50): a connection that takes a fresh token after this can
            // only read the wiped store, and any older token is refused at install time.
            SecureKeyStore(context.filesDir).wipe()
            val stale = sessions.revokeAndDetach()
            activeInstance?.secretCache?.wipe()
            // Loopback (USB) sessions included: revokeAndDetach does not filter by route.
            closeRevoked(stale)
            revokeAdbBridge(context)
            activeInstance?.let { instance ->
                instance.nsdAdvertiser?.stop()
                instance.bleBeacon?.stop()
                instance.accessGuard.clear()
                instance.triggerRebind(disconnectLanSessions = true)
            }
        }
    }
}

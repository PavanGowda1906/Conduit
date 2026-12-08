package com.conduit.companion

import android.app.Notification
import android.app.PendingIntent
import android.app.Service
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
import android.provider.Settings
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import java.io.IOException
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.SocketTimeoutException
import java.security.SecureRandom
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
    private val accessGuard = LanAccessGuard()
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
    private var nsdAdvertiser: NsdAdvertiser? = null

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
    private val networkRebind = Runnable {
        forceNsdRefresh.set(true)
        triggerRebind(disconnectLanSessions = false)
    }
    private val forceNsdRefresh = AtomicBoolean(false)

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
    private var networkCallback: ConnectivityManager.NetworkCallback? = null
    private var apStateReceiver: BroadcastReceiver? = null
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
        loadPaused(this)
        accessGuard.clear()
        bridgeInstance = AdbBridgeController(PrefsAdbBridgeStore(this), onSessionsChanged = CompanionLiveState::changed) { status ->
            // Keep the Mac's view current when the switch or port changes from either side.
            currentSession?.sendPush(AdbBridgeWire.TOPIC_STATE, AdbBridgeWire.encodeStatus(status))
            CompanionLiveState.changed()
        }
        nsdAdvertiser = NsdAdvertiser(this)
        val telemetry = TelemetryBridge(
            context = this,
            push = { event -> currentSession?.pushTelemetry(event) },
            onRingChanged = ::updateNotification,
        )
        telemetryBridge = telemetry
        telemetryInstance = telemetry
        deviceBackend = DefaultDeviceBackend(ClipboardBridge(AndroidClipboardPlatform(this)), telemetry)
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
            emit = { event -> currentSession?.pushScreenshot(event) ?: false },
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
            clearConsentPrompt = { cancelMediaPrompt(MEDIA_MIRROR_PROMPT_ID) },
        )
        cameraStreamer = camera
        mirrorStreamer = mirror
        mediaCoordinator = WirelessMediaCoordinator(camera, mirror, AccessibilityInputPlatform)
        mainHandler.postDelayed(shareSweep, ShareStaging.SWEEP_INTERVAL_MS)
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

    /**
     * Android blocks activity starts from the background, so the consent screen is both started
     * directly (works while Conduit or its accessibility service is foreground) and offered as a
     * heads-up notification the user can tap.
     */
    private fun launchMirrorConsent(streamId: Int): Boolean {
        val intent = Intent(this, MirrorConsentActivity::class.java)
            .putExtra(MirrorConsentActivity.EXTRA_STREAM_ID, streamId)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_NO_ANIMATION)
        val visible = appVisible()
        runCatching { startActivity(intent) }
        val posted = postMediaPrompt(MEDIA_MIRROR_PROMPT_ID, MirrorConsentActivity::class.java, streamId)
        // R-53: report "nothing shown" instead of waiting forever in AwaitingConsent.
        return ConsentWait.promptShown(notificationPosted = posted, appVisible = visible)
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
        if (!ForegroundStart.attempt { ServiceCompat.startForeground(this, NOTIFICATION_ID, buildNotification(), type) }) {
            stopSelf(startId)
            return START_NOT_STICKY
        }
        val userStart = intent?.getBooleanExtra(EXTRA_USER_START, false) == true
        if (userStart) {
            setUserDisabled(this, false)
        } else if (isUserDisabled(this)) {
            // The user turned Conduit off in the app: the Mac's adb `am start-foreground-service`
            // (or a sticky restart) must not turn it back on.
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
                val stale = revokeAndDetach()
                secretCache.wipe()
                Thread({
                    stale?.close()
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
        return START_STICKY
    }

    override fun onDestroy() {
        running = false
        isRunning = false
        isLanListening = false
        if (activeInstance === this) activeInstance = null
        unregisterNetworkWatchers()
        mainHandler.removeCallbacks(shareSweep)
        nsdAdvertiser?.stop()
        nsdAdvertiser = null
        accessGuard.clear()
        runCatching { serverSocket?.close() }
        revokeAndDetach()?.close()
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
        val content = OngoingNotificationModel.select(
            ringing = telemetryBridge?.ring?.isRinging == true,
            cameraActive = cameraStreaming,
            paused = paused,
            lanListening = isLanListening,
        )
        val contentRes = when (content.text) {
            OngoingText.Ringing -> R.string.notification_ringing_text
            OngoingText.Camera -> R.string.notification_camera_text
            OngoingText.Paused -> R.string.notification_text_paused
            OngoingText.Wireless -> R.string.notification_text_wireless
            OngoingText.Usb -> R.string.notification_text
        }
        val builder = NotificationCompat.Builder(this, CHANNEL_ID)
            .setContentTitle(getString(if (content.ringingTitle) R.string.notification_ringing_title else R.string.notification_title))
            .setContentText(getString(contentRes))
            .setSmallIcon(android.R.drawable.stat_sys_data_bluetooth)
            .setOngoing(true)
            .setPriority(NotificationCompat.PRIORITY_LOW)
        for (action in content.actions) {
            when (action) {
                OngoingAction.StopRinging -> builder.addAction(0, getString(R.string.action_stop_ringing), serviceAction(0, ACTION_STOP_RING))
                // Explicit intent to this service, immutable (F-27).
                OngoingAction.StopCamera -> builder.addAction(0, getString(R.string.action_stop_camera), serviceAction(2, ACTION_STOP_CAMERA))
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

    private fun serviceAction(requestCode: Int, action: String): PendingIntent = PendingIntent.getService(
        this, requestCode,
        Intent(this, CompanionService::class.java).setAction(action),
        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )

    /** Swaps the ongoing row to show (or drop) the "Stop ringing" action. */
    private fun updateNotification(@Suppress("UNUSED_PARAMETER") ringing: Boolean) {
        if (!running) return
        try {
            NotificationManagerCompat.from(this).notify(NOTIFICATION_ID, buildNotification())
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
        while (running) {
            val generation = bindGeneration.get()
            val creds = keyStore.load()
            val peerId = creds?.peerId
            creds?.wipe()
            val lanEnabled = isWirelessEnabled(this) && !peerId.isNullOrBlank()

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
                isLanListening = false
                nsdAdvertiser?.stop()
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
            // Advertise only once the listener is actually accepting on the LAN.
            isLanListening = lanEnabled
            if (forceNsdRefresh.getAndSet(false)) {
                nsdAdvertiser?.refresh(enabled = lanEnabled, peerId = peerId, port = PORT)
            } else {
                nsdAdvertiser?.sync(enabled = lanEnabled, peerId = peerId, port = PORT)
            }
            updateNotification(telemetryBridge?.ring?.isRinging == true)
            try {
                while (running) {
                    val client = server.accept()
                    val remoteAddr = client.inetAddress
                    if (!lanEnabled && remoteAddr?.isLoopbackAddress != true) {
                        runCatching { client.close() }
                        continue
                    }
                    val admit = accessGuard.tryAdmit(remoteAddr)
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
                    if (paused) {
                        // Disconnected from the phone: answer the Mac's reconnects with "paused"
                        // (it waits quietly instead of asking to re-pair) until Reconnect. Admitted
                        // through the same LAN guard and unauthenticated-slot limit as a session.
                        Thread({
                            try {
                                refusePaused(client)
                            } finally {
                                releaseAdmission(admit)
                            }
                        }, "conduit-paused").apply {
                            isDaemon = true
                            start()
                        }
                        continue
                    }
                    Thread({ serve(client, remoteAddr, admit) }, "conduit-session").apply {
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
        isLanListening = false
        nsdAdvertiser?.stop()
    }

    /** Gives back the unauthenticated slot [admit] took: the LAN guard's or the loopback cap's. */
    private fun releaseAdmission(admit: LanAccessGuard.AdmitResult) {
        if (admit == LanAccessGuard.AdmitResult.LOOPBACK) {
            loopbackLimiter.release()
        } else {
            accessGuard.releaseUnauthSlot(admit)
        }
    }

    private fun refusePaused(socket: Socket) {
        try {
            socket.soTimeout = PRE_AUTH_TIMEOUT_MS
            PreAuthRefusal.answerPaused(socket.getInputStream(), socket.getOutputStream())
        } catch (_: IOException) {
        } finally {
            runCatching { socket.close() }
        }
    }

    private fun serve(
        socket: Socket,
        remoteAddr: InetAddress?,
        admit: LanAccessGuard.AdmitResult,
    ) {
        val slotReleased = AtomicBoolean(false)
        fun releaseSlotOnce() {
            if (slotReleased.compareAndSet(false, true)) {
                releaseAdmission(admit)
            }
        }

        // The admission token is taken before the key is read (R-50): a revoke after this point
        // makes the session uninstallable even if its handshake succeeds.
        val token = admission.token()
        val secret = secretCache.copyFor(token)
        if (secret == null) {
            releaseSlotOnce()
            runCatching { socket.close() }
            return
        }

        val isLanSocket = admit == LanAccessGuard.AdmitResult.LAN_PERMIT
        var authCompleted = false
        try {
            socket.tcpNoDelay = true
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
                SessionRole.Control -> serveControl(auth.aead, input, output, isLanSocket, token)
                SessionRole.AdbBridge -> serveBridge(auth.aead, input, output, token)
            }
        } catch (_: SocketTimeoutException) {
            if (!authCompleted && running) {
                accessGuard.recordFailure(remoteAddr)
            }
        } catch (_: AuthException) {
            if (!authCompleted && running) {
                accessGuard.recordFailure(remoteAddr)
            }
        } catch (_: ProtocolException) {
            if (!authCompleted && running) {
                accessGuard.recordFailure(remoteAddr)
            }
        } catch (_: IOException) {
            if (!authCompleted && running) {
                accessGuard.recordFailure(remoteAddr)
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
        token: Int,
    ) {
        if (!isAdmitted(token)) {
            aead.close()
            return
        }
        val session = CompanionSession(
            // Already authenticated by SessionAuth; the session never sees the secret.
            secret = ByteArray(0),
            input = input,
            output = output,
            helloBody = ByteArray(0),
            nonce = { ByteArray(0) },
            // Refused (and closed) when Unpair, Pause, a new pairing or a stop came in meanwhile.
            onAuthenticated = { next -> if (!swapSession(next, isLan, token)) next.close() },
            backend = NotificationRelayService.backend(this),
            vfs = AndroidVfsBackend.create(this),
            device = deviceBackend,
            apps = appsBridge ?: AppsBackend.Unavailable,
            camera = cameraBridge ?: CameraBackend.Unavailable,
            handoff = screenshotBridge ?: ScreenshotHandoffBackend.Unavailable,
            share = shareBackend,
            media = mediaCoordinator ?: MediaBackend.Unavailable,
            helloProvider = ::helloBody,
            preAuthenticated = aead,
            bridge = bridgeInstance ?: AdbBridgeBackend.Unavailable,
            lanStatus = ::lanStatusBody,
        )
        try {
            session.run()
        } finally {
            session.close()
            clearSession(session)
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
        val listening = isLanListening
        return LanStatusCodec.encode(
            LanStatusCodec.LanStatus(
                wirelessEnabled = isWirelessEnabled(this),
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
        Rpc.CAP_SESSION_ROLES or Rpc.CAP_ADB_BRIDGE,
        bridgeInstance?.status() ?: AdbBridgeStatus.DISABLED,
    )

    /**
     * Wi-Fi joins/leaves, Ethernet, and Mobile Hotspot (SoftAP) changes re-run the LAN bind and
     * re-announce `_conduit._tcp`, so the Mac can reach the phone without restarting the app.
     * Bursts of events are collapsed into one rebind.
     */
    private fun registerNetworkWatchers() {
        val cm = getSystemService(ConnectivityManager::class.java)
        if (cm != null) {
            val callback = object : ConnectivityManager.NetworkCallback() {
                override fun onAvailable(network: Network) = scheduleNetworkRebind()
                override fun onLost(network: Network) = scheduleNetworkRebind()
                override fun onLinkPropertiesChanged(network: Network, linkProperties: android.net.LinkProperties) =
                    scheduleNetworkRebind()
            }
            val request = NetworkRequest.Builder()
                .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
                .addTransportType(NetworkCapabilities.TRANSPORT_ETHERNET)
                .build()
            if (runCatching { cm.registerNetworkCallback(request, callback) }.isSuccess) networkCallback = callback
        }
        val receiver = object : BroadcastReceiver() {
            override fun onReceive(context: Context?, intent: Intent?) = scheduleNetworkRebind()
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

    private fun unregisterNetworkWatchers() {
        mainHandler.removeCallbacks(networkRebind)
        networkCallback?.let { cb ->
            runCatching { getSystemService(ConnectivityManager::class.java)?.unregisterNetworkCallback(cb) }
        }
        networkCallback = null
        apStateReceiver?.let { runCatching { unregisterReceiver(it) } }
        apStateReceiver = null
    }

    private fun scheduleNetworkRebind() {
        mainHandler.removeCallbacks(networkRebind)
        mainHandler.postDelayed(networkRebind, NETWORK_REBIND_DEBOUNCE_MS)
    }

    private fun triggerRebind(disconnectLanSessions: Boolean) {
        if (disconnectLanSessions) {
            disconnectLanSession()
        }
        secretCache.wipe()
        bindGeneration.incrementAndGet()
        runCatching { serverSocket?.close() }
    }

    /** Whether a session holding admission [token] may still be served (R-50). */
    private fun isAdmitted(token: Int): Boolean =
        synchronized(sessionLock) { admission.mayInstall(token, paused, running) }

    /** Installs [next] unless its admission [token] was revoked meanwhile; false means refused. */
    private fun swapSession(next: CompanionSession, isLan: Boolean, token: Int): Boolean {
        val prev = synchronized(sessionLock) {
            if (!admission.mayInstall(token, paused, running)) return false
            val p = currentSession
            currentSession = next
            currentSessionIsLan = isLan
            currentSessionRouteIsLan = isLan
            p
        }
        if (prev !== next) prev?.close()
        return true
    }

    private fun clearSession(s: CompanionSession) {
        synchronized(sessionLock) {
            if (currentSession === s) {
                currentSession = null
                currentSessionIsLan = false
                currentSessionRouteIsLan = false
            }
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
        /** Re-reads Wireless Mode + credentials and rebinds the listener / NSD immediately. */
        const val ACTION_RELOAD_WIRELESS = "com.conduit.companion.action.RELOAD_WIRELESS"
        const val EXTRA_CREDENTIALS_CHANGED = "com.conduit.companion.extra.CREDENTIALS_CHANGED"
        private const val BIND_RETRY_MS = 1_000L
        private const val NETWORK_REBIND_DEBOUNCE_MS = 750L
        private const val MEDIA_CHANNEL_ID = "conduit_media"
        private const val MEDIA_MIRROR_PROMPT_ID = 2001
        private const val MEDIA_CAMERA_PROMPT_ID = 2002
        private const val MEDIA_PROMPT_TIMEOUT_MS = ConsentWait.PROMPT_TIMEOUT_MS
        // Protected system broadcasts; the SDK has no public constants for them.
        private const val ACTION_WIFI_AP_STATE_CHANGED = "android.net.wifi.WIFI_AP_STATE_CHANGED"
        private const val ACTION_TETHER_STATE_CHANGED = "android.net.conn.TETHER_STATE_CHANGED"
        private const val PREFS_NAME = "conduit_prefs"
        private const val KEY_WIRELESS_ENABLED = "wireless_enabled"
        private const val PRE_AUTH_TIMEOUT_MS = 3_000
        private const val READ_TIMEOUT_MS = 15_000
        /** Loopback connect to adbd: refused instantly when nothing listens, so keep it short. */
        private const val BRIDGE_CONNECT_TIMEOUT_MS = 2_000
        private const val KEY_WIRELESS_SCRCPY_ENABLED = "wireless_scrcpy_enabled"
        private const val KEY_ADB_BRIDGE_ARMED_PORT = "adb_bridge_armed_port"
        /** `Settings.Global.BOOT_COUNT` when the port was armed. */
        private const val KEY_ADB_BRIDGE_ARMED_BOOT = "adb_bridge_armed_boot"
        private val LOOPBACK: InetAddress = InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1))

        @Volatile
        private var bridgeInstance: AdbBridgeController? = null

        /**
         * `wireless_scrcpy_enabled` and the armed port in `conduit_prefs`. Written with commit():
         * revoking must be on disk before unpair returns. Anything invalid on disk reads as off,
         * and a port armed during an earlier boot reads as not armed ([AdbBridgeBoot]).
         */
        private class PrefsAdbBridgeStore(context: Context) : AdbBridgeStore {
            private val prefs = prefs(context)
            private val resolver = context.applicationContext.contentResolver

            private fun currentBoot(): Int? =
                runCatching { Settings.Global.getInt(resolver, Settings.Global.BOOT_COUNT, -1) }
                    .getOrNull()?.takeIf { it >= 0 }

            override fun load(): AdbBridgeStatus {
                val enabled = prefs.getBoolean(KEY_WIRELESS_SCRCPY_ENABLED, false)
                val port = prefs.getInt(KEY_ADB_BRIDGE_ARMED_PORT, 0)
                val armed = port.takeIf { enabled && AdbBridgeWire.isValidArmedPort(it) }
                val stored = AdbBridgeStatus(enabled, armed)
                val armedBoot = prefs.getInt(KEY_ADB_BRIDGE_ARMED_BOOT, -1).takeIf { it >= 0 }
                val fresh = AdbBridgeBoot.reconcile(stored, armedBoot, currentBoot())
                if (fresh != stored) save(fresh)
                return fresh
            }

            override fun save(status: AdbBridgeStatus) {
                val boot = if (status.armedPort != null) currentBoot() ?: -1 else -1
                prefs.edit()
                    .putBoolean(KEY_WIRELESS_SCRCPY_ENABLED, status.enabled)
                    .putInt(KEY_ADB_BRIDGE_ARMED_PORT, status.armedPort ?: 0)
                    .putInt(KEY_ADB_BRIDGE_ARMED_BOOT, boot)
                    .commit()
            }
        }

        /**
         * Unpair, re-pair or key wipe: closes every bridge session, forgets the armed port and
         * turns `wireless_scrcpy_enabled` off, whether or not the service is running.
         * Blocks on disk, so call it off the main thread.
         */
        fun revokeAdbBridge(context: Context) {
            bridgeInstance?.revoke() ?: PrefsAdbBridgeStore(context).save(AdbBridgeStatus.DISABLED)
        }

        /** Current bridge state for the app's own UI; reads storage when the service is down. */
        fun adbBridgeStatus(context: Context): AdbBridgeStatus =
            bridgeInstance?.status() ?: PrefsAdbBridgeStore(context).load()

        /** Live bridge sessions from the Mac (0 when the service is down). */
        fun adbBridgeSessionCount(): Int = bridgeInstance?.sessionCount ?: 0

        private val sessionLock = Any()

        /** Admission epoch, bumped under [sessionLock] by every revoking action (R-50). */
        private val admission = AdmissionGate()

        @Volatile
        private var activeInstance: CompanionService? = null

        // R-75: the UI-visible fields announce their changes through CompanionLiveState.
        @Volatile
        private var currentSession: CompanionSession? = null
            set(value) {
                val changed = field !== value
                field = value
                if (changed) CompanionLiveState.changed()
            }

        @Volatile
        private var currentSessionIsLan: Boolean = false

        @Volatile
        var currentSessionRouteIsLan: Boolean = false
            private set(value) {
                val changed = field != value
                field = value
                if (changed) CompanionLiveState.changed()
            }

        @Volatile
        var isLanListening: Boolean = false
            private set(value) {
                val changed = field != value
                field = value
                if (changed) CompanionLiveState.changed()
            }

        @Volatile
        var isRunning = false
            private set(value) {
                val changed = field != value
                field = value
                if (changed) CompanionLiveState.changed()
            }

        @Volatile
        private var telemetryInstance: TelemetryBridge? = null

        fun isWirelessEnabled(context: Context): Boolean =
            context.applicationContext
                .getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .getBoolean(KEY_WIRELESS_ENABLED, false)

        private const val KEY_USER_DISABLED = "user_disabled"
        private const val KEY_PAUSED = "connections_paused"
        const val EXTRA_USER_START = "com.conduit.companion.extra.USER_START"

        /** Connections refused until the user taps Resume (survives restarts). */
        @Volatile
        var paused: Boolean = false
            private set
        private var pausedLoaded = false

        private fun prefs(context: Context) =
            context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

        fun loadPaused(context: Context): Boolean {
            if (!pausedLoaded) {
                paused = prefs(context).getBoolean(KEY_PAUSED, false)
                pausedLoaded = true
            }
            return paused
        }

        /**
         * Disconnect that sticks: drops the current Mac session and refuses new ones until
         * resumed. Closing waits on in-flight writes, so it happens off the main thread.
         */
        fun setPaused(context: Context, value: Boolean) {
            paused = value
            pausedLoaded = true
            prefs(context).edit().putBoolean(KEY_PAUSED, value).apply()
            if (value) {
                // Flag first, then revoke: a handshake in flight can no longer install (R-50).
                val stale = revokeAndDetach()
                Thread({
                    stale?.close()
                    // Pause stops every connection from this Mac, bridge included.
                    bridgeInstance?.closeAllSessions()
                }, "conduit-pause").apply {
                    isDaemon = true
                    start()
                }
            }
            activeInstance?.let { it.updateNotification(it.telemetryBridge?.ring?.isRinging == true) }
            CompanionLiveState.changed()
        }

        /** The user turned Conduit off in the app; only the app (not the Mac) turns it back on. */
        fun isUserDisabled(context: Context): Boolean = prefs(context).getBoolean(KEY_USER_DISABLED, false)

        fun setUserDisabled(context: Context, value: Boolean) {
            prefs(context).edit().putBoolean(KEY_USER_DISABLED, value).apply()
        }

        /** Starts the service on the user's behalf (clears "turned off" and resumes connections). */
        fun startByUser(context: Context) {
            setUserDisabled(context, false)
            if (loadPaused(context)) setPaused(context, false)
            val appCtx = context.applicationContext
            ContextCompat.startForegroundService(
                appCtx,
                Intent(appCtx, CompanionService::class.java).putExtra(EXTRA_USER_START, true),
            )
        }

        /** Stops the service and keeps it off until [startByUser]. */
        fun stopByUser(context: Context) {
            setUserDisabled(context, true)
            val appCtx = context.applicationContext
            appCtx.stopService(Intent(appCtx, CompanionService::class.java))
        }

        fun setWirelessEnabled(context: Context, enabled: Boolean) {
            persistWirelessEnabled(context, enabled, commitNow = false)
            onWirelessSettingsChanged(context)
        }

        /**
         * Writes `wireless_enabled`. [commitNow] blocks on disk (call off the main thread) so the
         * flag survives the process being killed right after pairing.
         */
        fun persistWirelessEnabled(context: Context, enabled: Boolean, commitNow: Boolean) {
            val editor = context.applicationContext
                .getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .edit()
                .putBoolean(KEY_WIRELESS_ENABLED, enabled)
            if (commitNow) editor.commit() else editor.apply()
            CompanionLiveState.changed()
        }

        /**
         * Starts the foreground service (no-op if running). With [reloadWireless] it also forces an
         * immediate LAN rebind on `:27777` + NSD re-advertise; [credentialsChanged] additionally
         * drops sessions authenticated with the previous key.
         */
        fun start(context: Context, reloadWireless: Boolean = false, credentialsChanged: Boolean = false) {
            val appCtx = context.applicationContext
            // Only called for user actions (pairing), so it also clears "turned off by you".
            val intent = Intent(appCtx, CompanionService::class.java).putExtra(EXTRA_USER_START, true)
            if (reloadWireless) {
                intent.action = ACTION_RELOAD_WIRELESS
                intent.putExtra(EXTRA_CREDENTIALS_CHANGED, credentialsChanged)
            }
            ContextCompat.startForegroundService(appCtx, intent)
        }

        fun onWirelessSettingsChanged(context: Context) {
            val enabled = isWirelessEnabled(context)
            activeInstance?.let { instance ->
                if (!enabled) {
                    instance.nsdAdvertiser?.stop()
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

        /** An authenticated Mac is attached right now. */
        val isClientConnected: Boolean get() = currentSession?.authenticated == true

        /** Live notification push to the attached Mac; false when none is attached. */
        fun pushNotification(event: NotificationEvent): Boolean = currentSession?.pushNotification(event) ?: false

        /** Push an event to the connected Mac. Returns false when no authenticated client is attached. */
        fun pushEvent(topic: String, body: ByteArray = ByteArray(0)): Boolean =
            currentSession?.sendPush(topic, body) ?: false

        /** From [MirrorConsentActivity]: the one-time screen-capture consent for [streamId]. */
        fun onMirrorConsent(streamId: Int, resultCode: Int, data: Intent?) {
            activeInstance?.mirrorStreamer?.onConsent(streamId, resultCode, data)
        }

        /** From [CameraStreamActivity] while Conduit is in the foreground. */
        fun resumePendingCamera() {
            activeInstance?.cameraStreamer?.resumePending()
        }

        /** True while an authenticated Mac session (USB or Wi-Fi) is connected. */
        fun hasActiveSession(): Boolean = synchronized(sessionLock) { currentSession?.authenticated == true }

        /** Pushes a phone -> Mac share to the active session; false when no Mac is connected. */
        fun pushShare(event: ShareEvent): Boolean {
            val session = synchronized(sessionLock) { currentSession } ?: return false
            return session.pushShare(event)
        }

        /**
         * Revokes every admission token handed out so far and detaches the live session, in one
         * [sessionLock] block. The caller closes the returned session off the main thread.
         */
        private fun revokeAndDetach(): CompanionSession? = synchronized(sessionLock) {
            admission.revoke()
            detachLocked()
        }

        private fun detachLocked(): CompanionSession? {
            val p = currentSession
            currentSession = null
            currentSessionIsLan = false
            currentSessionRouteIsLan = false
            return p
        }

        /**
         * Call right after new pairing credentials are saved (QR or code), off the main thread:
         * sessions and handshakes keyed to the previous secret are revoked at once, before the
         * reload intent reaches the service (which may be refused from the background).
         */
        fun onCredentialsSaved(context: Context) {
            val stale = revokeAndDetach()
            activeInstance?.secretCache?.wipe()
            stale?.close()
            // A new pairing never inherits the previous one's bridge switch or port.
            revokeAdbBridge(context)
        }

        private fun disconnectLanSession() {
            val prev = synchronized(sessionLock) {
                if (!currentSessionIsLan) return
                val p = currentSession
                currentSession = null
                currentSessionIsLan = false
                currentSessionRouteIsLan = false
                p
            }
            prev?.close()
        }

        /**
         * Immediately severs active sessions (control and ADB bridge), stops the LAN listener and
         * NSD, turns the bridge off, forgets the armed port, and wipes credentials. This is the
         * only production caller of [SecureKeyStore.wipe].
         */
        fun unpair(context: Context) {
            PairingSessionManager.cancel()
            // Key first, then revoke (R-50): a connection that takes a fresh token after this can
            // only read the wiped store, and any older token is refused at install time.
            SecureKeyStore(context.filesDir).wipe()
            val stale = revokeAndDetach()
            activeInstance?.secretCache?.wipe()
            // Loopback (USB) sessions included: revokeAndDetach does not filter by route.
            stale?.close()
            revokeAdbBridge(context)
            activeInstance?.let { instance ->
                instance.nsdAdvertiser?.stop()
                instance.accessGuard.clear()
                instance.triggerRebind(disconnectLanSessions = true)
            }
        }
    }
}

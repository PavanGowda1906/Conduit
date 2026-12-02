package com.conduit.companion

import android.app.Notification
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.Environment
import android.os.IBinder
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.app.ServiceCompat
import java.io.IOException
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.SocketTimeoutException
import java.security.SecureRandom
import java.util.concurrent.atomic.AtomicBoolean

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
    private var nsdAdvertiser: NsdAdvertiser? = null

    @Volatile
    private var running = false
    @Volatile
    private var serverSocket: ServerSocket? = null
    private var acceptThread: Thread? = null
    private var telemetryBridge: TelemetryBridge? = null
    private var deviceBackend: DeviceBackend = DeviceBackend.Unavailable
    private var appsBridge: AppsBridge? = null
    private var cameraBridge: CameraOrientationBridge? = null
    private var screenshotBridge: ScreenshotObserverBridge? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        running = true
        isRunning = true
        activeInstance = this
        accessGuard.clear()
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
        appsBridge = AppsBridge(this)
        cameraBridge = CameraOrientationBridge(this)
        @Suppress("DEPRECATION") // the canonical root of primary shared storage
        val storage = Environment.getExternalStorageDirectory()
        val jail = PathJail(storage)
        screenshotBridge = ScreenshotObserverBridge(
            platform = AndroidScreenshotWatchPlatform(this, jail),
            jail = jail,
            emit = { event -> currentSession?.pushScreenshot(event) ?: false },
        )
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val type = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE
        } else {
            0
        }
        if (intent?.action == ACTION_STOP_RING) telemetryBridge?.ring?.stop()
        ServiceCompat.startForeground(this, NOTIFICATION_ID, buildNotification(), type)
        startServerIfNeeded()
        telemetryBridge?.refreshSources()
        NotificationRelayService.requestRebindIfNeeded(this)
        return START_STICKY
    }

    override fun onDestroy() {
        running = false
        isRunning = false
        isLanListening = false
        if (activeInstance === this) activeInstance = null
        nsdAdvertiser?.stop()
        nsdAdvertiser = null
        accessGuard.clear()
        runCatching { serverSocket?.close() }
        disconnectActiveSession()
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
        super.onDestroy()
    }

    private fun buildNotification(): Notification {
        val ringing = telemetryBridge?.ring?.isRinging == true
        val contentRes = when {
            ringing -> R.string.notification_ringing_text
            isLanListening -> R.string.notification_text_wireless
            else -> R.string.notification_text
        }
        val builder = NotificationCompat.Builder(this, CHANNEL_ID)
            .setContentTitle(getString(if (ringing) R.string.notification_ringing_title else R.string.notification_title))
            .setContentText(getString(contentRes))
            .setSmallIcon(android.R.drawable.stat_sys_data_bluetooth)
            .setOngoing(true)
            .setPriority(NotificationCompat.PRIORITY_LOW)
        if (ringing) {
            val stop = PendingIntent.getService(
                this, 0,
                Intent(this, CompanionService::class.java).setAction(ACTION_STOP_RING),
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
            builder.addAction(0, getString(R.string.action_stop_ringing), stop)
        }
        return builder.build()
    }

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
        val keyStore = SecureKeyStore(filesDir)
        // Trigger legacy plaintext session.key migration eagerly on service startup if present.
        keyStore.load()?.wipe()
        val hello = Rpc.encodeHello(
            Build.VERSION.SDK_INT,
            appVersion(),
            Build.MODEL.orEmpty().take(Rpc.MAX_TEXT_LEN / 2),
        )
        acceptThread = Thread({ acceptLoop(keyStore, hello) }, "conduit-accept").also {
            it.isDaemon = true
            it.start()
        }
    }

    private fun appVersion(): String =
        runCatching { packageManager.getPackageInfo(packageName, 0).versionName }.getOrNull() ?: "0"

    private fun acceptLoop(keyStore: SecureKeyStore, hello: ByteArray) {
        while (running) {
            val creds = keyStore.load()
            val peerId = creds?.peerId
            creds?.wipe()
            val lanEnabled = isWirelessEnabled(this) && !peerId.isNullOrBlank()
            isLanListening = lanEnabled
            nsdAdvertiser?.sync(enabled = lanEnabled, peerId = peerId, port = PORT)
            updateNotification(telemetryBridge?.ring?.isRinging == true)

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
                sleepQuietly(1_000)
                continue
            }
            serverSocket = server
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
                    Thread({ serve(client, keyStore, hello, remoteAddr, admit) }, "conduit-session").apply {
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

    private fun serve(
        socket: Socket,
        keyStore: SecureKeyStore,
        hello: ByteArray,
        remoteAddr: InetAddress?,
        admit: LanAccessGuard.AdmitResult,
    ) {
        val slotReleased = AtomicBoolean(false)
        fun releaseSlotOnce() {
            if (slotReleased.compareAndSet(false, true)) {
                accessGuard.releaseUnauthSlot(admit)
            }
        }

        val creds = keyStore.load()
        if (creds == null) {
            releaseSlotOnce()
            runCatching { socket.close() }
            return
        }
        val secret = creds.sessionKey.copyOf()
        creds.wipe()

        val isLanSocket = admit == LanAccessGuard.AdmitResult.LAN_PERMIT
        var authCompleted = false
        try {
            socket.tcpNoDelay = true
            // Strict 3s pre-auth read deadline; elevated to 15s only after Protocol v3 mutual auth succeeds.
            socket.soTimeout = PRE_AUTH_TIMEOUT_MS
            val session = CompanionSession(
                secret = secret,
                input = socket.getInputStream(),
                output = socket.getOutputStream(),
                helloBody = hello,
                nonce = { ByteArray(Auth.NONCE_LEN).also(random::nextBytes) },
                // Replace any previous client only once the new one has authenticated.
                onAuthenticated = { next -> swapSession(next, isLanSocket) },
                onPostAuthSocketReady = {
                    authCompleted = true
                    releaseSlotOnce()
                    accessGuard.recordSuccess(remoteAddr)
                    runCatching { socket.soTimeout = READ_TIMEOUT_MS }
                },
                backend = NotificationRelayService.backend(this),
                vfs = AndroidVfsBackend.create(this),
                device = deviceBackend,
                apps = appsBridge ?: AppsBackend.Unavailable,
                camera = cameraBridge ?: CameraBackend.Unavailable,
                handoff = screenshotBridge ?: ScreenshotHandoffBackend.Unavailable,
            )
            try {
                session.run()
            } finally {
                session.close()
                clearSession(session)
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

    private fun triggerRebind(disconnectLanSessions: Boolean) {
        if (disconnectLanSessions) {
            disconnectLanSession()
        }
        runCatching { serverSocket?.close() }
    }

    private fun swapSession(next: CompanionSession, isLan: Boolean) {
        val prev = synchronized(sessionLock) {
            val p = currentSession
            currentSession = next
            currentSessionIsLan = isLan
            currentSessionRouteIsLan = isLan
            p
        }
        if (prev !== next) prev?.close()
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
        private const val PREFS_NAME = "conduit_prefs"
        private const val KEY_WIRELESS_ENABLED = "wireless_enabled"
        private const val PRE_AUTH_TIMEOUT_MS = 3_000
        private const val READ_TIMEOUT_MS = 15_000
        private val LOOPBACK: InetAddress = InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1))

        private val sessionLock = Any()

        @Volatile
        private var activeInstance: CompanionService? = null

        @Volatile
        private var currentSession: CompanionSession? = null

        @Volatile
        private var currentSessionIsLan: Boolean = false

        @Volatile
        var currentSessionRouteIsLan: Boolean = false
            private set

        @Volatile
        var isLanListening: Boolean = false
            private set

        @Volatile
        var isRunning = false
            private set

        @Volatile
        private var telemetryInstance: TelemetryBridge? = null

        fun isWirelessEnabled(context: Context): Boolean =
            context.applicationContext
                .getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .getBoolean(KEY_WIRELESS_ENABLED, false)

        fun setWirelessEnabled(context: Context, enabled: Boolean) {
            context.applicationContext
                .getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .edit()
                .putBoolean(KEY_WIRELESS_ENABLED, enabled)
                .apply()
            onWirelessSettingsChanged(context)
        }

        fun onWirelessSettingsChanged(context: Context) {
            val enabled = isWirelessEnabled(context)
            activeInstance?.let { instance ->
                if (!enabled) {
                    instance.nsdAdvertiser?.stop()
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

        /** Drops any active tunnel session immediately (e.g. after key rotation or unpair). */
        fun disconnectActiveSession() {
            val prev = synchronized(sessionLock) {
                val p = currentSession
                currentSession = null
                currentSessionIsLan = false
                currentSessionRouteIsLan = false
                p
            }
            prev?.close()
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

        /** Immediately severs active sessions, stops LAN listener & NSD, and wipes credentials. */
        fun unpair(context: Context) {
            PairingSessionManager.cancel()
            disconnectActiveSession()
            SecureKeyStore(context.filesDir).wipe()
            activeInstance?.let { instance ->
                instance.nsdAdvertiser?.stop()
                instance.accessGuard.clear()
                instance.triggerRebind(disconnectLanSessions = true)
            }
        }
    }
}

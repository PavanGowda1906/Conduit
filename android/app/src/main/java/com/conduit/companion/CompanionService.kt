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

/**
 * Foreground (`connectedDevice`) service serving the Conduit protocol on `127.0.0.1:27777`.
 * The Mac reaches it through `adb forward`. One authenticated client at a time; a new
 * connection replaces the old one so a reconnecting Mac never gets stuck behind a dead socket.
 */
class CompanionService : Service() {
    private val random = SecureRandom()

    @Volatile
    private var running = false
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
        runCatching { serverSocket?.close() }
        currentSession?.close()
        currentSession = null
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
        val builder = NotificationCompat.Builder(this, CHANNEL_ID)
            .setContentTitle(getString(if (ringing) R.string.notification_ringing_title else R.string.notification_title))
            .setContentText(getString(if (ringing) R.string.notification_ringing_text else R.string.notification_text))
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
            val server = try {
                ServerSocket().apply {
                    reuseAddress = true
                    bind(InetSocketAddress(LOOPBACK, PORT), 2)
                }
            } catch (_: IOException) {
                sleepQuietly(1_000)
                continue
            }
            serverSocket = server
            try {
                while (running) {
                    val client = server.accept()
                    if (!client.inetAddress.isLoopbackAddress) {
                        client.close()
                        continue
                    }
                    Thread({ serve(client, keyStore, hello) }, "conduit-session").apply {
                        isDaemon = true
                        start()
                    }
                }
            } catch (_: IOException) {
                // socket closed (service stopping) or accept failed; loop rebinds if still running
            } finally {
                runCatching { server.close() }
            }
        }
    }

    private fun serve(socket: Socket, keyStore: SecureKeyStore, hello: ByteArray) {
        val creds = keyStore.load()
        if (creds == null) {
            runCatching { socket.close() }
            return
        }
        val secret = creds.sessionKey.copyOf()
        creds.wipe()
        socket.tcpNoDelay = true
        socket.soTimeout = READ_TIMEOUT_MS // Mac pings every 5s; silence for 15s means a dead peer
        val session = CompanionSession(
            secret = secret,
            input = socket.getInputStream(),
            output = socket.getOutputStream(),
            helloBody = hello,
            nonce = { ByteArray(Auth.NONCE_LEN).also(random::nextBytes) },
            // Replace any previous client only once the new one has authenticated.
            onAuthenticated = ::swapSession,
            backend = NotificationRelayService.backend(this),
            vfs = AndroidVfsBackend.create(this),
            device = deviceBackend,
            apps = appsBridge ?: AppsBackend.Unavailable,
            camera = cameraBridge ?: CameraBackend.Unavailable,
            handoff = screenshotBridge ?: ScreenshotHandoffBackend.Unavailable,
        )
        try {
            session.run()
        } catch (_: SocketTimeoutException) {
        } catch (_: IOException) {
        } finally {
            java.util.Arrays.fill(secret, 0)
            session.close()
            runCatching { socket.close() }
            clearSession(session)
        }
    }

    private fun swapSession(next: CompanionSession) {
        val prev = synchronized(sessionLock) {
            val p = currentSession
            currentSession = next
            p
        }
        if (prev !== next) prev?.close()
    }

    private fun clearSession(s: CompanionSession) {
        synchronized(sessionLock) {
            if (currentSession === s) currentSession = null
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
        private const val READ_TIMEOUT_MS = 15_000
        private val LOOPBACK: InetAddress = InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1))

        private val sessionLock = Any()

        @Volatile
        private var currentSession: CompanionSession? = null

        @Volatile
        var isRunning = false
            private set

        @Volatile
        private var telemetryInstance: TelemetryBridge? = null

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
                p
            }
            prev?.close()
        }

        /** Immediately severs active sessions and wipes hardware-backed credentials. */
        fun unpair(context: Context) {
            PairingSessionManager.cancel()
            disconnectActiveSession()
            SecureKeyStore(context.filesDir).wipe()
        }
    }
}

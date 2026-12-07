package com.conduit.companion

import android.Manifest
import android.app.ActivityOptions
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.ComponentName
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.graphics.drawable.ColorDrawable
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.PersistableBundle
import android.provider.Settings
import android.view.Display
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.RejectedExecutionException
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.toArgb
import androidx.core.content.ContextCompat
import com.conduit.companion.ui.CompanionActions
import com.conduit.companion.ui.CompanionApp
import com.conduit.companion.ui.CompanionStatus
import com.conduit.companion.ui.CompanionTheme
import com.conduit.companion.ui.DisplayMotion
import com.conduit.companion.ui.LocalReduceMotion
import com.conduit.companion.ui.PixelMotion
import com.conduit.companion.ui.ThemePrefs

/**
 * Companion home: the PixelOS twin of the Mac workspace (floating pill navigation, Quick
 * Settings tiles, grouped rows). Every state shown is read from Android as it actually is.
 */
class MainActivity : ComponentActivity(), CompanionActions {
    private val handler = Handler(Looper.getMainLooper())
    private var status by mutableStateOf<CompanionStatus?>(null)
    private var reduceMotion by mutableStateOf(false)
    private var appliedDarkBars: Boolean? = null

    /**
     * Status is read off the main thread: interface enumeration, Settings and permission lookups
     * take milliseconds, and doing them on the UI thread every second caused visible hitches.
     */
    private val statusReader = Executors.newSingleThreadExecutor { r -> Thread(r, "conduit-ui-status").apply { isDaemon = true } }
    @Volatile private var readPending = false

    /** Status poll (service and permission state have no change callbacks); not an animation clock. */
    private val ticker = object : Runnable {
        override fun run() {
            refresh()
            handler.postDelayed(this, REFRESH_MS)
        }
    }

    /** R-71: a permanently denied request opens App info with a short reason instead of doing nothing. */
    private val permissionRouter = PermissionRouter(this)

    private val requestPostNotifications =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                permissionRouter.afterResult(Manifest.permission.POST_NOTIFICATIONS, granted, R.string.permission_settings_notifications)
            }
            refresh()
        }

    private val requestCallPermissions =
        registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { result ->
            // Awareness needs READ_PHONE_STATE; ANSWER_PHONE_CALLS only adds answer/end.
            val granted = result[Manifest.permission.READ_PHONE_STATE] == true || hasPermission(Manifest.permission.READ_PHONE_STATE)
            // Judged on READ_PHONE_STATE only, and only when this request asked for it.
            if (result.containsKey(Manifest.permission.READ_PHONE_STATE)) {
                permissionRouter.afterResult(Manifest.permission.READ_PHONE_STATE, granted, R.string.permission_settings_phone)
            }
            callPrefs.enabled = granted
            CompanionService.onCallAwarenessChanged()
            refresh()
        }

    private val requestCameraPermission =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
            permissionRouter.afterResult(Manifest.permission.CAMERA, granted, R.string.permission_settings_camera)
            refresh()
        }

    private val callPrefs by lazy { CallAwarenessPrefs(this) }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val displayId = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            display?.displayId ?: Display.DEFAULT_DISPLAY
        } else {
            Display.DEFAULT_DISPLAY
        }
        if (displayId != Display.DEFAULT_DISPLAY) {
            val desktop = Intent(this, DesktopActivity::class.java)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            val opts = ActivityOptions.makeBasic()
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                opts.setLaunchDisplayId(displayId)
            }
            startActivity(desktop, opts.toBundle())
            finish()
            return
        }
        applySystemBars(dark = true)
        DisplayMotion.preferHighRefreshRate(this)
        val maxRefresh = DisplayMotion.maxRefreshRate(this)
        status = CompanionStatus.read(this)
        val prefs = ThemePrefs.get(this)

        setContent {
            CompanionTheme { resolved ->
                LaunchedEffect(resolved.palette.isDark, resolved.palette.surface) {
                    applySystemBars(resolved.palette.isDark)
                    window.setBackgroundDrawable(ColorDrawable(resolved.palette.surface.toArgb()))
                }
                CompositionLocalProvider(LocalReduceMotion provides reduceMotion) {
                    status?.let { CompanionApp(it, resolved, prefs, this@MainActivity, maxRefresh) }
                }
            }
        }
    }

    override fun onResume() {
        super.onResume()
        reduceMotion = DisplayMotion.reduceMotion(this)
        PixelMotion.reduceMotion = reduceMotion
        NotificationRelayService.requestRebindIfNeeded(this)
        PairingSessionManager.refreshAsync(this) { handler.post { refresh() } }
        handler.post(ticker)
    }

    override fun onPause() {
        handler.removeCallbacks(ticker)
        super.onPause()
    }

    private fun refresh() {
        if (readPending) return
        readPending = true
        val app = applicationContext
        val queued = BackgroundWork.tryExecute(statusReader) {
            val next = runCatching { CompanionStatus.read(app) }.getOrNull()
            handler.post {
                readPending = false
                // Equal values don't recompose (structural equality).
                if (next != null && next != status) status = next
            }
        }
        if (!queued) readPending = false
    }

    override fun onDestroy() {
        // Delayed refreshes and PairingSessionManager callbacks can still arrive after this point;
        // drop the queued ones, and BackgroundWork.tryExecute ignores any that land later.
        handler.removeCallbacksAndMessages(null)
        statusReader.shutdown()
        super.onDestroy()
    }

    private fun applySystemBars(dark: Boolean) {
        if (appliedDarkBars == dark) return
        appliedDarkBars = dark
        val style = if (dark) {
            SystemBarStyle.dark(Color.TRANSPARENT)
        } else {
            SystemBarStyle.light(Color.TRANSPARENT, Color.TRANSPARENT)
        }
        enableEdgeToEdge(statusBarStyle = style, navigationBarStyle = style)
    }

    // MARK: CompanionActions

    override fun toggleService() {
        if (CompanionService.isRunning) {
            CompanionService.stopByUser(this)
        } else {
            CompanionService.startByUser(this)
        }
        handler.postDelayed({ refresh() }, 300)
    }

    override fun turnOffWirelessScrcpy() {
        val app = applicationContext
        // Revoking commits to disk and closes sockets: never on the main thread.
        BackgroundWork.tryExecute(statusReader) {
            CompanionService.revokeAdbBridge(app)
            handler.post { refresh() }
        }
    }

    override fun setWireless(enabled: Boolean) {
        CompanionService.setWirelessEnabled(this, enabled)
        if (enabled && PairingSessionManager.currentSnapshot().isPaired && !CompanionService.isRunning) {
            CompanionService.startByUser(this)
        }
        refresh()
        handler.postDelayed({ refresh() }, 400)
    }

    override fun scanQr() {
        startActivity(Intent(this, QrPairActivity::class.java))
    }

    override fun startCodePairing() {
        PairingSessionManager.startPairing(this) { handler.post { refresh() } }
        refresh()
    }

    override fun cancelPairing() {
        PairingSessionManager.cancel()
        refresh()
    }

    override fun unpair() {
        PairingSessionManager.unpairAsync(this) { handler.post { refresh() } }
    }

    override fun disconnectMac() {
        CompanionService.setPaused(this, true)
        refresh()
        handler.postDelayed({ refresh() }, 300)
    }

    override fun resumeMac() {
        CompanionService.setPaused(this, false)
        if (!CompanionService.isRunning) CompanionService.startByUser(this)
        refresh()
    }

    override fun copyText(label: String, text: String, sensitive: Boolean) {
        val cm = getSystemService(ClipboardManager::class.java) ?: return
        val clip = ClipData.newPlainText(label, text)
        if (sensitive && Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            clip.description.extras = PersistableBundle().apply {
                putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true)
            }
        }
        // The screen confirms the copy itself (the button turns into "Copied").
        cm.setPrimaryClip(clip)
    }

    override fun sendClipboard() {
        startActivity(Intent(this, ClipboardPushActivity::class.java))
    }

    override fun sendFiles() {
        startActivity(Intent(this, SendFilesActivity::class.java))
    }

    /** Turning on asks Android for the phone permissions first; nothing is enabled until it grants them. */
    override fun setCallAwareness(enabled: Boolean) {
        if (enabled) {
            if (hasPermission(Manifest.permission.READ_PHONE_STATE)) {
                callPrefs.enabled = true
                CompanionService.onCallAwarenessChanged()
                if (!hasPermission(Manifest.permission.ANSWER_PHONE_CALLS)) {
                    requestCallPermissions.launch(arrayOf(Manifest.permission.ANSWER_PHONE_CALLS))
                }
            } else {
                callPrefs.enabled = false
                permissionRouter.beforeLaunch(Manifest.permission.READ_PHONE_STATE)
                requestCallPermissions.launch(
                    arrayOf(Manifest.permission.READ_PHONE_STATE, Manifest.permission.ANSWER_PHONE_CALLS),
                )
            }
        } else {
            callPrefs.enabled = false
            CompanionService.onCallAwarenessChanged()
        }
        refresh()
    }

    override fun openAccess(id: String) {
        when (id) {
            "notifications" -> openNotificationAccess()
            "files" -> openAllFilesAccess()
            "post" -> requestPostNotifications()
            "battery" -> openBatterySettings()
            "camera" -> if (hasPermission(Manifest.permission.CAMERA)) {
                openAppInfo()
            } else {
                permissionRouter.beforeLaunch(Manifest.permission.CAMERA)
                requestCameraPermission.launch(Manifest.permission.CAMERA)
            }
            "input" -> tryStart(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))
        }
    }

    override fun openAppInfo() {
        tryStart(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", packageName, null)))
    }

    override fun openBatterySettings() {
        if (!tryStart(Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS))) openAppInfo()
    }

    // MARK: Helpers

    private fun hasPermission(p: String) = ContextCompat.checkSelfPermission(this, p) == PackageManager.PERMISSION_GRANTED

    private fun openNotificationAccess() {
        val component = ComponentName(this, NotificationRelayService::class.java).flattenToString()
        val detail = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            Intent(Settings.ACTION_NOTIFICATION_LISTENER_DETAIL_SETTINGS)
                .putExtra(Settings.EXTRA_NOTIFICATION_LISTENER_COMPONENT_NAME, component)
        } else {
            null
        }
        if (detail == null || !tryStart(detail)) tryStart(Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS))
    }

    private fun openAllFilesAccess() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return
        val perApp = Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.fromParts("package", packageName, null))
        if (!tryStart(perApp) && !tryStart(Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION))) openAppInfo()
    }

    private fun requestPostNotifications() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && !hasPermission(Manifest.permission.POST_NOTIFICATIONS)) {
            permissionRouter.beforeLaunch(Manifest.permission.POST_NOTIFICATIONS)
            requestPostNotifications.launch(Manifest.permission.POST_NOTIFICATIONS)
        } else {
            // Granted at the permission level but blocked in settings (or pre-13): open app notification settings.
            tryStart(Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, packageName))
        }
    }

    private fun tryStart(intent: Intent): Boolean = runCatching { startActivity(intent) }.isSuccess

    private companion object {
        const val REFRESH_MS = 1_000L
    }
}

/** Executor submission that cannot crash the UI thread after the executor was shut down. */
internal object BackgroundWork {
    /**
     * Runs [task] on [executor] unless it is shut down. Returns false instead of throwing
     * `RejectedExecutionException` (the V2437 crash of 2026-12-04: a refresh posted before
     * `onDestroy` ran after `statusReader.shutdown()`).
     */
    fun tryExecute(executor: ExecutorService, task: Runnable): Boolean {
        if (executor.isShutdown) return false
        return try {
            executor.execute(task)
            true
        } catch (_: RejectedExecutionException) {
            false
        }
    }
}

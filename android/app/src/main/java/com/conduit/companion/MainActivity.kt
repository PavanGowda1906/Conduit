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
import android.view.MotionEvent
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
import com.conduit.companion.ui.AccessId
import com.conduit.companion.ui.CompanionActions
import com.conduit.companion.ui.CompanionApp
import com.conduit.companion.ui.CompanionStatus
import com.conduit.companion.ui.CompanionTheme
import com.conduit.companion.ui.DisplayMotion
import com.conduit.companion.ui.LocalMotionBoost
import com.conduit.companion.ui.LocalReduceMotion
import com.conduit.companion.ui.PairState
import com.conduit.companion.ui.PixelMotion
import com.conduit.companion.ui.ThemePrefs

/**
 * Companion home (floating pill navigation, quick actions, Quick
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

    /** R-75: a refresh asked for during a read runs once more after it, never dropped. */
    private val reads = CoalescingRefresh(::startRead)

    /**
     * R-75: the service, pairing manager, listener and bridge announce their changes through
     * [CompanionLiveState]; this re-reads once per change while the activity is started.
     */
    private val liveListener: () -> Unit = { handler.post { refresh() } }

    /**
     * Safety net for values with no change callback (local IP addresses, battery-optimization
     * and other Settings toggles changed elsewhere). Was a 1 s poll (HANDOFF 7.4 item 6).
     */
    private val ticker = object : Runnable {
        override fun run() {
            refresh()
            handler.postDelayed(this, FALLBACK_REFRESH_MS)
        }
    }

    /** Task 15: high refresh rate only while something moves. */
    private val motion by lazy { DisplayMotion.boosterFor(this, handler) }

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

    private val requestCallerPermissions =
        registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { _ ->
            // The number is what it needs; without Contacts the computer shows that.
            val granted = hasPermission(Manifest.permission.READ_CALL_LOG)
            permissionRouter.afterResult(Manifest.permission.READ_CALL_LOG, granted, R.string.permission_settings_call_log)
            callPrefs.lookUpCaller = granted
            CompanionService.onCallAwarenessChanged()
            refresh()
        }

    private val requestContacts =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
            // Allowed in App info then, it is on without another tap.
            contacts.enabled = permissionRouter.afterResult(
                Manifest.permission.READ_CONTACTS, granted, R.string.permission_settings_contacts,
            ) || granted
            refresh()
        }

    private val requestCameraPermission =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
            permissionRouter.afterResult(Manifest.permission.CAMERA, granted, R.string.permission_settings_camera)
            refresh()
        }

    /** Android 9 and 10: the storage permission stands where All Files Access is later. */
    private val requestStorage =
        registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { _ ->
            permissionRouter.afterResult(
                Manifest.permission.WRITE_EXTERNAL_STORAGE,
                hasPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE),
                R.string.permission_settings_storage,
            )
            refresh()
        }

    private val requestNearbyPermissions =
        registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { _ ->
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                permissionRouter.afterResult(
                    Manifest.permission.BLUETOOTH_ADVERTISE,
                    BleBeacon.nearbyGranted(this),
                    R.string.permission_settings_nearby,
                )
            }
            CompanionService.onNearbyPermissionChanged()
            refresh()
        }

    private val callPrefs by lazy { CallAwarenessPrefs(this) }
    private val contacts by lazy { ContactsBridge(this) }

    /** The question of the computer's "Allow on the phone". */
    private var asksForContacts by mutableStateOf(false)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val displayId = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            display?.displayId ?: Display.DEFAULT_DISPLAY
        } else {
            @Suppress("DEPRECATION")
            windowManager.defaultDisplay.displayId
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
        // Not again after the screen was turned.
        asksForContacts = savedInstanceState?.getBoolean(ASKS_FOR_CONTACTS) ?: isAskingForContacts(intent)
        applySystemBars(dark = true)
        DisplayMotion.enableTouchBoost(this)
        motion.boost()
        // R-76: no synchronous read here; the first status is shown once the pairing is loaded
        // (refreshAsync in onResume announces it), so nothing actionable renders as "unpaired".
        val prefs = ThemePrefs.get(this)

        setContent {
            CompanionTheme { resolved ->
                LaunchedEffect(resolved.palette.isDark, resolved.palette.surface) {
                    applySystemBars(resolved.palette.isDark)
                    window.setBackgroundDrawable(ColorDrawable(resolved.palette.surface.toArgb()))
                }
                CompositionLocalProvider(LocalReduceMotion provides reduceMotion, LocalMotionBoost provides motionBoost) {
                    status?.let {
                        CompanionApp(it, resolved, prefs, this@MainActivity, asksForContacts, onAskedForContacts = { asksForContacts = false })
                    }
                }
            }
        }
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putBoolean(ASKS_FOR_CONTACTS, asksForContacts)
    }

    private val motionBoost: () -> Unit = { motion.boost() }

    override fun dispatchTouchEvent(ev: MotionEvent?): Boolean {
        motion.boost()
        return super.dispatchTouchEvent(ev)
    }

    override fun onStart() {
        super.onStart()
        CompanionLiveState.subscribe(liveListener)
    }

    override fun onStop() {
        CompanionLiveState.unsubscribe(liveListener)
        super.onStop()
    }

    override fun onResume() {
        super.onResume()
        reduceMotion = DisplayMotion.reduceMotion(this)
        PixelMotion.reduceMotion = reduceMotion
        NotificationRelayService.requestRebindIfNeeded(this)
        // Publishes through CompanionLiveState when the stored pairing differs.
        PairingSessionManager.refreshAsync(this)
        // Android may have ended the service since; "turned off by you" is respected.
        CompanionService.revive(this)
        // Permissions can only change while we were away; the ticker re-reads them.
        handler.post(ticker)
    }

    override fun onPause() {
        handler.removeCallbacks(ticker)
        motion.stop()
        super.onPause()
    }

    private fun refresh() = reads.request()

    private fun startRead(): Boolean {
        val app = applicationContext
        return BackgroundWork.tryExecute(statusReader) {
            val next = runCatching { CompanionStatus.read(app).copy(inputTried = inputTried) }.getOrNull()
            handler.post {
                reads.finished()
                // Equal values don't recompose (structural equality); Loading is never shown (R-76).
                if (PairState.shouldShow(next, status)) {
                    if (status != null) motion.boost()
                    status = next
                }
            }
        }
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
        refresh()
    }

    override fun turnOffWirelessScrcpy() {
        val app = applicationContext
        // Revoking commits to disk and closes sockets: never on the main thread.
        BackgroundWork.tryExecute(statusReader) {
            CompanionService.userTurnOffAdbBridge(app)
            handler.post { refresh() }
        }
    }

    override fun allowWirelessScrcpy() {
        val app = applicationContext
        BackgroundWork.tryExecute(statusReader) {
            CompanionService.allowAdbBridge(app)
            handler.post { refresh() }
        }
    }

    override fun setWireless(enabled: Boolean) {
        CompanionService.setWirelessEnabled(this, enabled)
        if (enabled && PairingSessionManager.currentSnapshot().isPaired && !CompanionService.isRunning) {
            CompanionService.startByUser(this)
        }
        refresh()
    }

    override fun scanQr() {
        startActivity(Intent(this, QrPairActivity::class.java))
    }

    override fun startCodePairing() {
        PairingSessionManager.startPairing(this)
        refresh()
    }

    override fun cancelPairing() {
        PairingSessionManager.cancel()
        refresh()
    }

    override fun unpair() {
        PairingSessionManager.unpairAsync(this)
    }

    override fun disconnectMac() {
        CompanionService.pauseConnections(this, untilResumed = false)
        refresh()
    }

    override fun stayDisconnected() {
        CompanionService.pauseConnections(this, untilResumed = true)
        refresh()
    }

    override fun resumeMac() {
        CompanionService.resumeConnections(this)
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

    /** Nothing is looked up until Android has asked the user. */
    override fun setCallerLookup(enabled: Boolean) {
        val missing = listOf(Manifest.permission.READ_CALL_LOG, Manifest.permission.READ_CONTACTS).filterNot(::hasPermission)
        callPrefs.lookUpCaller = enabled && hasPermission(Manifest.permission.READ_CALL_LOG)
        CompanionService.onCallAwarenessChanged()
        if (enabled && missing.isNotEmpty()) {
            permissionRouter.beforeLaunch(Manifest.permission.READ_CALL_LOG)
            requestCallerPermissions.launch(missing.toTypedArray())
        }
        refresh()
    }

    override fun setContactsForComputer(enabled: Boolean) {
        contacts.enabled = enabled
        if (enabled && !hasPermission(Manifest.permission.READ_CONTACTS)) {
            permissionRouter.beforeLaunch(Manifest.permission.READ_CONTACTS)
            requestContacts.launch(Manifest.permission.READ_CONTACTS)
        }
        refresh()
    }

    /** Only adb can start that name of this page (the manifest guards it with DUMP). */
    private fun isAskingForContacts(intent: Intent?) = intent?.component?.className == "$packageName.AskForContacts" &&
        // Opened again from the recent apps: that question is over.
        intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY == 0 && !contacts.isOn

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        if (isAskingForContacts(intent)) asksForContacts = true
    }

    override fun openAccess(id: AccessId) {
        when (id) {
            AccessId.Notifications -> openNotificationAccess()
            AccessId.Files -> openAllFilesAccess()
            AccessId.Post -> requestPostNotifications()
            AccessId.Battery -> openBatterySettings()
            AccessId.Camera -> if (hasPermission(Manifest.permission.CAMERA)) {
                openAppInfo()
            } else {
                permissionRouter.beforeLaunch(Manifest.permission.CAMERA)
                requestCameraPermission.launch(Manifest.permission.CAMERA)
            }
            AccessId.Input -> {
                inputTried = true
                tryStart(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))
            }
            AccessId.Nearby -> if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S || BleBeacon.nearbyGranted(this)) {
                openAppInfo()
            } else {
                permissionRouter.beforeLaunch(Manifest.permission.BLUETOOTH_ADVERTISE)
                requestNearbyPermissions.launch(
                    arrayOf(Manifest.permission.BLUETOOTH_ADVERTISE, Manifest.permission.BLUETOOTH_CONNECT),
                )
            }
        }
    }

    override fun openAppInfo() {
        tryStart(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", packageName, null)))
    }

    override fun stopRinging() {
        CompanionService.stopRinging(this)
        handler.postDelayed({ refresh() }, 300)
    }

    override fun stopCamera() {
        CompanionService.stopCameraFromApp(this)
        handler.postDelayed({ refresh() }, 300)
    }

    override fun showOnComputer(surface: PhoneSurface, on: Boolean) = SurfacesLink.shared.request(surface, on)
    override fun switchCamera(to: CameraLens) = SurfacesLink.shared.request(to)

    override fun openBatterySettings() {
        if (!tryStart(Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS))) openAppInfo()
    }

    override fun openMakersSaver() {
        val pages = MakersSaver.of(this)?.intents(this).orEmpty()
        if (pages.none(::tryStart)) openAppInfo()
    }

    override fun makersSaverDone() {
        CompanionPrefs.setSaverDone(this)
        refresh()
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
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) {
            if (hasPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE)) {
                openAppInfo()
            } else {
                permissionRouter.beforeLaunch(Manifest.permission.WRITE_EXTERNAL_STORAGE)
                requestStorage.launch(
                    arrayOf(Manifest.permission.READ_EXTERNAL_STORAGE, Manifest.permission.WRITE_EXTERNAL_STORAGE),
                )
            }
            return
        }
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
        /** [CompanionStatus.inputTried]; kept while the app runs, also when Android makes this activity anew. */
        @Volatile
        var inputTried = false

        const val FALLBACK_REFRESH_MS = 5_000L
        const val ASKS_FOR_CONTACTS = "asks_for_contacts"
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

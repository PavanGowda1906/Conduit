package com.conduit.companion

import android.Manifest
import android.app.ActivityOptions
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.ComponentName
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.PersistableBundle
import android.os.PowerManager
import android.provider.Settings
import android.view.Display
import android.view.View
import android.widget.TextView
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import com.google.android.material.button.MaterialButton
import com.google.android.material.materialswitch.MaterialSwitch

/**
 * Companion control screen: service state, Mac connection and the permissions Conduit needs,
 * each reported as Android actually sees it (nothing is assumed granted).
 */
class MainActivity : AppCompatActivity() {
    private val handler = Handler(Looper.getMainLooper())
    private val ticker = object : Runnable {
        override fun run() {
            refresh()
            handler.postDelayed(this, REFRESH_MS)
        }
    }

    private val requestPostNotifications =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) { refresh() }

    private val requestCallPermissions =
        registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { result ->
            // Awareness needs READ_PHONE_STATE; ANSWER_PHONE_CALLS only adds answer/end.
            val granted = result[Manifest.permission.READ_PHONE_STATE] == true || hasPermission(Manifest.permission.READ_PHONE_STATE)
            callPrefs.enabled = granted
            callDenied = !granted
            CompanionService.onCallAwarenessChanged()
            refresh()
        }

    private val requestCameraPermission =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) { refresh() }
    private lateinit var mediaCameraStatus: TextView
    private lateinit var mediaInputStatus: TextView
    private lateinit var mediaAllowCamera: View

    private lateinit var callPrefs: CallAwarenessPrefs
    private var callDenied = false
    private lateinit var callSwitch: MaterialSwitch
    private lateinit var callStatus: TextView
    private lateinit var callAppInfo: View

    private lateinit var serviceStatus: TextView
    private lateinit var clientStatus: TextView
    private lateinit var toggleService: MaterialButton
    private lateinit var pairingStatus: TextView
    private lateinit var pairingEventStatus: TextView
    private lateinit var pairingActiveBox: View
    private lateinit var pairingCountdown: TextView
    private lateinit var pairingUriText: TextView
    private lateinit var copyPairingButton: MaterialButton
    private lateinit var scanQrButton: MaterialButton
    private lateinit var pairActionButton: MaterialButton
    private lateinit var unpairButton: MaterialButton
    private lateinit var wirelessSwitch: MaterialSwitch
    private lateinit var wirelessStatus: TextView
    private lateinit var notifStatus: TextView
    private lateinit var notifHint: TextView
    private lateinit var postStatus: TextView
    private lateinit var postButton: MaterialButton
    private lateinit var batteryStatus: TextView
    private lateinit var filesStatus: TextView
    private lateinit var filesButton: MaterialButton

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
        setContentView(R.layout.activity_main)
        serviceStatus = findViewById(R.id.service_status)
        clientStatus = findViewById(R.id.client_status)
        toggleService = findViewById(R.id.toggle_service)
        pairingStatus = findViewById(R.id.pairing_status)
        pairingEventStatus = findViewById(R.id.pairing_event_status)
        pairingActiveBox = findViewById(R.id.pairing_active_box)
        pairingCountdown = findViewById(R.id.pairing_countdown)
        pairingUriText = findViewById(R.id.pairing_uri_text)
        copyPairingButton = findViewById(R.id.copy_pairing_code)
        scanQrButton = findViewById(R.id.scan_qr_button)
        pairActionButton = findViewById(R.id.pair_action_button)
        unpairButton = findViewById(R.id.unpair_button)
        wirelessSwitch = findViewById(R.id.wireless_switch)
        wirelessStatus = findViewById(R.id.wireless_status)
        notifStatus = findViewById(R.id.notif_status)
        notifHint = findViewById(R.id.notif_hint)
        postStatus = findViewById(R.id.post_status)
        postButton = findViewById(R.id.post_button)
        batteryStatus = findViewById(R.id.battery_status)
        filesStatus = findViewById(R.id.files_status)
        filesButton = findViewById(R.id.files_button)
        filesButton.setOnClickListener { openAllFilesAccess() }

        callPrefs = CallAwarenessPrefs(this)
        callSwitch = findViewById(R.id.call_switch)
        callStatus = findViewById(R.id.call_status)
        callAppInfo = findViewById(R.id.call_app_info)
        callAppInfo.setOnClickListener { openAppInfo() }
        callSwitch.setOnClickListener { onCallSwitchClicked() }

        mediaCameraStatus = findViewById(R.id.media_camera_status)
        mediaInputStatus = findViewById(R.id.media_input_status)
        mediaAllowCamera = findViewById(R.id.media_allow_camera)
        mediaAllowCamera.setOnClickListener { requestCameraPermission.launch(Manifest.permission.CAMERA) }
        findViewById<View>(R.id.media_input_settings).setOnClickListener {
            tryStart(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))
        }
        toggleService.setOnClickListener { toggleService() }
        scanQrButton.setOnClickListener { startActivity(Intent(this, QrPairActivity::class.java)) }
        pairActionButton.setOnClickListener { onPairActionClicked() }
        copyPairingButton.setOnClickListener { copyPairingCode() }
        unpairButton.setOnClickListener { onUnpairClicked() }
        wirelessSwitch.setOnClickListener { onWirelessSwitchClicked() }
        findViewById<View>(R.id.notif_settings).setOnClickListener { openNotificationAccess() }
        findViewById<View>(R.id.notif_app_info).setOnClickListener { openAppInfo() }
        postButton.setOnClickListener { requestPostNotifications() }
        findViewById<View>(R.id.battery_settings).setOnClickListener { openBatterySettings() }
        findViewById<View>(R.id.battery_app_info).setOnClickListener { openAppInfo() }
    }

    override fun onResume() {
        super.onResume()
        NotificationRelayService.requestRebindIfNeeded(this)
        PairingSessionManager.refreshAsync(this) { handler.post { refresh() } }
        handler.post(ticker)
    }

    override fun onPause() {
        handler.removeCallbacks(ticker)
        super.onPause()
    }

    private fun refreshMediaCard() {
        val camera = hasPermission(Manifest.permission.CAMERA)
        mediaCameraStatus.setText(if (camera) R.string.wireless_media_camera_granted else R.string.wireless_media_camera_missing)
        mediaAllowCamera.visibility = if (camera) View.GONE else View.VISIBLE
        val input = ConduitInputAccessibilityService.instance != null
        mediaInputStatus.setText(if (input) R.string.wireless_media_input_on else R.string.wireless_media_input_off)
    }

    private fun refresh() {
        refreshMediaCard()
        val running = CompanionService.isRunning
        serviceStatus.setText(if (running) R.string.service_running else R.string.service_stopped)
        clientStatus.setText(
            when {
                !running -> R.string.client_none
                CompanionService.isClientConnected && CompanionService.currentSessionRouteIsLan ->
                    R.string.client_connected_wifi
                CompanionService.isClientConnected -> R.string.client_connected
                CompanionService.isLanListening -> R.string.client_waiting_wireless
                else -> R.string.client_waiting
            },
        )
        toggleService.setText(if (running) R.string.action_stop else R.string.action_start)

        val granted = NotificationRelayService.isGranted(this)
        notifStatus.setText(
            when {
                granted && NotificationRelayService.bound -> R.string.notif_granted_bound
                granted -> R.string.notif_granted_unbound
                else -> R.string.notif_not_granted
            },
        )
        // Sideloaded apps hit "Restricted setting" on Android 13+, enforced more broadly on 15/16.
        notifHint.visibility = if (!granted && Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) View.VISIBLE else View.GONE

        val filesGranted = AndroidVfsBackend.hasAllFilesAccess()
        filesStatus.setText(
            when {
                Build.VERSION.SDK_INT < Build.VERSION_CODES.R -> R.string.files_unsupported
                filesGranted -> R.string.files_granted
                else -> R.string.files_denied
            },
        )
        filesButton.visibility = if (filesGranted || Build.VERSION.SDK_INT < Build.VERSION_CODES.R) View.GONE else View.VISIBLE

        val postGranted = NotificationManagerCompat.from(this).areNotificationsEnabled()
        postStatus.setText(if (postGranted) R.string.post_granted else R.string.post_denied)
        postButton.visibility = if (postGranted) View.GONE else View.VISIBLE

        refreshCallCard()

        val pm = getSystemService(PowerManager::class.java)
        val unrestricted = pm?.isIgnoringBatteryOptimizations(packageName) == true
        batteryStatus.setText(if (unrestricted) R.string.battery_unrestricted else R.string.battery_optimized)

        refreshPairingCard()
        refreshWirelessCard()
    }

    private fun refreshWirelessCard() {
        val snap = PairingSessionManager.currentSnapshot()
        val wirelessEnabled = CompanionService.isWirelessEnabled(this)
        wirelessSwitch.isChecked = wirelessEnabled
        val localIps = NetworkAddressHelper.localCandidateIps().joinToString(", ").ifEmpty { "none" }
        wirelessStatus.text = when {
            !wirelessEnabled -> getString(R.string.wireless_status_off)
            !snap.isPaired -> getString(R.string.wireless_status_unpaired, localIps)
            !CompanionService.isRunning -> getString(R.string.wireless_status_enabled_stopped)
            localIps == "none" -> getString(R.string.wireless_status_active_no_ip)
            else -> getString(R.string.wireless_status_active, localIps)
        }
    }

    private fun onWirelessSwitchClicked() {
        val checked = wirelessSwitch.isChecked
        CompanionService.setWirelessEnabled(this, checked)
        if (checked && PairingSessionManager.currentSnapshot().isPaired && !CompanionService.isRunning) {
            ContextCompat.startForegroundService(this, Intent(this, CompanionService::class.java))
        }
        refresh()
    }

    private fun refreshPairingCard() {
        val snap = PairingSessionManager.currentSnapshot()
        val peerId = snap.peerId
        pairingStatus.text = when {
            peerId == null -> getString(R.string.pairing_unpaired)
            !snap.deviceName.isNullOrBlank() -> getString(R.string.pairing_paired_named, snap.deviceName, peerId)
            else -> getString(R.string.pairing_paired, peerId)
        }

        val serverState = snap.serverState
        val isListening = serverState is PairingServerState.Listening
        if (serverState is PairingServerState.Listening) {
            val remainingSec = ((serverState.expiresAtMs - System.currentTimeMillis()).coerceAtLeast(0L) + 999L) / 1000L
            pairingActiveBox.visibility = View.VISIBLE
            pairingCountdown.text = getString(R.string.pairing_active_ttl, remainingSec.toInt())
            pairingUriText.text = serverState.uri
        } else {
            pairingActiveBox.visibility = View.GONE
            pairingUriText.text = ""
        }

        val eventMsg: String? = when (serverState) {
            is PairingServerState.Completed ->
                getString(R.string.pairing_completed, serverState.peerName, serverState.sasCode)
            PairingServerState.FailedLocked -> getString(R.string.pairing_locked)
            PairingServerState.Expired -> getString(R.string.pairing_expired)
            PairingServerState.Cancelled -> getString(R.string.pairing_cancelled)
            is PairingServerState.Listening, null -> snap.lastError
        }
        if (eventMsg != null) {
            pairingEventStatus.visibility = View.VISIBLE
            pairingEventStatus.text = eventMsg
        } else {
            pairingEventStatus.visibility = View.GONE
        }

        pairActionButton.setText(
            when {
                isListening -> R.string.action_cancel_pairing
                snap.isPaired -> R.string.action_rotate_key
                else -> R.string.action_pair
            },
        )
        scanQrButton.visibility = if (isListening) View.GONE else View.VISIBLE
        unpairButton.visibility = if (snap.isPaired && !isListening) View.VISIBLE else View.GONE
    }

    private fun onPairActionClicked() {
        val snap = PairingSessionManager.currentSnapshot()
        if (snap.serverState is PairingServerState.Listening) {
            PairingSessionManager.cancel()
            refresh()
        } else {
            PairingSessionManager.startPairing(this) { handler.post { refresh() } }
        }
    }

    private fun copyPairingCode() {
        val uri = pairingUriText.text?.toString()?.takeIf { it.isNotBlank() } ?: return
        val cm = getSystemService(ClipboardManager::class.java) ?: return
        val clip = ClipData.newPlainText("Conduit pairing code", uri)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            clip.description.extras = PersistableBundle().apply {
                putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true)
            }
        }
        cm.setPrimaryClip(clip)
        Toast.makeText(this, R.string.pairing_copied, Toast.LENGTH_SHORT).show()
    }

    private fun onUnpairClicked() {
        PairingSessionManager.unpairAsync(this) { handler.post { refresh() } }
    }

    private fun hasPermission(p: String) = ContextCompat.checkSelfPermission(this, p) == PackageManager.PERMISSION_GRANTED

    /** Turning on asks Android for the phone permissions first; nothing is enabled until it grants them. */
    private fun onCallSwitchClicked() {
        if (callSwitch.isChecked) {
            callDenied = false
            if (hasPermission(Manifest.permission.READ_PHONE_STATE)) {
                callPrefs.enabled = true
                CompanionService.onCallAwarenessChanged()
                if (!hasPermission(Manifest.permission.ANSWER_PHONE_CALLS)) {
                    requestCallPermissions.launch(arrayOf(Manifest.permission.ANSWER_PHONE_CALLS))
                }
            } else {
                // Stay off until the system dialog reports a grant.
                callPrefs.enabled = false
                requestCallPermissions.launch(
                    arrayOf(Manifest.permission.READ_PHONE_STATE, Manifest.permission.ANSWER_PHONE_CALLS),
                )
            }
        } else {
            callPrefs.enabled = false
            callDenied = false
            CompanionService.onCallAwarenessChanged()
        }
        refresh()
    }

    private fun refreshCallCard() {
        val telephony = packageManager.hasSystemFeature(PackageManager.FEATURE_TELEPHONY)
        val readGranted = hasPermission(Manifest.permission.READ_PHONE_STATE)
        // Permission revoked in system settings turns the feature off, never silently on.
        if (callPrefs.enabled && !readGranted) {
            callPrefs.enabled = false
            CompanionService.onCallAwarenessChanged()
        }
        val enabled = callPrefs.enabled
        callSwitch.isEnabled = telephony
        callSwitch.isChecked = enabled
        callStatus.setText(
            when {
                !telephony -> R.string.call_unsupported
                enabled && hasPermission(Manifest.permission.ANSWER_PHONE_CALLS) -> R.string.call_on_full
                enabled -> R.string.call_on_state_only
                callDenied -> R.string.call_denied
                else -> R.string.call_off
            },
        )
        callAppInfo.visibility = if (callDenied || (enabled && !hasPermission(Manifest.permission.ANSWER_PHONE_CALLS))) View.VISIBLE else View.GONE
    }

    private fun toggleService() {
        val intent = Intent(this, CompanionService::class.java)
        if (CompanionService.isRunning) {
            stopService(intent)
        } else {
            ContextCompat.startForegroundService(this, intent)
        }
        handler.postDelayed({ refresh() }, 300)
    }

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
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) !=
            android.content.pm.PackageManager.PERMISSION_GRANTED
        ) {
            requestPostNotifications.launch(Manifest.permission.POST_NOTIFICATIONS)
        } else {
            // Granted at the permission level but blocked in settings (or pre-13): open app notification settings.
            tryStart(Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, packageName))
        }
    }

    private fun openBatterySettings() {
        if (!tryStart(Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS))) openAppInfo()
    }

    private fun openAppInfo() {
        tryStart(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", packageName, null)))
    }

    private fun tryStart(intent: Intent): Boolean = runCatching { startActivity(intent) }.isSuccess

    private companion object {
        const val REFRESH_MS = 1_000L
    }
}

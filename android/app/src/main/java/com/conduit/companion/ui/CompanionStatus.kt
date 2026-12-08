package com.conduit.companion.ui

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.os.PowerManager
import androidx.compose.runtime.Immutable
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import com.conduit.companion.AndroidVfsBackend
import com.conduit.companion.CallAwarenessPrefs
import com.conduit.companion.CompanionPrefs
import com.conduit.companion.CompanionService
import com.conduit.companion.ConduitInputAccessibilityService
import com.conduit.companion.NetworkAddressHelper
import com.conduit.companion.NotificationRelayService
import com.conduit.companion.PairingServerState
import com.conduit.companion.PairingSessionManager

/** How the Mac is reaching this phone right now. */
enum class LinkState { ServiceStopped, Paused, Waiting, ConnectedUsb, ConnectedWifi }

/** One permission or system setting Conduit depends on. */
@Immutable
data class AccessItem(
    val id: String,
    val title: String,
    val subtitle: String,
    val icon: String,
    val granted: Boolean,
    /** Counted in the "needs attention" badge (optional extras are not). */
    val required: Boolean,
    val actionLabel: String?,
)

/**
 * Everything the companion screens show, read from the service, pairing manager and Android
 * permission APIs. A plain value: screens recompose only when something actually changed.
 */
@Immutable
data class CompanionStatus(
    val link: LinkState,
    val lanListening: Boolean,
    val wirelessEnabled: Boolean,
    val paired: Boolean,
    val peerId: String?,
    val macName: String?,
    val pairing: PairingServerState?,
    val pairingError: String?,
    val localIps: List<String>,
    val callAwareness: Boolean,
    val hasTelephony: Boolean,
    val access: List<AccessItem>,
    /** `wireless_scrcpy_enabled`: the Mac may run scrcpy here through the encrypted bridge. */
    val bridgeEnabled: Boolean = false,
    /** adbd's `adb tcpip` port the bridge forwards to; null when not armed this boot. */
    val bridgeArmedPort: Int? = null,
    /** Live bridge sessions from the Mac. */
    val bridgeSessions: Int = 0,
    /** F-18: turned off on this phone; the Mac cannot turn it on until the user allows it here. */
    val bridgeUserRevoked: Boolean = false,
) {
    val connected get() = link == LinkState.ConnectedUsb || link == LinkState.ConnectedWifi
    val attentionCount get() = access.count { it.required && !it.granted }
    fun access(id: String) = access.first { it.id == id }

    companion object {
        /**
         * Task 15: the same predicate as the file backend. Below Android 11 there is nothing to
         * grant, so the row says so (not "granted", which the backend would contradict) and is
         * not counted as needing attention.
         */
        fun filesAccessItem(sdkInt: Int, granted: Boolean): AccessItem = when {
            granted -> AccessItem(
                "files", "All files access", "Your Mac can browse and copy files",
                "folder_shared", true, required = true, actionLabel = "Allow",
            )
            sdkInt < Build.VERSION_CODES.R -> AccessItem(
                "files", "All files access", "Needs Android 11 or later; your Mac can't browse files on this phone",
                "folder_shared", false, required = false, actionLabel = "Info",
            )
            else -> AccessItem(
                "files", "All files access", "Your Mac can't see any files yet",
                "folder_shared", false, required = true, actionLabel = "Allow",
            )
        }

        fun read(context: Context): CompanionStatus {
            val running = CompanionService.isRunning
            val link = when {
                !running -> LinkState.ServiceStopped
                CompanionPrefs.loadPaused(context) -> LinkState.Paused
                CompanionService.isClientConnected && CompanionService.currentSessionRouteIsLan -> LinkState.ConnectedWifi
                CompanionService.isClientConnected -> LinkState.ConnectedUsb
                else -> LinkState.Waiting
            }
            val snap = PairingSessionManager.currentSnapshot()
            fun has(p: String) = ContextCompat.checkSelfPermission(context, p) == PackageManager.PERMISSION_GRANTED

            val notifGranted = NotificationRelayService.isGranted(context)
            val filesGranted = AndroidVfsBackend.hasAllFilesAccess()
            val postGranted = NotificationManagerCompat.from(context).areNotificationsEnabled()
            val battery = context.getSystemService(PowerManager::class.java)?.isIgnoringBatteryOptimizations(context.packageName) == true
            val camera = has(Manifest.permission.CAMERA)
            val input = ConduitInputAccessibilityService.instance != null
            val telephony = context.packageManager.hasSystemFeature(PackageManager.FEATURE_TELEPHONY)
            val callPrefs = CallAwarenessPrefs(context)

            val access = listOf(
                AccessItem(
                    "notifications", "Notification access",
                    when {
                        notifGranted && NotificationRelayService.bound -> "Relaying notifications to your Mac"
                        notifGranted -> "Granted, waiting for Android to connect the listener"
                        else -> "Your Mac won't receive notifications"
                    },
                    "notifications_active", notifGranted, required = true, actionLabel = "Open",
                ),
                filesAccessItem(Build.VERSION.SDK_INT, filesGranted),
                AccessItem(
                    "post", "Show notifications",
                    if (postGranted) "Status notification is visible" else "Service runs, but its status is hidden",
                    "notifications", postGranted, required = true, actionLabel = "Allow",
                ),
                AccessItem(
                    "battery", "Unrestricted battery",
                    if (battery) "Android won't stop Conduit in the background" else "Android may stop Conduit in the background",
                    "battery_saver", battery, required = true, actionLabel = "Open",
                ),
                AccessItem(
                    "camera", "Camera",
                    if (camera) "Wireless Phone Camera and QR pairing can use it" else "Needed for Phone Camera and QR pairing",
                    "photo_camera", camera, required = false, actionLabel = "Allow",
                ),
                AccessItem(
                    "input", "Conduit Input",
                    if (input) "Your Mac can tap and swipe while mirroring" else "Optional: lets your Mac control the phone while mirroring",
                    "touch_app", input, required = false, actionLabel = "Settings",
                ),
            )

            val bridge = CompanionService.adbBridgeStatus(context)
            return CompanionStatus(
                link = link,
                lanListening = CompanionService.isLanListening,
                wirelessEnabled = CompanionPrefs.isWirelessEnabled(context),
                paired = snap.isPaired,
                peerId = snap.peerId,
                macName = snap.deviceName?.takeIf { it.isNotBlank() },
                pairing = snap.serverState,
                pairingError = snap.lastError,
                localIps = NetworkAddressHelper.localCandidateIps(),
                callAwareness = callPrefs.enabled && has(Manifest.permission.READ_PHONE_STATE),
                hasTelephony = telephony,
                access = access,
                bridgeEnabled = bridge.enabled,
                bridgeArmedPort = bridge.armedPort,
                bridgeSessions = CompanionService.adbBridgeSessionCount(),
                bridgeUserRevoked = CompanionService.adbBridgeUserRevoked(context),
            )
        }
    }
}

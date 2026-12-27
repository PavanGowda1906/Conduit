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
import com.conduit.companion.BleBeacon
import com.conduit.companion.CompanionService
import com.conduit.companion.ConduitInputAccessibilityService
import com.conduit.companion.NetworkAddressHelper
import com.conduit.companion.NotificationRelayService
import com.conduit.companion.PairingServerState
import com.conduit.companion.PairingSessionManager
import com.conduit.companion.MediaKind
import com.conduit.companion.PauseClock
import com.conduit.companion.PauseState
import com.conduit.companion.PhoneSetup
import com.conduit.companion.SurfacesLink
import com.conduit.companion.SurfacesWire
import android.app.AppOpsManager

/** How the paired computer is reaching this phone right now. */
enum class LinkState { ServiceStopped, Paused, Waiting, ConnectedUsb, ConnectedWifi, ConnectedEthernet }

/** R-79: the permissions and settings Conduit depends on; every `when` over it is exhaustive. */
enum class AccessId { Notifications, Files, Post, Battery, Camera, Input, Nearby }

/** One permission or system setting Conduit depends on. */
@Immutable
data class AccessItem(
    val id: AccessId,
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
/** R-76: whether this phone is paired, with "not read yet" kept apart from "not paired". */
enum class PairState {
    Loading, Paired, Unpaired;

    companion object {
        fun of(loaded: Boolean, isPaired: Boolean): PairState = when {
            !loaded -> Loading
            isPaired -> Paired
            else -> Unpaired
        }

        /**
         * The UI shows a status only once its pairing is known, so a cold start never renders a
         * paired phone as "No computer yet" (whose status pill would open the QR scanner).
         */
        fun shouldShow(next: CompanionStatus?, current: CompanionStatus?): Boolean =
            next != null && next.pairState != Loading && next != current
    }
}

@Immutable
data class CompanionStatus(
    val link: LinkState,
    val lanListening: Boolean,
    val wirelessEnabled: Boolean,
    /** R-76: Loading until the stored pairing has been read; never shown as "not paired". */
    val pairState: PairState,
    val peerId: String?,
    /** The paired computer's own name (hostname), as it sent it while pairing. */
    val computerName: String?,
    val pairing: PairingServerState?,
    val pairingError: String?,
    val localIps: List<String>,
    val callAwareness: Boolean,
    val hasTelephony: Boolean,
    val access: List<AccessItem>,
    /** `wireless_scrcpy_enabled`: the computer may run scrcpy here through the encrypted bridge. */
    val bridgeEnabled: Boolean = false,
    /** adbd's `adb tcpip` port the bridge forwards to; null when not armed this boot. */
    val bridgeArmedPort: Int? = null,
    /** Live bridge sessions from the computer. */
    val bridgeSessions: Int = 0,
    /** F-18: turned off on this phone; the computer cannot turn it on until the user allows it here. */
    val bridgeUserRevoked: Boolean = false,
    /** The Find My Phone alarm is playing right now. */
    val ringing: Boolean = false,
    /** Live wireless camera or screen stream, if any. */
    val media: MediaKind? = null,
    /** How this APK was installed; decides whether Restricted settings applies. */
    val installSource: PhoneSetup.InstallSource = PhoneSetup.InstallSource.Unknown,
    /** Installer package as Android reports it (null for adb installs). */
    val installer: String? = null,
    /** Android's `access_restricted_settings` app-op for this app. */
    val restricted: PhoneSetup.RestrictedState = PhoneSetup.RestrictedState.Unknown,
    /** While [link] is Paused: minutes until the computer may connect by itself; null when it stays out. */
    val pauseMinutes: Int? = null,
    /** What the computer can show of this phone and what it shows now; null when it does not say. */
    val surfaces: SurfacesWire.State? = null,
) {
    /** "MyLaptop", or a generic name when the computer sent none. */
    val computerLabel get() = computerName ?: if (paired) "Your computer" else "No computer yet"
    val readyCount get() = access.count { it.granted }
    val paired get() = pairState == PairState.Paired
    val connected get() = when (link) {
        LinkState.ConnectedUsb, LinkState.ConnectedWifi, LinkState.ConnectedEthernet -> true
        LinkState.ServiceStopped, LinkState.Paused, LinkState.Waiting -> false
    }
    val attentionCount get() = access.count { it.required && !it.granted }
    /** R-79: null instead of a throw during composition when an item is missing. */
    fun access(id: AccessId): AccessItem? = access.firstOrNull { it.id == id }

    /** Granted per [access]; a missing item counts as not granted. */
    fun granted(id: AccessId): Boolean = access(id)?.granted == true

    /**
     * R-84: Android 13+ "Restricted settings" blocks both notification access and accessibility
     * services for sideloaded apps, so the help shows while either is missing.
     */
    fun showRestrictedHelp(sdkInt: Int): Boolean =
        sdkInt >= Build.VERSION_CODES.TIRAMISU && (!granted(AccessId.Notifications) || !granted(AccessId.Input))

    companion object {
        /**
         * Task 15: the same predicate as the file backend. Below Android 11 there is nothing to
         * grant, so the row says so (not "granted", which the backend would contradict) and is
         * not counted as needing attention.
         */
        fun filesAccessItem(sdkInt: Int, granted: Boolean): AccessItem = when {
            granted -> AccessItem(
                AccessId.Files, "All files access", "Your computer can browse and copy files",
                "folder_shared", true, required = true, actionLabel = "Allow",
            )
            sdkInt < Build.VERSION_CODES.R -> AccessItem(
                AccessId.Files, "All files access", "Needs Android 11 or later; your computer can't browse files on this phone",
                "folder_shared", false, required = false, actionLabel = "Info",
            )
            else -> AccessItem(
                AccessId.Files, "All files access", "Your computer can't see any files yet",
                "folder_shared", false, required = true, actionLabel = "Allow",
            )
        }

        /** Installer as Android reports it; Android 10 cannot say. */
        private fun installInfo(context: Context): Pair<PhoneSetup.InstallSource, String?> {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return PhoneSetup.InstallSource.Unknown to null
            val info = runCatching { context.packageManager.getInstallSourceInfo(context.packageName) }.getOrNull()
                ?: return PhoneSetup.InstallSource.Unknown to null
            val installer = info.installingPackageName
            return PhoneSetup.classifyInstaller(installer) to installer
        }

        /** Reads the `access_restricted_settings` app-op (Android 13+); unknown when Android won't say. */
        private fun restrictedState(context: Context, source: PhoneSetup.InstallSource): PhoneSetup.RestrictedState {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return PhoneSetup.RestrictedState.Allowed
            val ops = context.getSystemService(AppOpsManager::class.java) ?: return PhoneSetup.RestrictedState.Unknown
            val mode = runCatching {
                ops.unsafeCheckOpNoThrow(OP_RESTRICTED_SETTINGS, context.applicationInfo.uid, context.packageName)
            }.getOrNull()
            return PhoneSetup.restrictedFromMode(mode, source)
        }

        private const val OP_RESTRICTED_SETTINGS = "android:access_restricted_settings"

        fun read(context: Context): CompanionStatus {
            val running = CompanionService.isRunning
            val shownRouteIsLan = CompanionService.shownRouteIsLan
            val pause = CompanionPrefs.pause(context).current()
            val link = when {
                !running -> LinkState.ServiceStopped
                pause != PauseState.None -> LinkState.Paused
                shownRouteIsLan == true -> if (CompanionService.shownRouteIsCable) LinkState.ConnectedEthernet else LinkState.ConnectedWifi
                shownRouteIsLan == false -> LinkState.ConnectedUsb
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
            val nearby = BleBeacon.nearbyGranted(context)
            val telephony = context.packageManager.hasSystemFeature(PackageManager.FEATURE_TELEPHONY)
            val callPrefs = CallAwarenessPrefs(context)

            val access = listOf(
                AccessItem(
                    AccessId.Notifications, "Notification access",
                    when {
                        notifGranted && NotificationRelayService.bound -> "Relaying notifications to your computer"
                        notifGranted -> "Granted, waiting for Android to connect the listener"
                        else -> "Your computer won't receive notifications"
                    },
                    "notifications_active", notifGranted, required = true, actionLabel = "Open",
                ),
                filesAccessItem(Build.VERSION.SDK_INT, filesGranted),
                AccessItem(
                    AccessId.Post, "Show notifications",
                    if (postGranted) "Status notification is visible" else "Service runs, but its status is hidden",
                    "notifications", postGranted, required = true, actionLabel = "Allow",
                ),
                AccessItem(
                    AccessId.Battery, "Unrestricted battery",
                    if (battery) "Android won't stop Conduit in the background" else "Android may stop Conduit in the background",
                    "battery_saver", battery, required = true, actionLabel = "Open",
                ),
                AccessItem(
                    AccessId.Camera, "Camera",
                    if (camera) "Wireless Phone Camera and QR pairing can use it" else "Needed for Phone Camera and QR pairing",
                    "photo_camera", camera, required = false, actionLabel = "Allow",
                ),
                AccessItem(
                    AccessId.Input, "Conduit Input",
                    if (input) "Your computer can tap and swipe while mirroring" else "Optional: lets your computer control the phone while mirroring",
                    "touch_app", input, required = false, actionLabel = "Settings",
                ),
            ) + listOfNotNull(
                // Android 12+ only: before that the beacon needs no runtime permission.
                AccessItem(
                    AccessId.Nearby, "Nearby devices",
                    if (nearby) "Your Mac can find this phone over Bluetooth, on any network layout"
                    else "Optional: lets your Mac find this phone over Bluetooth when Wi-Fi discovery can't",
                    "bluetooth", nearby, required = false, actionLabel = "Allow",
                ).takeIf { Build.VERSION.SDK_INT >= Build.VERSION_CODES.S },
            )

            val bridge = CompanionService.adbBridgeStatus(context)
            val install = installInfo(context)
            return CompanionStatus(
                link = link,
                lanListening = CompanionService.isLanListening,
                wirelessEnabled = CompanionPrefs.isWirelessEnabled(context),
                pairState = PairState.of(loaded = snap.loaded, isPaired = snap.isPaired),
                peerId = snap.peerId,
                computerName = snap.deviceName?.takeIf { it.isNotBlank() },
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
                ringing = CompanionService.isRinging,
                media = CompanionService.activeMediaKind,
                installSource = install.first,
                installer = install.second,
                restricted = restrictedState(context, install.first),
                pauseMinutes = (pause as? PauseState.Timed)?.let { PauseClock.minutesLeft(it.anchor.leftMs) },
                surfaces = SurfacesLink.shared.state,
            )
        }
    }
}

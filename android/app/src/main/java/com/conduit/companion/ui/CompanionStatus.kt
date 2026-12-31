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
import com.conduit.companion.CallerLookup
import com.conduit.companion.CompanionPrefs
import com.conduit.companion.ContactsBridge
import com.conduit.companion.BleBeacon
import com.conduit.companion.CompanionService
import com.conduit.companion.ConduitInputAccessibilityService
import com.conduit.companion.NetworkAddressHelper
import com.conduit.companion.NotificationRelayService
import com.conduit.companion.PairingServerState
import com.conduit.companion.PairingSessionManager
import com.conduit.companion.MakersSaver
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
/** One thing, one name, wherever the app speaks of it. */
object Names {
    const val WIFI = "Wi-Fi"
    const val CALLS = "Calls"
    const val CALLER = "Who is calling"
    const val CONTACTS = "Contacts for calls"
    const val CONTROL_COMPUTER = "Control the computer"
    /** Android's own list keeps the service's label, "Conduit Input". */
    const val CONTROL_FROM = "Control from the computer"
    /** "Wireless scrcpy" in the code and in the protocol. */
    const val SCREEN_OVER_WIFI = "Screen over Wi-Fi"
}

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
         * paired phone as an unpaired one (whose status pill would open the QR scanner).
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
    /** Android's `access_restricted_settings` app-op for this app. */
    val restricted: PhoneSetup.RestrictedState = PhoneSetup.RestrictedState.Unknown,
    /** While [link] is Paused: minutes until the computer may connect by itself; null when it stays out. */
    val pauseMinutes: Int? = null,
    /** What the computer can show of this phone and what it shows now; null when it does not say. */
    val surfaces: SurfacesWire.State? = null,
    /** The maker's own battery saver, where this phone has one that is known. */
    val saver: MakersSaver? = null,
    /** The user has seen to it. */
    val saverDone: Boolean = false,
    /** Android's page for Conduit Input was opened from here since the app started. */
    val inputTried: Boolean = false,
    /** Whether Conduit looks up who is calling, where the phone's own alert doesn't say it. */
    val callerLookup: CallerLookup = CallerLookup.NotNeeded,
    /** The computer may find people by name when a call is started there. */
    val contactsForComputer: Boolean = false,
    /** At the last call the phone's own alert didn't say who it was. */
    val callerIsKept: Boolean = false,
) {
    /** "MyLaptop", or a generic name when the computer sent none. */
    val computerLabel get() = computerName ?: "Your computer"
    val required get() = access.filter { it.required }
    val paired get() = pairState == PairState.Paired
    val connected get() = when (link) {
        LinkState.ConnectedUsb, LinkState.ConnectedWifi, LinkState.ConnectedEthernet -> true
        LinkState.ServiceStopped, LinkState.Paused, LinkState.Waiting -> false
    }
    val attentionCount get() = required.count { !it.granted }
    /** R-79: null instead of a throw during composition when an item is missing. */
    fun access(id: AccessId): AccessItem? = access.firstOrNull { it.id == id }

    /** Granted per [access]; a missing item counts as not granted. */
    fun granted(id: AccessId): Boolean = access(id)?.granted == true

    /**
     * R-84: Android 13+ "Restricted settings" blocks both notification access and accessibility
     * services for sideloaded apps. The help shows while the first is missing, which Conduit needs,
     * and for Conduit Input, which is optional, once turning it on was tried in vain.
     */
    fun showRestrictedHelp(sdkInt: Int): Boolean = sdkInt >= Build.VERSION_CODES.TIRAMISU &&
        (!granted(AccessId.Notifications) || inputTried && !granted(AccessId.Input))

    companion object {
        /** What a permission is for. Never that something works now: that also takes a connected computer. */
        fun accessLine(id: AccessId, granted: Boolean): String = when (id) {
            AccessId.Notifications ->
                if (granted) "Allowed. Your computer can show this phone's notifications while it is connected" else "Your computer can't show this phone's notifications yet"
            AccessId.Files ->
                if (granted) "Allowed. Your computer can open and copy this phone's files while it is connected" else "Your computer can't see any files yet"
            AccessId.Post ->
                if (granted) "Allowed. A silent notification says whether your computer is connected" else "You can't see whether your computer is connected"
            AccessId.Battery ->
                if (granted) "Allowed. Android lets Conduit run in the background" else "Android may stop Conduit in the background"
            AccessId.Camera ->
                if (granted) "Allowed. For the pairing code, and to use this phone as a camera" else "Needed for the pairing code, and to use this phone as a camera"
            AccessId.Input ->
                if (granted) "Allowed. Your computer can tap and type here while it shows this screen" else "Lets your computer tap and type here while it shows this screen"
            AccessId.Nearby ->
                if (granted) "Allowed. Your computer can find this phone over Bluetooth" else "Lets your computer find this phone over Bluetooth when Wi-Fi can't"
        }

        /** Task 15: the same predicate as the file backend. */
        fun filesAccessItem(granted: Boolean) = AccessItem(
            AccessId.Files, "All files access", accessLine(AccessId.Files, granted),
            "folder_shared", granted, required = true, actionLabel = "Allow",
        )

        private fun installSource(context: Context): PhoneSetup.InstallSource {
            val pm = context.packageManager
            val installer = runCatching {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) pm.getInstallSourceInfo(context.packageName).installingPackageName
                else @Suppress("DEPRECATION") pm.getInstallerPackageName(context.packageName)
            }.getOrElse { return PhoneSetup.InstallSource.Unknown }
            return PhoneSetup.classifyInstaller(installer)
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
            val filesGranted = AndroidVfsBackend.hasAllFilesAccess(context)
            val postGranted = NotificationManagerCompat.from(context).areNotificationsEnabled()
            val battery = context.getSystemService(PowerManager::class.java)?.isIgnoringBatteryOptimizations(context.packageName) == true
            val camera = has(Manifest.permission.CAMERA)
            val input = ConduitInputAccessibilityService.instance != null
            val nearby = BleBeacon.nearbyGranted(context)
            val telephony = context.packageManager.hasSystemFeature(PackageManager.FEATURE_TELEPHONY)
            val callPrefs = CallAwarenessPrefs(context)

            fun item(id: AccessId, title: String, icon: String, granted: Boolean, required: Boolean, action: String) =
                AccessItem(id, title, accessLine(id, granted), icon, granted, required, action)

            val access = listOfNotNull(
                item(AccessId.Notifications, "Notification access", "notifications_active", notifGranted, required = true, "Open").let {
                    if (notifGranted && !NotificationRelayService.bound) it.copy(subtitle = "Allowed, but Android hasn't started it yet. If that stays, restart this phone") else it
                },
                filesAccessItem(filesGranted),
                item(AccessId.Post, "Show notifications", "notifications", postGranted, required = true, "Allow"),
                item(AccessId.Battery, "Unrestricted battery", "battery_saver", battery, required = true, "Open"),
                item(AccessId.Camera, "Camera", "photo_camera", camera, required = false, "Allow"),
                item(AccessId.Input, Names.CONTROL_FROM, "touch_app", input, required = false, "Settings"),
                // Android 12+ only: before that the beacon needs no runtime permission.
                item(AccessId.Nearby, "Nearby devices", "bluetooth", nearby, required = false, "Allow")
                    .takeIf { Build.VERSION.SDK_INT >= Build.VERSION_CODES.S },
            )

            val bridge = CompanionService.adbBridgeStatus(context)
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
                restricted = restrictedState(context, installSource(context)),
                pauseMinutes = (pause as? PauseState.Timed)?.let { PauseClock.minutesLeft(it.anchor.leftMs) },
                surfaces = SurfacesLink.shared.state,
                saver = MakersSaver.of(context),
                saverDone = CompanionPrefs.isSaverDone(context),
                callerLookup = CallerLookup.of(
                    wanted = callPrefs.lookUpCaller,
                    callLog = has(Manifest.permission.READ_CALL_LOG),
                    contacts = has(Manifest.permission.READ_CONTACTS),
                    alertSaysIt = callPrefs.alertSaysIt,
                ),
                contactsForComputer = ContactsBridge(context).isOn,
                callerIsKept = callPrefs.alertSaysIt == false,
            )
        }
    }
}

package com.conduit.companion

import android.Manifest
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat

/**
 * Zero-click pairing over USB ("trust this computer"). The Mac asks over adb
 * (`content query --uri content://com.conduit.companion.state/usb_pair`) and this phone opens a
 * one-shot, 30 s loopback pairing window that the Mac reaches with `adb forward`. Plugging in a
 * phone whose user already authorized the Mac's adb key is the trust step, exactly as with the
 * code flow, minus copying the code: the adb shell can already do everything a pairing grants.
 *
 * Only the adb shell (and root) may ask, and a phone whose user turned Conduit off or paused the
 * Mac refuses. The answer carries the one-time token: it goes back to the shell only and is never
 * logged.
 */
object UsbPairing {
    const val PATH = "usb_pair"
    const val TTL_MS = 30_000L

    private const val ROOT_UID = 0
    private const val SHELL_UID = 2000

    sealed class Decision {
        data object Open : Decision()
        data class Refuse(val reason: String) : Decision()
    }

    /** Pure policy (unit-tested): who may ask, and when the phone's user said no. */
    fun decide(callingUid: Int, userDisabled: Boolean, paused: Boolean): Decision = when {
        callingUid != SHELL_UID && callingUid != ROOT_UID -> Decision.Refuse("denied")
        userDisabled -> Decision.Refuse("off")
        paused -> Decision.Refuse("paused")
        else -> Decision.Open
    }

    /**
     * Wireless Mode after a pairing nobody tapped: on when the user never chose (unplugging then
     * moves to Wi-Fi with no setup), but an explicit Off on the phone stays off.
     */
    fun wirelessAfterPairing(stored: Boolean?): Boolean = stored != false

    /**
     * Saved credentials: same revoke-then-reload path as the other pairings (F-10), plus
     * Wireless Mode per [wirelessAfterPairing]. The service start never clears "turned off by
     * you" ([CompanionService.startFromMac]).
     */
    internal fun persist(context: Context, creds: PairedCredentials) {
        val appCtx = context.applicationContext
        val store = SecureKeyStore(appCtx.filesDir)
        val replacing = store.hasStoredCredentials()
        PairingSessionManager.persistCodePairing(
            save = {
                store.save(sessionKey = creds.sessionKey, peerId = creds.peerId, deviceName = creds.deviceName)
                if (wirelessAfterPairing(CompanionPrefs.storedWirelessEnabled(appCtx))) {
                    CompanionPrefs.persistWirelessEnabled(appCtx, enabled = true, commitNow = true)
                }
            },
            revoke = { CompanionService.onCredentialsSaved(appCtx) },
            reload = {
                // A running service rebinds its listener at once (the Mac dials in a moment);
                // a stopped one is started by the Mac's adb hook, which is always allowed.
                CompanionService.onWirelessSettingsChanged(appCtx)
                CompanionService.startFromMac(appCtx, reloadWireless = true, credentialsChanged = true)
            },
        )
        postNotice(appCtx, creds.deviceName, replacing)
    }

    /** One quiet line so a pairing made without a tap is never invisible on the phone. */
    private fun postNotice(context: Context, macName: String, replaced: Boolean) {
        if (Build.VERSION.SDK_INT >= 33 &&
            ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) {
            return
        }
        val open = PendingIntent.getActivity(
            context, NOTICE_ID,
            Intent(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val text = context.getString(
            if (replaced) R.string.usb_pair_notice_replaced else R.string.usb_pair_notice_text,
            macName.ifBlank { "Mac" },
        )
        val n = NotificationCompat.Builder(context, CompanionService.CHANNEL_ID)
            .setSmallIcon(android.R.drawable.stat_sys_data_bluetooth)
            .setContentTitle(context.getString(R.string.usb_pair_notice_title))
            .setContentText(text)
            .setContentIntent(open)
            .setAutoCancel(true)
            .setTimeoutAfter(NOTICE_TIMEOUT_MS)
            .build()
        runCatching { NotificationManagerCompat.from(context).notify(NOTICE_ID, n) }
    }

    private const val NOTICE_ID = 1900
    private const val NOTICE_TIMEOUT_MS = 2L * 60 * 1000
}

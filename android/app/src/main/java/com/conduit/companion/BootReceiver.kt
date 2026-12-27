package com.conduit.companion

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import androidx.core.content.ContextCompat

/**
 * Brings the companion back after a reboot or an app update, so a paired Mac reconnects over
 * Wi-Fi without anyone opening the app. Both broadcasts may start a `connectedDevice`
 * foreground service from the background. Never starts a phone that is not paired or that its
 * user turned off. OEM auto-start managers can still withhold the broadcast.
 */
class BootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (!shouldHandle(intent.action)) return
        val appCtx = context.applicationContext
        val pending = goAsync()
        Thread({
            try {
                val paired = SecureKeyStore(appCtx.filesDir).hasStoredCredentials()
                if (shouldStart(paired = paired, userDisabled = CompanionPrefs.isUserDisabled(appCtx))) {
                    runCatching {
                        ContextCompat.startForegroundService(appCtx, Intent(appCtx, CompanionService::class.java))
                    }
                }
            } finally {
                pending.finish()
            }
        }, "conduit-boot").apply {
            isDaemon = true
            start()
        }
    }

    internal companion object {
        fun shouldHandle(action: String?): Boolean =
            action == Intent.ACTION_BOOT_COMPLETED || action == Intent.ACTION_MY_PACKAGE_REPLACED

        fun shouldStart(paired: Boolean, userDisabled: Boolean): Boolean = paired && !userDisabled
    }
}

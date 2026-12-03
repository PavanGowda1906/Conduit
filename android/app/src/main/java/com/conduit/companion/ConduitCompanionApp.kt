package com.conduit.companion

import android.app.Application
import android.app.NotificationChannel
import android.app.NotificationManager

class ConduitCompanionApp : Application() {
    override fun onCreate() {
        super.onCreate()
        AppForeground.register(this)
        com.conduit.companion.ui.MacThemeStore.init(this)
        val nm = getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(
            NotificationChannel(
                CompanionService.CHANNEL_ID,
                getString(R.string.channel_name),
                NotificationManager.IMPORTANCE_LOW,
            ).apply { description = getString(R.string.channel_description) },
        )
    }
}

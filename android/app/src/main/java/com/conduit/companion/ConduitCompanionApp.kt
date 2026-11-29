package com.conduit.companion

import android.app.Application
import android.app.NotificationChannel
import android.app.NotificationManager
import java.io.File
import java.security.SecureRandom

class ConduitCompanionApp : Application() {
    override fun onCreate() {
        super.onCreate()
        AppForeground.register(this)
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

/**
 * Session secret shared with the Mac, kept in app-private storage (backup disabled).
 * Provisioning it to the Mac belongs to the pairing slice; debug builds can read it with
 * `adb exec-out run-as com.conduit.companion cat files/session.key`.
 */
class SessionKeyStore(private val dir: File) {
    fun loadOrCreate(): ByteArray {
        val file = File(dir, FILE_NAME)
        if (file.isFile && file.length() >= Auth.MIN_SECRET_LEN) return file.readBytes()
        val key = ByteArray(KEY_LEN).also { SecureRandom().nextBytes(it) }
        dir.mkdirs()
        file.writeBytes(key)
        file.setReadable(false, false)
        file.setReadable(true, true)
        file.setWritable(false, false)
        file.setWritable(true, true)
        return key
    }

    companion object {
        const val FILE_NAME = "session.key"
        const val KEY_LEN = 32
    }
}

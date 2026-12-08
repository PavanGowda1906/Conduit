package com.conduit.companion

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.webkit.MimeTypeMap
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.FileProvider
import java.io.File
import java.util.Locale
import java.util.concurrent.atomic.AtomicInteger

/** What `CompanionSession` needs for the `handoff.read_shared/release_shared/open_url/open_file` RPCs. */
interface ShareBackend {
    fun readShared(shareId: Long, index: Int, offset: Long, length: Int): ByteArray
    fun releaseShared(shareId: Long)
    fun openUrl(url: String)
    fun openFile(vfsPath: String)

    object Unavailable : ShareBackend {
        private fun unavailable(): Nothing = throw VfsException(Rpc.STATUS_UNAVAILABLE, "share handoff unavailable")
        override fun readShared(shareId: Long, index: Int, offset: Long, length: Int): ByteArray = unavailable()
        override fun releaseShared(shareId: Long) = unavailable()
        override fun openUrl(url: String) = unavailable()
        override fun openFile(vfsPath: String) = unavailable()
    }
}

/** Process-wide staging area shared by the share sheet activity and the service's RPC backend. */
object ShareHandoff {
    @Volatile
    private var staging: ShareStaging? = null

    fun staging(context: Context): ShareStaging =
        staging ?: synchronized(this) {
            staging ?: ShareStaging(File(context.applicationContext.cacheDir, "handoff"), clock = android.os.SystemClock::elapsedRealtime).also { staging = it }
        }

    const val CHANNEL_ID = "conduit_handoff"

    fun ensureChannel(context: Context) {
        val nm = context.getSystemService(NotificationManager::class.java) ?: return
        if (nm.getNotificationChannel(CHANNEL_ID) != null) return
        nm.createNotificationChannel(
            NotificationChannel(CHANNEL_ID, context.getString(R.string.handoff_channel_name), NotificationManager.IMPORTANCE_HIGH),
        )
    }
}

/**
 * Mac -> phone "open" requests. Android 10+ blocks activities started from the background, so a
 * link or file from the Mac is surfaced as a heads-up notification; one tap opens it. Only
 * `http`/`https` URLs and files below `Download/Conduit/` are accepted.
 */
class AndroidShareBackend(
    context: Context,
    private val staging: ShareStaging,
    private val jail: PathJail,
) : ShareBackend {
    private val app = context.applicationContext
    private val ids = AtomicInteger(HANDOFF_NOTIFICATION_BASE)

    override fun readShared(shareId: Long, index: Int, offset: Long, length: Int): ByteArray =
        staging.read(shareId, index, offset, length)

    override fun releaseShared(shareId: Long) = staging.release(shareId)

    override fun openUrl(url: String) {
        if (!ShareCodec.isAllowedShareUrl(url)) throw VfsException(Rpc.STATUS_BAD_REQUEST, "url not allowed")
        val uri = Uri.parse(url)
        val open = Intent(Intent.ACTION_VIEW, uri).addCategory(Intent.CATEGORY_BROWSABLE)
        post(
            title = app.getString(R.string.handoff_link_title),
            text = uri.host.orEmpty(),
            open = open,
        )
    }

    override fun openFile(vfsPath: String) {
        if (!ShareCodec.isOpenFilePath(vfsPath)) throw VfsException(Rpc.STATUS_FORBIDDEN, "path not allowed")
        val file = jail.resolve(vfsPath)
        val folder = File(jail.root, "Download/Conduit").canonicalFile
        val canonical = file.canonicalFile
        if (!canonical.path.startsWith(folder.path + File.separator)) {
            throw VfsException(Rpc.STATUS_FORBIDDEN, "path not allowed")
        }
        if (!canonical.isFile) throw VfsException(Rpc.STATUS_NOT_FOUND, "no such file")
        val uri = try {
            FileProvider.getUriForFile(app, "${app.packageName}.share", canonical)
        } catch (_: IllegalArgumentException) {
            throw VfsException(Rpc.STATUS_FORBIDDEN, "path not shareable")
        }
        val ext = canonical.extension.lowercase(Locale.ROOT)
        val mime = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext) ?: "application/octet-stream"
        val open = Intent(Intent.ACTION_VIEW)
            .setDataAndType(uri, mime)
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        post(title = app.getString(R.string.handoff_file_title), text = canonical.name, open = open)
    }

    private fun post(title: String, text: String, open: Intent) {
        val nm = NotificationManagerCompat.from(app)
        if (!nm.areNotificationsEnabled()) {
            throw VfsException(Rpc.STATUS_UNAVAILABLE, "notifications are disabled for Conduit on the phone")
        }
        ShareHandoff.ensureChannel(app)
        val id = ids.updateAndGet { if (it >= HANDOFF_NOTIFICATION_BASE + 200) HANDOFF_NOTIFICATION_BASE else it + 1 }
        val tap = PendingIntent.getActivity(
            app, id, open.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val n = NotificationCompat.Builder(app, ShareHandoff.CHANNEL_ID)
            .setSmallIcon(android.R.drawable.stat_sys_download_done)
            .setContentTitle(title)
            .setContentText(text)
            .setContentIntent(tap)
            .setAutoCancel(true)
            .setCategory(NotificationCompat.CATEGORY_MESSAGE)
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setTimeoutAfter(HANDOFF_TIMEOUT_MS)
            .build()
        try {
            nm.notify(id, n)
        } catch (_: SecurityException) {
            throw VfsException(Rpc.STATUS_UNAVAILABLE, "notification permission revoked")
        }
    }

    private companion object {
        const val HANDOFF_NOTIFICATION_BASE = 1000
        const val HANDOFF_TIMEOUT_MS = 10L * 60 * 1000
    }
}

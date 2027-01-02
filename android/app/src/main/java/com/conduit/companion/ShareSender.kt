package com.conduit.companion

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.OpenableColumns
import android.widget.Toast
import androidx.annotation.StringRes
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import java.io.IOException
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference

/**
 * Sends picked or shared files to the computer and tells the user how it ended. Copies go into the app's private
 * staging area, are announced with `handoff.share`, and the computer pulls them over the encrypted tunnel
 * ([ShareRun]). Shared by the Share Sheet target and the in-app "Send files" picker. Nothing about the content is logged.
 */
object ShareSender {
    /**
     * Sends [uris] in the background and closes [screen]: a computer that fetches 200 photos takes minutes, and an
     * invisible screen would block the phone meanwhile. [allSent] is what to say when every file arrived.
     */
    fun sendAndClose(screen: Activity, uris: List<Uri>, @StringRes allSent: Int) {
        val app = screen.applicationContext
        val link = TunnelLink()
        val notice = ShareNotice(app, uris.size) { link.cancelled = true }
        val open = AtomicReference<Activity?>(screen)
        val close = Runnable { open.getAndSet(null)?.finish() }
        say(app, app.resources.getQuantityString(R.plurals.send_files_sending, uris.size, uris.size), Toast.LENGTH_SHORT)
        Thread({
            val own = ownAuthorities(app)
            // Checked before the first query touches a URI (see isAcceptedSource).
            val accepted = uris.filter { ShareIntakeGuard.isAcceptedSource(it.scheme, it.authority, own, app.packageName) }.toSet()
            accepted.forEach { uri -> rights.keep(uri) { app.grantUriPermission(app.packageName, uri, READ) } }
            // With notifications off, Android shows messages of an app only while a screen of it is open: that way at
            // least a short send can say how it ended.
            val mute = !NotificationManagerCompat.from(app).areNotificationsEnabled()
            main.postDelayed(close, if (mute) MUTE_STAY_MS else 0)
            try {
                val report = ShareRun(ShareHandoff.staging(app), link, onProgress = notice::show).send(uris.size) { i ->
                    uris[i].takeIf { it in accepted }?.let { open(app, it, i) }
                }
                if (link.cancelled) {
                    say(app, app.getString(R.string.share_cancelled, report.sent, report.chosen), Toast.LENGTH_SHORT)
                } else {
                    tell(app, report, allSent)
                }
            } catch (_: IOException) {
                say(app, app.getString(R.string.share_failed), Toast.LENGTH_SHORT)
            } catch (_: RuntimeException) {
                say(app, app.getString(R.string.share_failed), Toast.LENGTH_SHORT)
            } finally {
                notice.end()
                main.post(close)
                accepted.forEach { uri -> rights.drop(uri) { app.revokeUriPermission(app.packageName, uri, READ) } }
            }
        }, "conduit-share").apply {
            isDaemon = true
            start()
        }
    }

    /** The computer that was connected when the user chose the files, and only that one. */
    private class TunnelLink : ShareLink {
        private val token = SessionRegistry.shared.token()

        /** The user tapped "Cancel". */
        @Volatile var cancelled = false
        override val wanted get() = !cancelled && SessionRegistry.shared.token() == token
        override val connected get() = CompanionService.isClientConnected
        override fun announce(event: ShareEvent) = CompanionService.pushShare(event)
    }

    /**
     * The right to read a shared file belongs to the screen it was handed to: once the user leaves that by Home or
     * Back, files not opened yet are refused. So the app passes the right on to itself, where it lasts until it is
     * taken back (or the phone restarts).
     */
    private val rights = SharedHold<Uri>()
    private const val READ = Intent.FLAG_GRANT_READ_URI_PERMISSION

    /** Every authority Conduit's own package declares, so its providers are never a share source. */
    private fun ownAuthorities(context: Context): Set<String> = runCatching {
        val pm = context.packageManager
        val info = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            pm.getPackageInfo(context.packageName, PackageManager.PackageInfoFlags.of(PackageManager.GET_PROVIDERS.toLong()))
        } else {
            @Suppress("DEPRECATION")
            pm.getPackageInfo(context.packageName, PackageManager.GET_PROVIDERS)
        }
        ShareIntakeGuard.splitAuthorities(info.providers.orEmpty().map { it.authority })
    }.getOrDefault(emptySet())

    private fun open(context: Context, uri: Uri, ordinal: Int): ShareSource {
        val contentResolver = context.contentResolver
        var name: String? = null
        var declared = -1L
        runCatching {
            contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use { c ->
                if (c.moveToFirst()) {
                    name = c.getString(0)
                    if (!c.isNull(1)) declared = c.getLong(1)
                }
            }
        }
        val rawMime = runCatching { contentResolver.getType(uri) }.getOrNull().orEmpty()
        val mime = if (rawMime.isNotEmpty() && rawMime.length <= ShareCodec.MAX_MIME_LEN && rawMime.none { Character.isISOControl(it) }) {
            rawMime
        } else {
            "application/octet-stream"
        }
        return ShareSource(ShareIntentClassifier.sanitizeName(name, ordinal), mime, declared) { contentResolver.openInputStream(uri) }
    }

    /** The reasons to give, in the order of [ShareReport], each with its number of files. */
    internal fun reasons(report: ShareReport): List<Pair<Int, Int>> = listOf(
        R.plurals.share_left_unreadable to report.unreadable,
        R.plurals.share_left_too_large to report.tooLarge,
        R.plurals.share_left_no_space to report.noSpace,
        R.plurals.share_left_cut_off to report.cutOff,
        R.plurals.share_left_refused to report.refused,
    ).filter { it.second > 0 }

    private fun tell(app: Context, report: ShareReport, @StringRes allSent: Int) {
        if (report.sent == report.chosen) {
            say(app, app.getString(allSent), Toast.LENGTH_SHORT)
            return
        }
        val title = if (report.sent == 0) app.getString(R.string.share_failed)
        else app.getString(R.string.share_part_sent, report.sent, report.chosen)
        val why = reasons(report).map { (text, n) -> app.resources.getQuantityString(text, n, n) }
        // Somebody may delete the photos next, and a message that is gone after three seconds is easily missed.
        val notices = NotificationManagerCompat.from(app)
        if (!notices.areNotificationsEnabled()) {
            say(app, title, Toast.LENGTH_LONG)
            return
        }
        ShareHandoff.ensureChannel(app)
        val n = NotificationCompat.Builder(app, ShareHandoff.CHANNEL_ID)
            .setSmallIcon(android.R.drawable.stat_notify_error)
            .setContentTitle(title)
            .setContentText(why.joinToString(" "))
            .setStyle(NotificationCompat.BigTextStyle().bigText(why.joinToString("\n")))
            .setCategory(NotificationCompat.CATEGORY_ERROR)
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .build()
        try {
            notices.notify(NOTICE_TAG, noticeIds.incrementAndGet(), n)
        } catch (_: SecurityException) {
            // Taken back a moment ago.
        }
    }

    private fun say(app: Context, text: String, length: Int) {
        main.post { Toast.makeText(app, text, length).show() }
    }

    private val main by lazy { Handler(Looper.getMainLooper()) }
    private val noticeIds = AtomicInteger()
    private const val MUTE_STAY_MS = 10_000L
    private const val NOTICE_TAG = "share-result"
}

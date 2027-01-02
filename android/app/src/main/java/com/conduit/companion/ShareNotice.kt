package com.conduit.companion

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.Handler
import android.os.Looper
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import java.util.concurrent.atomic.AtomicInteger

/**
 * The quiet notification of a send that takes a while: how far it is, that it waits for the computer, and "Cancel".
 * A send that is over in a moment never shows it. [show] and [end] may be called from any thread.
 */
class ShareNotice(private val app: Context, private val chosen: Int, private val onCancel: () -> Unit) {
    private val main = Handler(Looper.getMainLooper())
    private val id = ids.incrementAndGet()
    private val action = "${app.packageName}.CANCEL_SHARE.$id"
    private val firstShow = Runnable { visible = true; post() }

    // Only touched on the main thread.
    private var progress = ShareProgress(0, false)
    private var visible = false
    private var over = false
    private val cancelled = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            close()
            onCancel()
        }
    }

    init {
        main.post {
            if (over) return@post
            ContextCompat.registerReceiver(app, cancelled, IntentFilter(action), ContextCompat.RECEIVER_NOT_EXPORTED)
            main.postDelayed(firstShow, SHOW_AFTER_MS)
        }
    }

    fun show(now: ShareProgress) {
        main.post {
            if (over || now == progress) return@post
            progress = now
            if (visible) post()
        }
    }

    fun end() {
        main.post(::close)
    }

    private fun close() {
        if (over) return
        over = true
        main.removeCallbacks(firstShow)
        runCatching { app.unregisterReceiver(cancelled) }
        NotificationManagerCompat.from(app).cancel(TAG, id)
    }

    private fun post() {
        ShareHandoff.ensureChannel(app)
        val stop = PendingIntent.getBroadcast(
            app, id, Intent(action).setPackage(app.packageName), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val b = NotificationCompat.Builder(app, ShareHandoff.CHANNEL_ID)
            .setSmallIcon(android.R.drawable.stat_sys_upload)
            .setContentTitle(app.resources.getQuantityString(R.plurals.send_files_sending, chosen, chosen))
            .setCategory(NotificationCompat.CATEGORY_PROGRESS)
            .setSilent(true)
            .setOngoing(true)
            .addAction(0, app.getString(R.string.share_cancel), stop)
        when (lineOf(progress, chosen)) {
            Line.Waiting -> b.setContentText(app.getString(R.string.share_waiting)).setProgress(chosen, progress.sent, false)
            Line.Count -> b.setContentText(app.getString(R.string.share_part_sent, progress.sent, chosen)).setProgress(chosen, progress.sent, false)
            Line.Busy -> b.setProgress(0, 0, true)
        }
        try {
            NotificationManagerCompat.from(app).notify(TAG, id, b.build())
        } catch (_: SecurityException) {
            // Notifications are off.
        }
    }

    internal enum class Line { Waiting, Count, Busy }

    companion object {
        /** One file has no steps to count. */
        internal fun lineOf(p: ShareProgress, chosen: Int): Line = when {
            p.waiting -> Line.Waiting
            chosen > 1 -> Line.Count
            else -> Line.Busy
        }

        /** Takes away what a send left behind whose process was ended. */
        fun clearLeftovers(context: Context) {
            val notices = NotificationManagerCompat.from(context)
            runCatching { notices.activeNotifications.filter { it.tag == TAG }.forEach { notices.cancel(it.tag, it.id) } }
        }

        private val ids = AtomicInteger()
        private const val SHOW_AFTER_MS = 2_000L
        private const val TAG = "share-progress"
    }
}

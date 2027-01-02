package com.conduit.companion

import android.app.ActivityManager
import android.app.ActivityOptions
import android.app.Notification
import android.app.PendingIntent
import android.app.Person
import android.app.RemoteInput
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.os.Build
import android.os.Bundle
import android.os.SystemClock
import android.service.notification.NotificationListenerService
import android.service.notification.NotificationListenerService.Ranking
import android.service.notification.StatusBarNotification
import android.telecom.TelecomManager
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.os.BundleCompat
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/**
 * Relays phone notifications to the Mac as live `PUSH` frames (no polling) and serves the
 * notification RPCs. Content is held only in memory and never logged.
 */
class NotificationRelayService : NotificationListenerService() {
    /** Keys currently relayed, so a re-post is reported as `notif.updated` rather than `notif.added`. */
    private val activeKeys: MutableSet<String> = ConcurrentHashMap.newKeySet()
    private val labels = ConcurrentHashMap<String, String>()

    override fun onListenerConnected() {
        activeKeys.clear()
        runCatching { activeNotifications }.getOrNull()?.forEach { if (it != null && relayable(it)) activeKeys += it.key }
        instance = this
        bound = true
        dispatch(NotificationEvent.ListenerState(true))
        // Android binds this listener again by itself after it ended the app (swiped away, memory
        // pressure), which makes it the one reliable moment to bring the connection back too.
        CompanionService.revive(this)
    }

    override fun onListenerDisconnected() {
        bound = false
        if (instance === this) instance = null
        activeKeys.clear()
        dispatch(NotificationEvent.ListenerState(false))
    }

    override fun onDestroy() {
        bound = false
        if (instance === this) instance = null
        super.onDestroy()
    }

    override fun onNotificationPosted(sbn: StatusBarNotification?) {
        sbn ?: return
        if (!relayable(sbn)) {
            // e.g. a row that turned into a group summary
            if (activeKeys.remove(sbn.key)) dispatch(NotificationEvent.Removed(ref(sbn)))
            return
        }
        val record = NotificationFilter.guarded { toRecord(sbn) } ?: return
        if (record.isCall && record.title.isNotBlank()) callAlert.phoneSaid()
        val isNew = activeKeys.add(sbn.key)
        dispatch(if (isNew) NotificationEvent.Added(record) else NotificationEvent.Updated(record))
    }

    override fun onNotificationRemoved(sbn: StatusBarNotification?) {
        sbn ?: return
        if (activeKeys.remove(sbn.key)) dispatch(NotificationEvent.Removed(ref(sbn)))
    }

    private fun relayable(sbn: StatusBarNotification) = NotificationFilter.shouldRelay(
        sbn.key, sbn.packageName, sbn.notification.flags, packageName,
    )

    private fun ref(sbn: StatusBarNotification) = NotificationRef(sbn.key, sbn.packageName, sbn.id, sbn.tag)

    private fun toRecord(sbn: StatusBarNotification): NotificationRecord {
        val n = sbn.notification
        val extras = n.extras
        // A call alert in Android 12's own look shows this person in place of its title.
        val caller = BundleCompat.getParcelable(extras, NotificationCompat.EXTRA_CALL_PERSON, Person::class.java)?.name
        val title = caller?.takeIf { it.isNotBlank() }
            ?: extras.getCharSequence(Notification.EXTRA_TITLE_BIG) ?: extras.getCharSequence(Notification.EXTRA_TITLE)
        val text = extras.getCharSequence(Notification.EXTRA_BIG_TEXT) ?: extras.getCharSequence(Notification.EXTRA_TEXT)
        val actions = n.actions.orEmpty().take(NotificationCodec.MAX_ACTIONS).mapIndexed { i, a ->
            NotificationAction(i, a.title?.toString().orEmpty(), a.remoteInputs?.any { it.allowFreeFormInput } == true)
        }
        val isMedia = NotificationFilter.isMediaStyle(
            extras.getString(Notification.EXTRA_TEMPLATE),
            extras.containsKey(Notification.EXTRA_MEDIA_SESSION),
        )
        val isCall = n.category == NotificationFilter.CATEGORY_CALL && NotificationFilter.isPhoneCall(
            n.category, NotificationFilter.isOngoing(n.flags), n.fullScreenIntent != null, isPhoneApp(sbn),
        )
        val clock = clock(sbn, isMedia || isCall)
        return NotificationCodec.record(
            key = sbn.key,
            packageName = sbn.packageName,
            appLabel = label(sbn),
            id = sbn.id,
            tag = sbn.tag,
            postTimeMs = sbn.postTime,
            isOngoing = NotificationFilter.isOngoing(n.flags),
            isSensitive = NotificationFilter.isSensitive(n.visibility, n.publicVersion != null),
            title = title?.toString().orEmpty(),
            text = text?.toString() ?: clock?.words.orEmpty(),
            actions = actions,
            isMedia = isMedia,
            isSilent = isSilent(sbn),
            isAlerting = NotificationFilter.isAlerting(n.flags),
            isCall = isCall,
            live = live(n, isMedia, isCall, clock),
        )
    }

    private fun live(n: Notification, isMedia: Boolean, isCall: Boolean, clock: AlertClock?): LiveRow? {
        val extras = n.extras
        return LiveRow.of(
            n.flags, n.category, isMedia, isCall,
            progress = extras.getInt(Notification.EXTRA_PROGRESS), max = extras.getInt(Notification.EXTRA_PROGRESS_MAX),
            isIndeterminate = extras.getBoolean(Notification.EXTRA_PROGRESS_INDETERMINATE),
            showsClock = clock?.atMs != null || extras.getBoolean(Notification.EXTRA_SHOW_CHRONOMETER),
            countsDown = clock?.countsDown ?: extras.getBoolean(Notification.EXTRA_CHRONOMETER_COUNT_DOWN), whenMs = clock?.atMs ?: n.`when`,
            short = extras.getCharSequence(EXTRA_SHORT_CRITICAL_TEXT)?.toString() ?: clock?.stoppedMs?.let(LiveRow::duration).orEmpty(),
            isPaused = clock?.stoppedMs != null,
        )
    }

    /** A clock the alert's own fields don't tell of. */
    private fun clock(sbn: StatusBarNotification, hasOwnCard: Boolean): AlertClock? {
        val n = sbn.notification
        metricClock(n.extras)?.let { return it }
        val tellsItself = n.extras.getBoolean(Notification.EXTRA_SHOW_CHRONOMETER) || n.extras.getInt(Notification.EXTRA_PROGRESS_MAX) > 0
        if (hasOwnCard || tellsItself || !NotificationFilter.isOngoing(n.flags)) return null
        return NotificationFilter.guarded { DrawnClock.of(this, sbn.packageName, n, sbn.postTime) }
    }

    /**
     * Android 17 has alerts of up to three numbers, and a timer may be the first of them. Its keys are not documented (read
     * off a simulated phone): where they are missing the line simply has no clock.
     */
    private fun metricClock(extras: Bundle): AlertClock? {
        val metrics = BundleCompat.getParcelableArrayList(extras, "android.metrics", Bundle::class.java) ?: return null
        val value = metrics.getOrNull(extras.getInt("android.metrics.criticalIndex").coerceAtLeast(0))?.getBundle("value") ?: return null
        fun ms(key: String) = value.getLong(key).takeIf { value.containsKey(key) }
        val at = ms("zeroTime") ?: ms("zeroElapsedRealtime")?.let { it - SystemClock.elapsedRealtime() + System.currentTimeMillis() }
        val stopped = ms("pausedDuration")
        return if (at == null && stopped == null) null else AlertClock(at, stopped, value.getBoolean("countDown"))
    }

    /** The app the user makes calls with, or one that came with the phone: many makers draw calls in an app of its own. */
    private fun isPhoneApp(sbn: StatusBarNotification): Boolean {
        val dialer = runCatching { getSystemService(TelecomManager::class.java)?.defaultDialerPackage }.getOrNull()
        if (sbn.packageName == dialer) return true
        val flags = appInfo(sbn)?.flags ?: return false
        return flags and (ApplicationInfo.FLAG_SYSTEM or ApplicationInfo.FLAG_UPDATED_SYSTEM_APP) != 0
    }

    /** The builder embeds the poster's ApplicationInfo, which works without package visibility. */
    private fun appInfo(sbn: StatusBarNotification): ApplicationInfo? =
        BundleCompat.getParcelable(sbn.notification.extras, EXTRA_APP_INFO, ApplicationInfo::class.java)
            ?: runCatching { packageManager.getApplicationInfo(sbn.packageName, 0) }.getOrNull()

    /**
     * The system refreshes the ranking map before every `onNotificationPosted` and before
     * `getActiveNotifications` returns, so `currentRanking` matches the row being encoded.
     */
    private fun isSilent(sbn: StatusBarNotification): Boolean {
        val ranking = Ranking()
        val known = runCatching { currentRanking?.getRanking(sbn.key, ranking) == true }.getOrDefault(false)
        val n = sbn.notification
        return NotificationFilter.isSilent(
            importance = if (known) ranking.importance else NotificationFilter.IMPORTANCE_UNSPECIFIED,
            category = n.category,
            template = n.extras.getString(Notification.EXTRA_TEMPLATE),
            // Android 12 on. On 11 a conversation is a MessagingStyle row, which is never silent either.
            isConversation = known && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && ranking.isConversation,
        )
    }

    private fun label(sbn: StatusBarNotification): String = labels.getOrPut(sbn.packageName) {
        appInfo(sbn)?.let { runCatching { packageManager.getApplicationLabel(it).toString() }.getOrNull() } ?: sbn.packageName
    }

    private fun find(key: String): StatusBarNotification? =
        runCatching { getActiveNotifications(arrayOf(key)) }.getOrNull()?.firstOrNull { it != null && it.key == key }

    internal fun snapshot(): NotificationSnapshot {
        val all = try {
            activeNotifications.orEmpty()
        } catch (_: SecurityException) {
            return NotificationSnapshot(false, emptyList())
        }
        val records = all.filter { it != null && relayable(it) }
            .sortedByDescending { it.postTime }
            .take(NotificationCodec.MAX_LIST_LEN)
            .mapNotNull { NotificationFilter.guarded { toRecord(it) } }
        return NotificationSnapshot(bound, listOfNotNull(callAlert.current) + records.take(NotificationCodec.MAX_LIST_LEN - 1))
    }

    internal fun reply(key: String, text: String): Int {
        val sbn = find(key) ?: return Rpc.STATUS_NOT_FOUND
        val action = sbn.notification.actions?.firstOrNull { a -> a.remoteInputs?.any { it.allowFreeFormInput } == true }
            ?: return Rpc.STATUS_CONFLICT
        val inputs = action.remoteInputs ?: return Rpc.STATUS_CONFLICT
        val results = Bundle().apply {
            inputs.filter { it.allowFreeFormInput }.forEach { putCharSequence(it.resultKey, text) }
        }
        val fill = Intent().addFlags(Intent.FLAG_RECEIVER_FOREGROUND)
        RemoteInput.addResultsToIntent(inputs, fill, results)
        RemoteInput.setResultsSource(fill, RemoteInput.SOURCE_FREE_FORM_INPUT)
        return send(action.actionIntent, fill)
    }

    internal fun action(key: String, index: Int): Int {
        val sbn = find(key) ?: return Rpc.STATUS_NOT_FOUND
        val action = sbn.notification.actions?.getOrNull(index) ?: return Rpc.STATUS_NOT_FOUND
        // Free-form actions need text; they go through notif.reply.
        if (action.remoteInputs?.any { it.allowFreeFormInput } == true) return Rpc.STATUS_CONFLICT
        return send(action.actionIntent, null)
    }

    /**
     * A tap on the notification: fires its content intent and, like the shade, clears auto-cancel ones. Where Android
     * would drop it without a word the answer is "conflict", and the computer opens the app over adb instead.
     */
    internal fun open(key: String): Int {
        if (key == CallAlert.KEY) return showCall()
        val sbn = find(key) ?: return Rpc.STATUS_NOT_FOUND
        val me = ActivityManager.RunningAppProcessInfo().also(ActivityManager::getMyMemoryState)
        val inFront = me.importance <= ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND
        if (!mayOpenApps(Build.VERSION.SDK_INT, ConduitInputAccessibilityService.instance != null, inFront)) return Rpc.STATUS_CONFLICT
        val status = send(sbn.notification.contentIntent, null)
        if (status == Rpc.STATUS_OK && sbn.notification.flags and Notification.FLAG_AUTO_CANCEL != 0 && sbn.isClearable) {
            cancelNotification(key)
        }
        return status
    }

    /** The phone's own call screen. Android brings it to the front itself. */
    private fun showCall(): Int = runCatching {
        getSystemService(TelecomManager::class.java).showInCallScreen(false)
        Rpc.STATUS_OK
    }.getOrDefault(Rpc.STATUS_CONFLICT)

    /** The sender's picture of a chat, else the large icon the app gave it. */
    internal fun picture(key: String): ByteArray? {
        val n = find(key)?.notification ?: return null
        val drawable = runCatching {
            val chat = NotificationCompat.MessagingStyle.extractMessagingStyleFromNotification(n)
            // In a group the large icon is the group's.
            chat?.messages?.lastOrNull()?.person?.icon?.loadDrawable(this) ?: n.getLargeIcon()?.loadDrawable(this)
        }.getOrNull() ?: return null
        return AlertPicture.png(drawable)
    }

    internal fun dismiss(key: String): Int {
        val sbn = find(key) ?: return Rpc.STATUS_NOT_FOUND
        if (!sbn.isClearable) return Rpc.STATUS_CONFLICT
        cancelNotification(key)
        return Rpc.STATUS_OK
    }

    internal fun clearAll(): Int {
        cancelAllNotifications()
        return Rpc.STATUS_OK
    }

    private fun send(pi: PendingIntent?, fill: Intent?): Int {
        pi ?: return Rpc.STATUS_CONFLICT
        val options = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            ActivityOptions.makeBasic()
                .setPendingIntentBackgroundActivityStartMode(ActivityOptions.MODE_BACKGROUND_ACTIVITY_START_ALLOWED)
                .toBundle()
        } else {
            null
        }
        return try {
            pi.send(this, 0, fill, null, null, null, options)
            Rpc.STATUS_OK
        } catch (_: PendingIntent.CanceledException) {
            Rpc.STATUS_GONE
        }
    }

    companion object {
        private const val EXTRA_APP_INFO = "android.appInfo"
        /** Android 16's words for the status bar. */
        private const val EXTRA_SHORT_CRITICAL_TEXT = "android.shortCriticalText"

        /** From Android 10 only an app in front, or one whose accessibility service runs, brings another to the front. */
        internal fun mayOpenApps(sdk: Int, inputService: Boolean, inFront: Boolean): Boolean =
            sdk < Build.VERSION_CODES.Q || inputService || inFront

        @Volatile
        private var instance: NotificationRelayService? = null

        /** True between `onListenerConnected` and `onListenerDisconnected`. */
        @Volatile
        var bound = false
            private set(value) {
                val changed = field != value
                field = value
                if (changed) CompanionLiveState.changed()
            }

        /** Ordered, off the main thread (socket writes are not allowed there). */
        private val pushExecutor = Executors.newSingleThreadScheduledExecutor { r ->
            Thread(r, "conduit-notif-push").apply { isDaemon = true }
        }

        /** Task 14: `Updated` pushes are throttled per key; touched only on [pushExecutor]. */
        private val coalescer = NotificationCoalescer(
            clock = { SystemClock.elapsedRealtime() },
            schedule = { delayMs, task -> pushExecutor.schedule(task, delayMs, TimeUnit.MILLISECONDS) },
            sink = { CompanionService.pushNotification(it) },
        )

        private fun dispatch(event: NotificationEvent) {
            pushExecutor.execute { coalescer.submit(event) }
        }

        /** Stands in for the phone's own call alert where the phone keeps that to itself. */
        internal val callAlert = CallAlert(
            send = { if (bound) dispatch(it) },
            // Without Notification access no alert can come, which says nothing about the phone.
            learn = { said -> instance?.takeIf { bound }?.let { CallAwarenessPrefs(it).alertSaysIt = said } },
        )

        fun isGranted(context: Context): Boolean =
            NotificationManagerCompat.getEnabledListenerPackages(context).contains(context.packageName)

        /** Granted but not bound happens after process restarts; ask the system to bind again. */
        fun requestRebindIfNeeded(context: Context) {
            if (!bound && isGranted(context)) {
                runCatching { requestRebind(ComponentName(context, NotificationRelayService::class.java)) }
            }
        }

        fun backend(context: Context): NotificationBackend = RelayBackend(context.applicationContext)
    }

    private class RelayBackend(private val context: Context) : NotificationBackend {
        private fun svc(): NotificationRelayService? = instance?.takeIf { bound }

        override fun snapshot() = svc()?.snapshot() ?: NotificationSnapshot(false, emptyList())
        override fun reply(key: String, text: String) = svc()?.reply(key, text) ?: Rpc.STATUS_UNAVAILABLE
        override fun action(key: String, index: Int) = svc()?.action(key, index) ?: Rpc.STATUS_UNAVAILABLE
        override fun dismiss(key: String) = svc()?.dismiss(key) ?: Rpc.STATUS_UNAVAILABLE
        override fun open(key: String) = svc()?.open(key) ?: Rpc.STATUS_UNAVAILABLE
        override fun picture(key: String) = svc()?.picture(key)
        override fun clearAll() = svc()?.clearAll() ?: Rpc.STATUS_UNAVAILABLE

        override fun permissions() = PermissionsState(
            notificationListenerGranted = isGranted(context),
            notificationListenerBound = bound,
            postNotificationsGranted = NotificationManagerCompat.from(context).areNotificationsEnabled(),
            allFilesAccess = AndroidVfsBackend.hasAllFilesAccess(context),
        )
    }
}

package com.conduit.companion

import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.charset.StandardCharsets

/*
 * Pure-JVM notification model and wire codec, byte-compatible with Rust `conduit-protocol::notif`.
 * `toString()` of every content-carrying type is redacted so titles, bodies and codes never
 * reach logcat by accident.
 */

data class NotificationAction(val index: Int, val title: String, val hasReply: Boolean) {
    override fun toString() = "NotificationAction(index=$index, hasReply=$hasReply)"
}

data class NotificationRecord(
    val key: String,
    val packageName: String,
    val appLabel: String,
    val id: Int,
    val tag: String?,
    val postTimeMs: Long,
    val isOngoing: Boolean,
    val isSensitive: Boolean,
    val title: String,
    val text: String,
    val actions: List<NotificationAction>,
    /** A `MediaStyle` transport row; the Mac shows Now Playing from `MediaState` instead. */
    val isMedia: Boolean = false,
    /** Filed as silent by the phone ([NotificationFilter.isSilent]): never toasts on the Mac. */
    val isSilent: Boolean = false,
    /**
     * The post was allowed to alert (not `FLAG_ONLY_ALERT_ONCE`), so an identical re-post is a new
     * message the Mac should toast. Sent in a flags bit that older Macs ignore.
     */
    val isAlerting: Boolean = false,
) {
    val ref: NotificationRef get() = NotificationRef(key, packageName, id, tag)

    override fun toString() =
        "NotificationRecord(package=$packageName, id=$id, ongoing=$isOngoing, sensitive=$isSensitive, silent=$isSilent, actions=${actions.size})"
}

data class NotificationRef(val key: String, val packageName: String, val id: Int, val tag: String?)

data class NotificationSnapshot(val listenerBound: Boolean, val records: List<NotificationRecord>)

data class PermissionsState(
    val notificationListenerGranted: Boolean,
    val notificationListenerBound: Boolean,
    val postNotificationsGranted: Boolean,
    val allFilesAccess: Boolean,
)

sealed class NotificationEvent(val topic: String) {
    class Added(val record: NotificationRecord) : NotificationEvent(NotificationCodec.TOPIC_ADDED)
    class Updated(val record: NotificationRecord) : NotificationEvent(NotificationCodec.TOPIC_UPDATED)
    class Removed(val ref: NotificationRef) : NotificationEvent(NotificationCodec.TOPIC_REMOVED)
    class ListenerState(val bound: Boolean) : NotificationEvent(NotificationCodec.TOPIC_LISTENER)
}

/** What the phone side can do with notifications. Every call returns an `Rpc.STATUS_*` code. */
interface NotificationBackend {
    fun snapshot(): NotificationSnapshot
    fun reply(key: String, text: String): Int
    fun action(key: String, index: Int): Int
    fun dismiss(key: String): Int
    fun clearAll(): Int
    fun permissions(): PermissionsState

    /** No listener available (e.g. in tests or before the service is wired). */
    object Unavailable : NotificationBackend {
        override fun snapshot() = NotificationSnapshot(false, emptyList())
        override fun reply(key: String, text: String) = Rpc.STATUS_UNAVAILABLE
        override fun action(key: String, index: Int) = Rpc.STATUS_UNAVAILABLE
        override fun dismiss(key: String) = Rpc.STATUS_UNAVAILABLE
        override fun clearAll() = Rpc.STATUS_UNAVAILABLE
        override fun permissions() = PermissionsState(false, false, false, false)
    }
}

/** Which notifications are relayed to the Mac, and which count as sensitive. */
object NotificationFilter {
    const val FLAG_ONGOING_EVENT = 0x00000002
    const val FLAG_FOREGROUND_SERVICE = 0x00000040
    const val FLAG_GROUP_SUMMARY = 0x00000200
    const val FLAG_ONLY_ALERT_ONCE = 0x00000008
    const val IMPORTANCE_UNSPECIFIED = -1000
    const val IMPORTANCE_LOW = 2
    const val CATEGORY_MESSAGE = "msg"
    const val CATEGORY_CALL = "call"
    const val VISIBILITY_PRIVATE = 0
    const val VISIBILITY_SECRET = -1

    /**
     * Drops group summaries (their children are relayed individually) and Conduit's own
     * ongoing service row. Keys too long for the wire are dropped rather than truncated, since a
     * truncated key could never be acted on.
     */
    fun shouldRelay(key: String, packageName: String, id: Int, flags: Int, ownPackage: String, ownServiceId: Int): Boolean {
        if (flags and FLAG_GROUP_SUMMARY != 0) return false
        if (packageName == ownPackage && (id == ownServiceId || flags and FLAG_ONGOING_EVENT != 0)) return false
        if (key.isEmpty() || Utf8.length(key) > NotificationCodec.MAX_KEY_LEN) return false
        if (packageName.isEmpty() || Utf8.length(packageName) > NotificationCodec.MAX_PACKAGE_LEN) return false
        return true
    }

    /**
     * Rows the Mac lists as "Ongoing" and never toasts: `FLAG_ONGOING_EVENT`, and foreground-service
     * rows, which stay in the shade like ongoing ones even when an app leaves `ONGOING_EVENT` off
     * (WhatsApp's `0x60` service row on the V2437).
     */
    /** Whether a post may alert again; updates marked alert-once (progress, edits) may not. */
    fun isAlerting(flags: Int): Boolean = flags and FLAG_ONLY_ALERT_ONCE == 0

    /**
     * Runs one extraction from another app's notification. Its extras are unparcelled lazily and a
     * poster can plant a Parcelable class we cannot load (`BadParcelableException`): skip that row
     * instead of crashing the listener on the main thread (audit F-28).
     */
    inline fun <T> guarded(block: () -> T): T? = try {
        block()
    } catch (_: RuntimeException) {
        null
    }

    fun isOngoing(flags: Int): Boolean = flags and (FLAG_ONGOING_EVENT or FLAG_FOREGROUND_SERVICE) != 0

    /**
     * Rows the phone files as silent: ranking importance LOW (2) or below, as in Android's "Silent"
     * shade section. Conversations are never silent: a chat row's importance can drop to LOW after
     * posting (seen on the V2437 for WhatsApp), and the Mac must still alert for messages.
     * [importance] is [IMPORTANCE_UNSPECIFIED] when the ranking is unknown, which is not silent.
     */
    fun isSilent(importance: Int, category: String?, template: String?, isConversation: Boolean): Boolean {
        if (importance == IMPORTANCE_UNSPECIFIED || importance > IMPORTANCE_LOW) return false
        if (isConversation || category == CATEGORY_MESSAGE || category == CATEGORY_CALL) return false
        if (template?.endsWith("MessagingStyle") == true) return false
        return true
    }

    /** `Notification.MediaStyle` rows (template extra) or any row bound to a media session token. */
    fun isMediaStyle(template: String?, hasMediaSession: Boolean): Boolean =
        hasMediaSession || template?.endsWith("MediaStyle") == true

    /**
     * Only `VISIBILITY_SECRET` rows are sensitive. `VISIBILITY_PRIVATE` with a public version only
     * controls what the phone's lock screen shows; messaging apps (e.g. WhatsApp) post every chat that
     * way, so treating it as sensitive hid all of their messages from the paired Mac.
     * [hasPublicVersion] is kept so callers state what they know; it no longer affects the result.
     */
    @Suppress("UNUSED_PARAMETER")
    fun isSensitive(visibility: Int, hasPublicVersion: Boolean): Boolean = visibility == VISIBILITY_SECRET
}

object Utf8 {
    fun length(s: String): Int = s.toByteArray(StandardCharsets.UTF_8).size

    /** Truncates to at most [maxBytes] UTF-8 bytes without splitting a code point. */
    fun truncate(s: String, maxBytes: Int): String {
        val bytes = s.toByteArray(StandardCharsets.UTF_8)
        if (bytes.size <= maxBytes) return s
        var end = maxBytes
        while (end > 0 && (bytes[end].toInt() and 0xC0) == 0x80) end--
        return String(bytes, 0, end, StandardCharsets.UTF_8)
    }
}

object NotificationCodec {
    const val METHOD_LIST = "notif.list"
    const val METHOD_REPLY = "notif.reply"
    const val METHOD_ACTION = "notif.action"
    const val METHOD_DISMISS = "notif.dismiss"
    const val METHOD_CLEAR = "notif.clear"
    const val METHOD_PERMISSIONS = "sys.permissions"

    const val TOPIC_ADDED = "notif.added"
    const val TOPIC_UPDATED = "notif.updated"
    const val TOPIC_REMOVED = "notif.removed"
    const val TOPIC_LISTENER = "notif.listener"

    const val MAX_KEY_LEN = 1024
    const val MAX_PACKAGE_LEN = 255
    const val MAX_LABEL_LEN = 256
    const val MAX_TAG_LEN = 1024
    const val MAX_TITLE_LEN = 1024
    const val MAX_BODY_LEN = 4096
    const val MAX_ACTION_TITLE_LEN = 256
    const val MAX_REPLY_LEN = 4096
    const val MAX_ACTIONS = 16
    const val MAX_LIST_LEN = 256

    private const val FLAG_ONGOING = 0x01
    private const val FLAG_SENSITIVE = 0x02
    private const val FLAG_MEDIA = 0x04
    private const val FLAG_SILENT = 0x08
    /** Shared with `conduit-protocol` (`notif::FLAG_ALERTING`). Old Macs ignore unknown bits. */
    internal const val FLAG_ALERTING = 0x10

    /** Builds a record with every free-text field clamped to its wire limit. */
    fun record(
        key: String, packageName: String, appLabel: String, id: Int, tag: String?, postTimeMs: Long,
        isOngoing: Boolean, isSensitive: Boolean, title: String, text: String, actions: List<NotificationAction>,
        isMedia: Boolean = false, isSilent: Boolean = false, isAlerting: Boolean = false,
    ) = NotificationRecord(
        key = key,
        packageName = packageName,
        appLabel = Utf8.truncate(appLabel, MAX_LABEL_LEN),
        id = id,
        tag = tag?.let { Utf8.truncate(it, MAX_TAG_LEN) },
        postTimeMs = postTimeMs,
        isOngoing = isOngoing,
        isSensitive = isSensitive,
        title = Utf8.truncate(title, MAX_TITLE_LEN),
        text = Utf8.truncate(text, MAX_BODY_LEN),
        actions = actions.take(MAX_ACTIONS).map { it.copy(title = Utf8.truncate(it.title, MAX_ACTION_TITLE_LEN)) },
        isMedia = isMedia,
        isSilent = isSilent,
        isAlerting = isAlerting,
    )

    fun encodeEvent(ev: NotificationEvent): ByteArray = when (ev) {
        is NotificationEvent.Added -> encodeRecord(ev.record)
        is NotificationEvent.Updated -> encodeRecord(ev.record)
        is NotificationEvent.Removed -> encodeRef(ev.ref)
        is NotificationEvent.ListenerState -> byteArrayOf(if (ev.bound) 1 else 0)
    }

    fun encodeRecord(r: NotificationRecord): ByteArray = Writer().also { it.record(r) }.bytes()

    fun encodeRef(r: NotificationRef): ByteArray = Writer().apply {
        string(r.key, MAX_KEY_LEN)
        string(r.packageName, MAX_PACKAGE_LEN)
        i32(r.id)
        optString(r.tag, MAX_TAG_LEN)
    }.bytes()

    fun encodeSnapshot(s: NotificationSnapshot): ByteArray {
        val records = s.records.take(MAX_LIST_LEN)
        return Writer().apply {
            bool(s.listenerBound)
            u16(records.size)
            records.forEach { record(it) }
        }.bytes()
    }

    fun encodePermissions(p: PermissionsState): ByteArray = byteArrayOf(
        if (p.notificationListenerGranted) 1 else 0,
        if (p.notificationListenerBound) 1 else 0,
        if (p.postNotificationsGranted) 1 else 0,
        if (p.allFilesAccess) 1 else 0,
    )

    fun decodeKeyRequest(body: ByteArray): String = Reader(body).run {
        val key = key()
        finish()
        key
    }

    fun decodeReplyRequest(body: ByteArray): Pair<String, String> = Reader(body).run {
        val key = key()
        val text = string(MAX_REPLY_LEN)
        finish()
        if (text.isBlank()) throw ProtocolException("empty reply")
        key to text
    }

    fun decodeActionRequest(body: ByteArray): Pair<String, Int> = Reader(body).run {
        val key = key()
        val index = u8()
        finish()
        key to index
    }

    private class Writer {
        private val out = ByteArrayOutputStream()
        fun bytes(): ByteArray = out.toByteArray()
        fun u8(v: Int) = out.write(v and 0xFF)
        fun bool(v: Boolean) = u8(if (v) 1 else 0)
        fun u16(v: Int) {
            u8(v)
            u8(v ushr 8)
        }
        fun i32(v: Int) = out.write(ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(v).array())
        fun i64(v: Long) = out.write(ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN).putLong(v).array())

        /** Identity fields (key/package) must fit; free text is clamped at a code-point boundary. */
        fun string(s: String, max: Int, clamp: Boolean = false) {
            val b = (if (clamp) Utf8.truncate(s, max) else s).toByteArray(StandardCharsets.UTF_8)
            if (b.size > max) throw ProtocolException("string too long")
            u16(b.size)
            out.write(b)
        }

        fun optString(s: String?, max: Int) {
            bool(s != null)
            if (s != null) string(s, max, clamp = true)
        }

        fun record(r: NotificationRecord) {
            string(r.key, MAX_KEY_LEN)
            string(r.packageName, MAX_PACKAGE_LEN)
            string(r.appLabel, MAX_LABEL_LEN, clamp = true)
            i32(r.id)
            optString(r.tag, MAX_TAG_LEN)
            i64(r.postTimeMs)
            u8(
                (if (r.isOngoing) FLAG_ONGOING else 0) or (if (r.isSensitive) FLAG_SENSITIVE else 0) or
                    (if (r.isMedia) FLAG_MEDIA else 0) or (if (r.isSilent) FLAG_SILENT else 0) or
                    (if (r.isAlerting) FLAG_ALERTING else 0),
            )
            string(r.title, MAX_TITLE_LEN, clamp = true)
            string(r.text, MAX_BODY_LEN, clamp = true)
            val actions = r.actions.take(MAX_ACTIONS)
            u8(actions.size)
            for (a in actions) {
                u8(a.index)
                string(a.title, MAX_ACTION_TITLE_LEN, clamp = true)
                bool(a.hasReply)
            }
        }
    }

    private class Reader(body: ByteArray) {
        private val buf = ByteBuffer.wrap(body).order(ByteOrder.LITTLE_ENDIAN)

        fun u8(): Int {
            if (buf.remaining() < 1) throw ProtocolException("truncated")
            return buf.get().toInt() and 0xFF
        }

        fun string(max: Int): String {
            if (buf.remaining() < 2) throw ProtocolException("truncated")
            val len = buf.short.toInt() and 0xFFFF
            if (len > max || len > buf.remaining()) throw ProtocolException("bad string length")
            val b = ByteArray(len).also { buf.get(it) }
            val decoder = StandardCharsets.UTF_8.newDecoder()
            return try {
                decoder.decode(ByteBuffer.wrap(b)).toString()
            } catch (_: java.nio.charset.CharacterCodingException) {
                throw ProtocolException("invalid utf-8")
            }
        }

        fun key(): String = string(MAX_KEY_LEN).also { if (it.isEmpty()) throw ProtocolException("empty key") }

        fun finish() {
            if (buf.hasRemaining()) throw ProtocolException("trailing bytes")
        }
    }
}

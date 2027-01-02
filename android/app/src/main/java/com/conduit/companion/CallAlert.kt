package com.conduit.companion

/**
 * Who is calling, on a phone that keeps its own call alert to itself: OriginOS 6 shows the alerts of its Origin
 * Island only to apps that came with the phone. If the user allows it, Android tells the number of the call, and an
 * alert made from it goes to the computer in place of the phone's. The computer needs nothing new for that.
 *
 * Name and number stay in memory, only while the call lasts, and are never logged.
 */
class CallAlert(
    private val send: (NotificationEvent) -> Unit,
    /** After a call that rang: whether the phone's own alert said who it was. */
    private val learn: (Boolean) -> Unit,
) {
    private var number: String? = null
    private var own: NotificationRecord? = null
    private var phoneSaidIt = false

    /** What a computer that connects during the call is told. */
    val current: NotificationRecord? @Synchronized get() = own

    /**
     * Android tells of every change twice, the first time without the number: that one changes nothing. [alert] looks
     * the number up, so it runs only for one that is new.
     */
    @Synchronized
    fun call(number: String?, alert: (String) -> NotificationRecord) {
        if (number == null || !isNumber(number) || number == this.number) return
        this.number = number
        if (phoneSaidIt) return
        val next = alert(number)
        send(if (own == null) NotificationEvent.Added(next) else NotificationEvent.Updated(next))
        own = next
    }

    /** The phone's own alert is there and says who it is: two would be one too many. */
    @Synchronized
    fun phoneSaid() {
        phoneSaidIt = true
        learn(true)
        withdraw()
    }

    /** [rang]: long enough for the phone's own alert to come. */
    @Synchronized
    fun over(rang: Boolean) {
        if (rang && !phoneSaidIt) learn(false)
        phoneSaidIt = false
        stop()
    }

    /** The user no longer wants it. */
    @Synchronized
    fun stop() {
        number = null
        withdraw()
    }

    private fun withdraw() {
        own?.let { send(NotificationEvent.Removed(it.ref)) }
        own = null
    }

    companion object {
        const val KEY = "conduit|call"

        /** Someone who hides the number has none, or a negative one. */
        internal fun isNumber(number: String) = number.any(Char::isDigit) && !number.startsWith("-")

        /** As the phone's own alert would look: from its phone app, and it stays while the call lasts. */
        fun record(who: String, phoneApp: String, label: String, nowMs: Long) = NotificationCodec.record(
            key = KEY, packageName = phoneApp, appLabel = label, id = 0, tag = null, postTimeMs = nowMs,
            isOngoing = true, isSensitive = false, title = who, text = "Phone call", actions = emptyList(), isCall = true,
        )
    }
}

/** Whether Conduit looks up who is calling, for the settings page. */
enum class CallerLookup {
    /** The phone's own alert said it at the last call: nothing to allow. */
    NotNeeded,
    Off,
    /** Contacts is not allowed. */
    NumberOnly,
    On;

    companion object {
        /** [alertSaysIt]: null before the first call. What is on stays in sight, so that it can be turned off. */
        fun of(wanted: Boolean, callLog: Boolean, contacts: Boolean, alertSaysIt: Boolean?): CallerLookup = when {
            wanted && callLog -> if (contacts) On else NumberOnly
            alertSaysIt == true -> NotNeeded
            else -> Off
        }
    }
}

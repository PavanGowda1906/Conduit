package com.conduit.companion

/** The `adb.bridge.*` calls a Control session may make. */
interface AdbBridgeBackend {
    fun status(): AdbBridgeStatus

    /** Turning the switch off also forgets the armed port and closes every bridge session. */
    fun setEnabled(enabled: Boolean): AdbBridgeStatus

    /** Stores the `adb tcpip` port. 409 while the switch is off. */
    fun arm(port: Int): AdbBridgeStatus

    /** Forgets the armed port and closes every bridge session; the switch stays as it is. */
    fun disarm(): AdbBridgeStatus

    object Unavailable : AdbBridgeBackend {
        private fun unavailable(): Nothing = throw DeviceException(Rpc.STATUS_UNAVAILABLE, "adb bridge unavailable")
        override fun status() = AdbBridgeStatus.DISABLED
        override fun setEnabled(enabled: Boolean): AdbBridgeStatus = unavailable()
        override fun arm(port: Int): AdbBridgeStatus = unavailable()
        override fun disarm(): AdbBridgeStatus = unavailable()
    }
}

/** Where the switch and the armed port live. Production uses SharedPreferences. */
interface AdbBridgeStore {
    fun load(): AdbBridgeStatus
    fun save(status: AdbBridgeStatus)
}

class InMemoryAdbBridgeStore(private var status: AdbBridgeStatus = AdbBridgeStatus.DISABLED) : AdbBridgeStore {
    override fun load() = status
    override fun save(status: AdbBridgeStatus) {
        this.status = status
    }
}

/**
 * Owns the phone's ADB bridge state: the `wireless_scrcpy_enabled` switch, the armed port, and
 * every live [AdbBridgeSession]. Pure JVM so each cleanup path is unit-tested.
 *
 * Any change that could leave a session forwarding somewhere it should not (switch off, disarm,
 * re-arm to a different port, unpair, re-pair) closes the sessions in the same call, before it
 * returns. [onStatusChanged] runs after the lock is released, so it may push to the Mac.
 */
class AdbBridgeController(
    private val store: AdbBridgeStore,
    private val maxSessions: Int = MAX_SESSIONS,
    private val onStatusChanged: (AdbBridgeStatus) -> Unit = {},
) : AdbBridgeBackend {
    private val lock = Any()
    private var current: AdbBridgeStatus = sanitize { store.load() }

    /** Oldest first, so a reconnecting Mac evicts the stale session it is replacing. */
    private val sessions = ArrayDeque<AdbBridgeSession>()

    val sessionCount: Int get() = synchronized(lock) { sessions.size }

    override fun status(): AdbBridgeStatus = synchronized(lock) { current }

    override fun setEnabled(enabled: Boolean): AdbBridgeStatus =
        update(closeSessions = !enabled) { s ->
            if (enabled) s.copy(enabled = true) else AdbBridgeStatus.DISABLED
        }

    override fun arm(port: Int): AdbBridgeStatus {
        if (!AdbBridgeWire.isValidArmedPort(port)) throw DeviceException(Rpc.STATUS_BAD_REQUEST, "armed port out of range")
        return update(closeSessions = { old -> old.armedPort != port }) { s ->
            if (!s.enabled) throw DeviceException(Rpc.STATUS_CONFLICT, "wireless scrcpy is off")
            s.copy(armedPort = port)
        }
    }

    override fun disarm(): AdbBridgeStatus = update(closeSessions = true) { s -> s.copy(armedPort = null) }

    /**
     * Unpair or re-pair: the pairing that authorised the bridge is gone, so the switch goes off,
     * the armed port is forgotten and every bridge session closes immediately.
     */
    fun revoke(): AdbBridgeStatus = update(closeSessions = true) { AdbBridgeStatus.DISABLED }

    /** Pause, Wireless Mode off or service stop: sessions close, settings are kept. */
    fun closeAllSessions() {
        val victims = synchronized(lock) { drainSessions() }
        victims.forEach { it.close() }
    }

    /**
     * Registers a freshly authenticated session. At the cap the oldest is evicted: it is almost
     * always a dead session the Mac is replacing after a Wi-Fi blip.
     */
    fun register(session: AdbBridgeSession) {
        val evicted = synchronized(lock) {
            sessions.removeAll { it.isClosed }
            val out = mutableListOf<AdbBridgeSession>()
            while (sessions.size >= maxSessions) out += sessions.removeFirst()
            sessions.addLast(session)
            out
        }
        evicted.forEach { it.close() }
    }

    fun unregister(session: AdbBridgeSession) {
        synchronized(lock) { sessions.remove(session) }
    }

    private fun update(closeSessions: Boolean, change: (AdbBridgeStatus) -> AdbBridgeStatus) =
        update({ closeSessions }, change)

    private fun update(
        closeSessions: (AdbBridgeStatus) -> Boolean,
        change: (AdbBridgeStatus) -> AdbBridgeStatus,
    ): AdbBridgeStatus {
        val (next, victims, changed) = synchronized(lock) {
            val old = current
            val next = change(old)
            val victims = if (closeSessions(old)) drainSessions() else emptyList()
            if (next != old) {
                store.save(next)
                current = next
            }
            Triple(next, victims, next != old)
        }
        victims.forEach { it.close() }
        if (changed) onStatusChanged(next)
        return next
    }

    private fun drainSessions(): List<AdbBridgeSession> {
        val out = sessions.toList()
        sessions.clear()
        return out
    }

    private companion object {
        /** One live bridge plus one being replaced after a reconnect. */
        const val MAX_SESSIONS = 2

        /** A corrupt or hand-edited store must never yield a forwarding target. */
        inline fun sanitize(read: () -> AdbBridgeStatus): AdbBridgeStatus =
            try {
                read()
            } catch (_: IllegalArgumentException) {
                AdbBridgeStatus.DISABLED
            }
    }
}

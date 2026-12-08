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

    /** F-18: the phone's kill switch latch (never on the wire). */
    fun loadUserRevoked(): Boolean
    fun saveUserRevoked(revoked: Boolean)
}

class InMemoryAdbBridgeStore(
    private var status: AdbBridgeStatus = AdbBridgeStatus.DISABLED,
    private var userRevoked: Boolean = false,
) : AdbBridgeStore {
    override fun load() = status
    override fun save(status: AdbBridgeStatus) {
        this.status = status
    }

    override fun loadUserRevoked() = userRevoked
    override fun saveUserRevoked(revoked: Boolean) {
        userRevoked = revoked
    }
}

/**
 * adbd's TCP port does not survive a reboot (`service.adb.tcp.port` is not persistent), so a
 * port armed during an earlier boot is gone. Dropping it makes the phone report "on, not armed"
 * and the Mac shows "re-arm with the cable" instead of failing to connect.
 */
object AdbBridgeBoot {
    /**
     * The stored status, without its port when [armedBoot] differs from [currentBoot]. An unknown
     * boot count (either side null) keeps the port: an older build armed it, or Android hid
     * `Settings.Global.BOOT_COUNT`, and a stale port only costs one failed connect.
     */
    fun reconcile(stored: AdbBridgeStatus, armedBoot: Int?, currentBoot: Int?): AdbBridgeStatus {
        if (stored.armedPort == null || armedBoot == null || currentBoot == null) return stored
        return if (armedBoot == currentBoot) stored else stored.copy(armedPort = null)
    }
}

/**
 * Owns the phone's ADB bridge state: the `wireless_scrcpy_enabled` switch, the armed port, and
 * every live [AdbBridgeSession]. Pure JVM so each cleanup path is unit-tested.
 *
 * Any change that could leave a session forwarding somewhere it should not (switch off, disarm,
 * re-arm to a different port, unpair, re-pair) closes the sessions in the same call, before it
 * returns. [onStatusChanged] runs after the lock is released, so it may push to the Mac.
 * [onSessionsChanged] runs (also outside the lock) when the live session count may have changed.
 *
 * R-57: [lock] guards only memory; the store write (a SharedPreferences commit, i.e. an fsync)
 * happens under [ioLock], so `status()` and `sessionCount` never wait on disk.
 */
class AdbBridgeController(
    private val store: AdbBridgeStore,
    private val maxSessions: Int = MAX_SESSIONS,
    private val onSessionsChanged: () -> Unit = {},
    private val onStatusChanged: (AdbBridgeStatus) -> Unit = {},
) : AdbBridgeBackend {
    private val lock = Any()
    private val ioLock = Any()
    private var current: AdbBridgeStatus = sanitize { store.load() }

    /**
     * F-18: set when the user turns Wireless scrcpy off on the phone. While set, the Mac's
     * `set_enabled(true)` and `arm` answer 409 on every route; only [userAllow] clears it.
     */
    private var userRevoked: Boolean = runCatching { store.loadUserRevoked() }.getOrDefault(true)

    /** The phone's kill switch is latched off (the app shows "Allow again"). */
    val isUserRevoked: Boolean get() = synchronized(lock) { userRevoked }

    /** Oldest first, so a reconnecting Mac evicts the stale session it is replacing. */
    private val sessions = ArrayDeque<AdbBridgeSession>()

    val sessionCount: Int get() = synchronized(lock) { sessions.size }

    override fun status(): AdbBridgeStatus = synchronized(lock) { current }

    override fun setEnabled(enabled: Boolean): AdbBridgeStatus =
        update(closeSessions = !enabled) { s ->
            if (enabled) {
                if (userRevoked) throw DeviceException(Rpc.STATUS_CONFLICT, LATCHED)
                s.copy(enabled = true)
            } else {
                AdbBridgeStatus.DISABLED
            }
        }

    override fun arm(port: Int): AdbBridgeStatus {
        if (!AdbBridgeWire.isValidArmedPort(port)) throw DeviceException(Rpc.STATUS_BAD_REQUEST, "armed port out of range")
        return update(closeSessions = { old -> old.armedPort != port }) { s ->
            if (userRevoked) throw DeviceException(Rpc.STATUS_CONFLICT, LATCHED)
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

    /**
     * The phone's kill switch (F-18): like [revoke], and latched, so the Mac cannot turn the
     * bridge back on over any route until the user does on the phone ([userAllow]).
     */
    fun userTurnOff(): AdbBridgeStatus {
        setLatch(true)
        return revoke()
    }

    /** The user turned Wireless scrcpy back on on the phone: clears the latch; arming still needs the Mac. */
    fun userAllow(): AdbBridgeStatus {
        setLatch(false)
        return update(closeSessions = false) { s -> s.copy(enabled = true) }
    }

    private fun setLatch(revoked: Boolean) {
        val changed = synchronized(lock) {
            (userRevoked != revoked).also { userRevoked = revoked }
        }
        if (changed) synchronized(ioLock) { store.saveUserRevoked(revoked) }
    }

    /** Pause, Wireless Mode off or service stop: sessions close, settings are kept. */
    fun closeAllSessions() {
        val victims = synchronized(lock) { drainSessions() }
        victims.forEach { it.close() }
        if (victims.isNotEmpty()) onSessionsChanged()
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
        onSessionsChanged()
    }

    fun unregister(session: AdbBridgeSession) {
        if (synchronized(lock) { sessions.remove(session) }) onSessionsChanged()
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
            if (next != old) current = next
            Triple(next, victims, next != old)
        }
        // Writes whatever is newest when it gets the I/O lock, so concurrent updates can never
        // leave an older status on disk.
        if (changed) synchronized(ioLock) { store.save(synchronized(lock) { current }) }
        victims.forEach { it.close() }
        if (victims.isNotEmpty()) onSessionsChanged()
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

        const val LATCHED = "wireless scrcpy was turned off on the phone"

        /** A corrupt or hand-edited store must never yield a forwarding target. */
        inline fun sanitize(read: () -> AdbBridgeStatus): AdbBridgeStatus =
            try {
                read()
            } catch (_: IllegalArgumentException) {
                AdbBridgeStatus.DISABLED
            }
    }
}

package com.conduit.companion

/**
 * The one live Control session and the admission epoch that guards installing it (R-50). Split
 * out of `CompanionService`'s companion object (audit 4.3). Pure JVM.
 *
 * R-60: the session and its route are one immutable [Active] value, so a lock-free reader can
 * never see a new session with the previous session's route. Writes happen under [lock] (with
 * the admission decision); reads are lock-free. Every change of the live session or its route
 * announces itself through [CompanionLiveState] (R-75).
 */
class SessionRegistry(private val clockMs: () -> Long = { System.nanoTime() / 1_000_000 }) {
    class Active(val session: CompanionSession, val isLan: Boolean, val overCable: Boolean)

    private val lock = Any()
    private val admission = AdmissionGate()

    @Volatile
    private var active: Active? = null

    /** A session that ended without anyone ending it, and when. */
    private class Dropped(val isLan: Boolean, val overCable: Boolean, val atMs: Long)

    @Volatile
    private var dropped: Dropped? = null

    /** Taken by a connection before it reads the key (R-50). */
    fun token(): Int = admission.token()

    /** Whether a session holding admission [token] may still be served. */
    fun mayServe(token: Int, paused: Boolean, running: Boolean): Boolean =
        synchronized(lock) { admission.mayInstall(token, paused, running) }

    /**
     * Installs [next] unless its admission [token] was revoked meanwhile; false means refused.
     * The replaced session is returned for the caller to close (off the main thread).
     * [overCable]: it came over the phone's Ethernet, not its Wi-Fi.
     */
    fun install(
        next: CompanionSession, isLan: Boolean, token: Int, paused: Boolean, running: Boolean, overCable: Boolean = false,
    ): Install =
        synchronized(lock) {
            if (!admission.mayInstall(token, paused, running)) return Install.Refused
            val prev = active?.session
            set(Active(next, isLan, overCable))
            Install.Installed(prev?.takeIf { it !== next })
        }

    sealed interface Install {
        data object Refused : Install
        class Installed(val replaced: CompanionSession?) : Install
    }

    /** Forgets [s] if it is still the live session. */
    fun clear(s: CompanionSession) {
        synchronized(lock) {
            val a = active?.takeIf { it.session === s } ?: return
            // Before the change is announced, so no reader sees a gap.
            dropped = Dropped(a.isLan, a.overCable, clockMs())
            set(null)
        }
    }

    /**
     * Revokes every admission token handed out so far and detaches the live session, in one
     * [lock] block. The caller closes the returned session off the main thread.
     */
    fun revokeAndDetach(): CompanionSession? = synchronized(lock) {
        admission.revoke()
        dropped = null
        active?.session.also { set(null) }
    }

    /** Detaches the live session only when it came over the LAN. */
    fun detachLan(): CompanionSession? = synchronized(lock) {
        if (dropped?.isLan == true) dropped = null
        val a = active?.takeIf { it.isLan } ?: return null
        set(null)
        a.session
    }

    val current: CompanionSession? get() = active?.session

    /** An authenticated Mac is attached right now (USB or Wi-Fi). */
    val isClientConnected: Boolean get() = active?.session?.authenticated == true

    /** The live session came over the LAN listener. */
    val currentRouteIsLan: Boolean get() = active?.isLan == true

    /**
     * The route to show the user (true: Wi-Fi), or null when no computer is connected. A session
     * that dropped on its own keeps its place for [RECONNECT_GRACE_MS]: moving between the cable
     * and Wi-Fi, or a short Wi-Fi gap, ends one connection a moment before the next one starts.
     * Only for display; [isClientConnected] stays exact.
     */
    fun shownRouteIsLan(): Boolean? {
        // Installed only once authenticated; one that is being torn down still holds its place.
        active?.let { return it.isLan }
        return recentlyDropped()?.isLan
    }

    /** With [shownRouteIsLan]: over the phone's Ethernet. */
    fun shownRouteIsCable(): Boolean = active?.overCable ?: recentlyDropped()?.overCable ?: false

    private fun recentlyDropped(): Dropped? = dropped?.takeIf { clockMs() - it.atMs < RECONNECT_GRACE_MS }

    private fun set(next: Active?) {
        if (next != null) dropped = null
        val prev = active
        active = next
        if (prev?.session !== next?.session || prev?.isLan != next?.isLan) CompanionLiveState.changed()
    }

    companion object {
        /** Covers the computer's own retry (250 ms) and its first dials on the other route. */
        const val RECONNECT_GRACE_MS = 3_500L

        /** The process-wide registry the service and the share / clipboard entry points use. */
        val shared = SessionRegistry()
    }
}

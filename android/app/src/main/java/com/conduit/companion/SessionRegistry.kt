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
class SessionRegistry {
    class Active(val session: CompanionSession, val isLan: Boolean)

    private val lock = Any()
    private val admission = AdmissionGate()

    @Volatile
    private var active: Active? = null

    /** Taken by a connection before it reads the key (R-50). */
    fun token(): Int = admission.token()

    /** Whether a session holding admission [token] may still be served. */
    fun mayServe(token: Int, paused: Boolean, running: Boolean): Boolean =
        synchronized(lock) { admission.mayInstall(token, paused, running) }

    /**
     * Installs [next] unless its admission [token] was revoked meanwhile; false means refused.
     * The replaced session is returned for the caller to close (off the main thread).
     */
    fun install(next: CompanionSession, isLan: Boolean, token: Int, paused: Boolean, running: Boolean): Install =
        synchronized(lock) {
            if (!admission.mayInstall(token, paused, running)) return Install.Refused
            val prev = active?.session
            set(Active(next, isLan))
            Install.Installed(prev?.takeIf { it !== next })
        }

    sealed interface Install {
        data object Refused : Install
        class Installed(val replaced: CompanionSession?) : Install
    }

    /** Forgets [s] if it is still the live session. */
    fun clear(s: CompanionSession) {
        synchronized(lock) { if (active?.session === s) set(null) }
    }

    /**
     * Revokes every admission token handed out so far and detaches the live session, in one
     * [lock] block. The caller closes the returned session off the main thread.
     */
    fun revokeAndDetach(): CompanionSession? = synchronized(lock) {
        admission.revoke()
        active?.session.also { set(null) }
    }

    /** Detaches the live session only when it came over the LAN. */
    fun detachLan(): CompanionSession? = synchronized(lock) {
        val a = active?.takeIf { it.isLan } ?: return null
        set(null)
        a.session
    }

    val current: CompanionSession? get() = active?.session

    /** An authenticated Mac is attached right now (USB or Wi-Fi). */
    val isClientConnected: Boolean get() = active?.session?.authenticated == true

    /** The live session came over the LAN listener. */
    val currentRouteIsLan: Boolean get() = active?.isLan == true

    private fun set(next: Active?) {
        val prev = active
        active = next
        if (prev?.session !== next?.session || prev?.isLan != next?.isLan) CompanionLiveState.changed()
    }

    companion object {
        /** The process-wide registry the service and the share / clipboard entry points use. */
        val shared = SessionRegistry()
    }
}

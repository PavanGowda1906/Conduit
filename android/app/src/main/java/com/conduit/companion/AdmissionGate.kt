package com.conduit.companion

import java.util.Arrays
import java.util.concurrent.atomic.AtomicInteger

/**
 * Admission epoch for phone sessions (R-50). Every revoking action (unpair, pause, new
 * credentials, service stop) calls [revoke] under the caller's session lock. A connection takes a
 * [token] before it loads the key; a session is installed only while that token is still current,
 * so a handshake that was already in flight when the user revoked can never become a live session.
 */
class AdmissionGate {
    private val epoch = AtomicInteger(0)

    /** Taken by a connection before it reads the key. */
    fun token(): Int = epoch.get()

    /** Bumps the epoch: every token taken before this call is stale. */
    fun revoke(): Int = epoch.incrementAndGet()

    fun isCurrent(token: Int): Boolean = epoch.get() == token

    /** The install decision; call it under the same lock that [revoke] runs under. */
    fun mayInstall(token: Int, paused: Boolean, running: Boolean): Boolean =
        running && !paused && isCurrent(token)
}

/**
 * Caps concurrent unauthenticated handshakes on a path [LanAccessGuard] does not throttle
 * (loopback, F-07). Every successful [tryAcquire] must be paired with exactly one [release].
 */
class HandshakeLimiter(private val max: Int = DEFAULT_MAX) {
    private val lock = Any()
    private var inFlight = 0

    fun tryAcquire(): Boolean = synchronized(lock) {
        if (inFlight >= max) return@synchronized false
        inFlight += 1
        true
    }

    fun release() {
        synchronized(lock) { if (inFlight > 0) inFlight -= 1 }
    }

    val inFlightCount: Int get() = synchronized(lock) { inFlight }

    companion object {
        const val DEFAULT_MAX = 4
    }
}

/**
 * The pairing secret, read from [SecureKeyStore] at most once per admission epoch instead of once
 * per connection (F-07). Callers get a private copy they wipe themselves; the cached bytes are
 * wiped with [Arrays.fill] on [wipe] (rebind, unpair) and whenever a newer epoch replaces them.
 */
class SecretCache(private val load: () -> ByteArray?) {
    private val lock = Any()
    private var cached: ByteArray? = null
    private var cachedToken: Int? = null

    /**
     * A copy of the secret for admission [token], loading it if the cache holds another epoch.
     * "No key" is not cached, so a pairing saved later is picked up by the next connection.
     */
    fun copyFor(token: Int): ByteArray? = synchronized(lock) {
        if (cachedToken != token) {
            clearLocked()
            val loaded = load() ?: return@synchronized null
            cached = loaded
            cachedToken = token
        }
        cached?.copyOf()
    }

    fun wipe() {
        synchronized(lock) { clearLocked() }
    }

    private fun clearLocked() {
        cached?.let { Arrays.fill(it, 0) }
        cached = null
        cachedToken = null
    }
}

/** Pre-auth answers that never reach [SessionAuth]. */
object PreAuthRefusal {
    /**
     * Paused: reads one hello with the handshake-sized cap (F-06; never the 9 MiB default) and
     * answers `AuthErr(PAUSED)`. Returns true when the refusal was written.
     */
    fun answerPaused(input: java.io.InputStream, output: java.io.OutputStream): Boolean {
        val hello = try {
            ProtocolCodec.readFrame(input, SessionAuth.HANDSHAKE_MAX_PAYLOAD)
        } catch (_: ProtocolException) {
            return false
        }
        if (hello.kind != FrameKind.AuthHello) return false
        ProtocolCodec.writeFrame(output, Auth.errFrame(Auth.ERR_PAUSED))
        return true
    }
}

/** `startForeground` from `onStartCommand`, which Android 12+ can refuse on a sticky restart (F-29). */
object ForegroundStart {
    /**
     * Runs [start]; false when Android refused it (`ForegroundServiceStartNotAllowedException` is an
     * [IllegalStateException]; a missing type permission is a [SecurityException]).
     */
    fun attempt(start: () -> Unit): Boolean = try {
        start()
        true
    } catch (_: IllegalStateException) {
        false
    } catch (_: SecurityException) {
        false
    }
}

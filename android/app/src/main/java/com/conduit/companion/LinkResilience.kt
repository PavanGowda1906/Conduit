package com.conduit.companion

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.ParcelFileDescriptor
import android.system.Os
import android.system.OsConstants
import java.io.IOException
import java.net.Socket

/*
 * What lets the paired computer come back at once, without the user opening Conduit. The
 * decisions are pure (LinkResilienceTest); CompanionService and NotificationRelayService act on them.
 */

/**
 * Decides whether a burst of network callbacks changed anything the paired computer has to be
 * told about. Android repeats `onLinkPropertiesChanged` for renewed leases and router adverts;
 * re-registering the mDNS record for those sends a goodbye and makes the phone disappear for a
 * moment. A lost network always counts, even if it is back with the same address. Thread-safe.
 */
class LanChangeTracker {
    private var last: Set<String>? = null
    private var lost = false

    /** The addresses when watching began; they are covered by the first registration. */
    @Synchronized
    fun start(addresses: Set<String>) {
        if (last == null) last = addresses
    }

    @Synchronized
    fun networkLost() {
        lost = true
    }

    /** The burst is over and [addresses] are up now; true when the record must be announced again. */
    @Synchronized
    fun settle(addresses: Set<String>): Boolean {
        val changed = lost || addresses != last
        lost = false
        last = addresses
        return changed
    }
}

/** Which failed handshakes count towards [LanAccessGuard]'s lockout. */
object HandshakeFailure {
    /**
     * Only a peer that said something wrong (bad proof, garbage frames). A socket that timed out
     * or closed early is a computer going to sleep, losing its Wi-Fi, or giving up on the slower
     * of two addresses; five of those used to lock the paired computer out for 30 s to 15 min.
     * They are only rate-limited ([LanAccessGuard.recordIncomplete]).
     */
    fun counts(e: IOException): Boolean = e is AuthException || e is ProtocolException
}

/** Whether Conduit should bring its service back on its own. */
object RevivalPolicy {
    /** After Android ended the process (app swiped away, memory pressure, an update). */
    fun shouldRevive(running: Boolean, userDisabled: Boolean, paired: Boolean): Boolean =
        !running && !userDisabled && paired

    /**
     * After a phone restart or an app update: only Wireless Mode needs it. Over USB the computer
     * starts the service itself.
     */
    fun shouldStartOnBoot(userDisabled: Boolean, paired: Boolean, wireless: Boolean): Boolean =
        !userDisabled && paired && wireless

    /**
     * Android refused to make the service a foreground service from the background. It may still
     * serve as a plain started service while the system keeps this process up for the bound
     * notification listener; without that it would be stopped within a minute, so it ends now.
     */
    fun mayServeUnpromoted(startedForForeground: Boolean, listenerBound: Boolean): Boolean =
        !startedForForeground && listenerBound
}

/** Socket options for a session that carries live video next to control frames. */
object SessionSocket {
    /** Linux `TCP_NOTSENT_LOWAT` (no constant in `OsConstants`). */
    private const val TCP_NOTSENT_LOWAT = 25

    /**
     * Unsent bytes the kernel may hold before a write waits. Without it the send buffer grows to
     * megabytes on a slow link: a second of stale video, with every reply and input answer queued
     * behind it. Bytes already in flight are not limited, so file transfers keep their speed.
     */
    private const val UNSENT_LIMIT_BYTES = 128 * 1024

    /** Best effort: a socket that refuses the option works as before. */
    fun tune(socket: Socket) {
        runCatching { socket.tcpNoDelay = true }
        runCatching {
            // A duplicate descriptor of the same socket; closing it leaves the socket open.
            ParcelFileDescriptor.fromSocket(socket).use {
                Os.setsockoptInt(it.fileDescriptor, OsConstants.IPPROTO_TCP, TCP_NOTSENT_LOWAT, UNSENT_LIMIT_BYTES)
            }
        }
    }
}

/**
 * Brings Conduit back after a phone restart or an app update, so a paired computer finds the phone
 * on Wi-Fi without the app being opened. Android allows a `connectedDevice` foreground service to
 * start from both broadcasts. Does nothing when the user turned Conduit off.
 */
class BootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent?) {
        when (intent?.action) {
            Intent.ACTION_BOOT_COMPLETED, Intent.ACTION_MY_PACKAGE_REPLACED -> CompanionService.startAfterBoot(context)
        }
    }
}

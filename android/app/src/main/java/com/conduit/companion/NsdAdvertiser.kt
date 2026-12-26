package com.conduit.companion

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo

/**
 * Registers `_conduit._tcp.` on Android's local mDNS responder (`NsdManager`) strictly when
 * Wireless Mode is enabled AND the device is paired. TXT records contain ONLY `v=3` and
 * `id=<peer_id>` — never serials, MAC addresses, or secrets.
 */
class NsdAdvertiser(context: Context) {
    private val nsdManager: NsdManager? = context.applicationContext.getSystemService(NsdManager::class.java)
    private val core: NsdAdvertCore? = nsdManager?.let { NsdAdvertCore(AndroidNsdPort(it)) }

    fun sync(enabled: Boolean, peerId: String?, port: Int = CompanionService.PORT) {
        core?.sync(advertOf(enabled, peerId, port))
    }

    /**
     * After a network change: withdraws and re-registers the record in force, so mDNS announces it
     * on interfaces that just came up. Nothing happens while Conduit should not be advertised.
     */
    fun reannounce() {
        core?.reannounce()
    }

    fun stop() {
        core?.stop()
    }

    private fun advertOf(enabled: Boolean, peerId: String?, port: Int): NsdAdvert? =
        if (enabled && !peerId.isNullOrBlank()) NsdAdvert(peerId, port) else null

    private class AndroidNsdPort(private val manager: NsdManager) : NsdPort {
        override fun register(advert: NsdAdvert, events: NsdPort.Events): Any? {
            val info = NsdServiceInfo().apply {
                serviceType = SERVICE_TYPE
                serviceName = "Conduit-${advert.peerId.take(8)}"
                setPort(advert.port)
                setAttribute("v", PROTOCOL_VERSION_STR)
                setAttribute("id", advert.peerId)
            }
            val listener = object : NsdManager.RegistrationListener {
                override fun onServiceRegistered(info: NsdServiceInfo) = events.registered(this)
                override fun onRegistrationFailed(serviceInfo: NsdServiceInfo, errorCode: Int) = events.failed(this)
                override fun onServiceUnregistered(arg0: NsdServiceInfo) = events.unregistered(this)
                // Nothing more will come for this record; treat it as gone.
                override fun onUnregistrationFailed(serviceInfo: NsdServiceInfo, errorCode: Int) = events.unregistered(this)
            }
            return runCatching { manager.registerService(info, NsdManager.PROTOCOL_DNS_SD, listener) }
                .map { listener }
                .getOrNull()
        }

        override fun unregister(handle: Any): Boolean =
            runCatching { manager.unregisterService(handle as NsdManager.RegistrationListener) }.isSuccess
    }

    companion object {
        const val SERVICE_TYPE = "_conduit._tcp."
        private const val PROTOCOL_VERSION_STR = "3"
    }
}

/** What is advertised; equal adverts are never re-registered by [NsdAdvertCore.sync]. */
data class NsdAdvert(val peerId: String, val port: Int)

/** The two `NsdManager` calls [NsdAdvertCore] makes, faked in JVM tests. */
interface NsdPort {
    /** Starts an asynchronous registration; returns its handle, or null when the call threw. */
    fun register(advert: NsdAdvert, events: Events): Any?

    /** Starts withdrawing [handle]; false when the call threw (the record is then treated as gone). */
    fun unregister(handle: Any): Boolean

    interface Events {
        fun registered(handle: Any)
        fun failed(handle: Any)
        fun unregistered(handle: Any)
    }
}

/**
 * R-62: the advert state machine. Unregistering is asynchronous, so a re-register (refresh or a
 * changed advert) waits for `onServiceUnregistered` of the old record instead of colliding with
 * it; a failed registration is retried once. Thread-safe; callbacks may arrive on any thread.
 *
 * A withdrawal whose callback never comes (Android's mDNS service restarted) is given up after
 * [WITHDRAW_TIMEOUT_MS], at the next sync or network change, instead of ending the advert for good.
 */
class NsdAdvertCore(
    private val port: NsdPort,
    private val clockMs: () -> Long = { System.nanoTime() / 1_000_000 },
) : NsdPort.Events {
    private val lock = Any()
    private var handle: Any? = null
    private var advert: NsdAdvert? = null

    /** A record is being withdrawn; [pending] (if any) is registered once it is gone. */
    private var withdrawing: Any? = null
    private var pending: NsdAdvert? = null
    private var retried = false
    private var withdrawnAtMs = 0L

    /** What should be advertised, also while no record is up (a registration failed). */
    private var wanted: NsdAdvert? = null

    fun sync(next: NsdAdvert?) = synchronized(lock) {
        if (next == null) return@synchronized stopLocked()
        wanted = next
        dropStuckWithdrawalLocked()
        if (withdrawing != null) {
            pending = next
            return@synchronized
        }
        if (handle != null && advert == next) return@synchronized
        if (handle != null) {
            pending = next
            withdrawLocked()
        } else {
            retried = false
            registerLocked(next)
        }
    }

    fun refresh(next: NsdAdvert?) = synchronized(lock) {
        if (next == null) return@synchronized stopLocked()
        wanted = next
        dropStuckWithdrawalLocked()
        if (handle == null && withdrawing == null) {
            retried = false
            return@synchronized registerLocked(next)
        }
        pending = next
        if (handle != null) withdrawLocked()
    }

    /** [refresh] of whatever [sync] last asked for; nothing after [stop]. */
    fun reannounce() = synchronized(lock) {
        wanted?.let { refresh(it) }
        Unit
    }

    fun stop() = synchronized(lock) { stopLocked() }

    /** Currently advertised (or being registered); for tests. */
    val current: NsdAdvert? get() = synchronized(lock) { advert }

    override fun registered(handle: Any) = synchronized(lock) {
        if (handle == this.handle) retried = false
    }

    override fun failed(handle: Any) = synchronized(lock) {
        if (handle != this.handle) return@synchronized
        val failedAdvert = advert
        this.handle = null
        advert = null
        if (!retried && failedAdvert != null) {
            retried = true
            registerLocked(failedAdvert)
        }
    }

    override fun unregistered(handle: Any) = synchronized(lock) { unregisteredLocked(handle) }

    private fun dropStuckWithdrawalLocked() {
        if (withdrawing != null && clockMs() - withdrawnAtMs >= WITHDRAW_TIMEOUT_MS) withdrawing = null
    }

    private fun stopLocked() {
        wanted = null
        pending = null
        if (handle != null) withdrawLocked()
    }

    private fun withdrawLocked() {
        val h = handle ?: return
        handle = null
        advert = null
        withdrawing = h
        withdrawnAtMs = clockMs()
        if (!port.unregister(h)) unregisteredLocked(h)
    }

    private fun unregisteredLocked(h: Any) {
        if (h != withdrawing) return
        withdrawing = null
        val next = pending ?: return
        pending = null
        retried = false
        registerLocked(next)
    }

    private fun registerLocked(next: NsdAdvert) {
        val h = port.register(next, this)
        if (h != null) {
            handle = h
            advert = next
        }
    }

    companion object {
        const val WITHDRAW_TIMEOUT_MS = 5_000L
    }
}

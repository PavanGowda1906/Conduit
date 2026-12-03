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
    private val lock = Any()
    private var activePeerId: String? = null
    private var activePort: Int = 0
    private var activeListener: NsdManager.RegistrationListener? = null

    fun sync(enabled: Boolean, peerId: String?, port: Int = CompanionService.PORT) {
        val manager = nsdManager ?: return
        synchronized(lock) {
            if (!enabled || peerId.isNullOrBlank()) {
                stopLocked(manager)
                return
            }
            if (activeListener != null && activePeerId == peerId && activePort == port) {
                return
            }
            stopLocked(manager)

            val serviceInfo = NsdServiceInfo().apply {
                serviceType = SERVICE_TYPE
                serviceName = "Conduit-${peerId.take(8)}"
                setPort(port)
                setAttribute("v", PROTOCOL_VERSION_STR)
                setAttribute("id", peerId)
            }
            val listener = object : NsdManager.RegistrationListener {
                override fun onServiceRegistered(info: NsdServiceInfo) = Unit
                override fun onRegistrationFailed(serviceInfo: NsdServiceInfo, errorCode: Int) {
                    synchronized(lock) {
                        if (activeListener === this) {
                            activeListener = null
                            activePeerId = null
                            activePort = 0
                        }
                    }
                }
                override fun onServiceUnregistered(arg0: NsdServiceInfo) = Unit
                override fun onUnregistrationFailed(serviceInfo: NsdServiceInfo, errorCode: Int) = Unit
            }
            activePeerId = peerId
            activePort = port
            activeListener = listener
            runCatching {
                manager.registerService(serviceInfo, NsdManager.PROTOCOL_DNS_SD, listener)
            }.onFailure {
                activeListener = null
                activePeerId = null
                activePort = 0
            }
        }
    }

    /** Drops and re-registers the record so mDNS announces on interfaces that just came up. */
    fun refresh(enabled: Boolean, peerId: String?, port: Int = CompanionService.PORT) {
        stop()
        sync(enabled, peerId, port)
    }

    fun stop() {
        val manager = nsdManager ?: return
        synchronized(lock) {
            stopLocked(manager)
        }
    }

    private fun stopLocked(manager: NsdManager) {
        val listener = activeListener
        activeListener = null
        activePeerId = null
        activePort = 0
        if (listener != null) {
            runCatching { manager.unregisterService(listener) }
        }
    }

    companion object {
        const val SERVICE_TYPE = "_conduit._tcp."
        private const val PROTOCOL_VERSION_STR = "3"
    }
}

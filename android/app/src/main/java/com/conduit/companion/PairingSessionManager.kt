package com.conduit.companion

import android.content.Context
import android.os.Build
import java.util.concurrent.Executors

/**
 * Application-scoped manager for the on-demand 120s pairing server and Keystore-backed paired
 * state, so configuration changes (e.g. screen rotation) never drop an open pairing window.
 */
object PairingSessionManager {
    data class Snapshot(
        val isPaired: Boolean,
        val peerId: String?,
        val deviceName: String?,
        val serverState: PairingServerState?,
        val lastError: String?,
    )

    private val lock = Any()
    private val ioExecutor = Executors.newSingleThreadExecutor { r ->
        Thread(r, "conduit-keystore-io").apply { isDaemon = true }
    }

    @Volatile
    private var activeServer: PairingServer? = null

    @Volatile
    private var lastServerState: PairingServerState? = null

    @Volatile
    private var cachedPeerId: String? = null

    @Volatile
    private var cachedDeviceName: String? = null

    @Volatile
    private var cachedLoaded = false

    @Volatile
    private var lastError: String? = null

    fun currentSnapshot(): Snapshot = synchronized(lock) {
        Snapshot(
            isPaired = cachedPeerId != null,
            peerId = cachedPeerId,
            deviceName = cachedDeviceName,
            serverState = lastServerState,
            lastError = lastError,
        )
    }

    fun refreshAsync(context: Context, onDone: () -> Unit = {}) {
        val appCtx = context.applicationContext
        ioExecutor.execute {
            synchronized(lock) {
                refreshFromDiskLocked(appCtx)
            }
            onDone()
        }
    }

    private fun refreshFromDiskLocked(appContext: Context) {
        val creds = SecureKeyStore(appContext.filesDir).load()
        cachedPeerId = creds?.peerId
        cachedDeviceName = creds?.deviceName
        creds?.wipe()
        cachedLoaded = true
    }

    fun startPairing(context: Context, onStateChanged: () -> Unit = {}) {
        val appCtx = context.applicationContext
        ioExecutor.execute {
            synchronized(lock) {
                activeServer?.close()
                activeServer = null
                lastError = null
                val modelName = Build.MODEL.orEmpty().ifBlank { "Android" }.take(64)
                try {
                    val server = PairingServer(
                        deviceName = modelName,
                        onPersist = { creds ->
                            persistCodePairing(
                                save = {
                                    SecureKeyStore(appCtx.filesDir).save(
                                        sessionKey = creds.sessionKey,
                                        peerId = creds.peerId,
                                        deviceName = creds.deviceName,
                                    )
                                },
                                revoke = { CompanionService.onCredentialsSaved(appCtx) },
                                reload = {
                                    CompanionService.start(appCtx, reloadWireless = true, credentialsChanged = true)
                                },
                            )
                            synchronized(lock) {
                                cachedPeerId = creds.peerId
                                cachedDeviceName = creds.deviceName
                                cachedLoaded = true
                                lastError = null
                            }
                        },
                        onStateChanged = { next ->
                            synchronized(lock) {
                                lastServerState = next
                                if (next !is PairingServerState.Listening) {
                                    activeServer = null
                                }
                            }
                            onStateChanged()
                        },
                    )
                    activeServer = server
                    server.start()
                } catch (e: Exception) {
                    lastServerState = null
                    lastError = e.message ?: "Unable to start pairing listener"
                }
            }
            onStateChanged()
        }
    }

    /**
     * F-10: code pairing runs the same credentials-changed path as QR pairing. Save, then revoke
     * sessions and handshakes on the old key (and the ADB bridge) right away, then ask the service
     * to clear its guard and rebind. A refused service start (app in the background) must not fail
     * a pairing that is already saved; the revoke has run by then.
     */
    internal fun persistCodePairing(save: () -> Unit, revoke: () -> Unit, reload: () -> Unit) {
        save()
        revoke()
        runCatching { reload() }
    }

    fun cancel() {
        synchronized(lock) {
            activeServer?.close()
            activeServer = null
            if (lastServerState is PairingServerState.Listening) {
                lastServerState = PairingServerState.Cancelled
            }
        }
    }

    fun unpairAsync(context: Context, onDone: () -> Unit = {}) {
        val appCtx = context.applicationContext
        ioExecutor.execute {
            CompanionService.unpair(appCtx)
            synchronized(lock) {
                cachedPeerId = null
                cachedDeviceName = null
                cachedLoaded = true
                lastServerState = null
                lastError = null
            }
            onDone()
        }
    }
}

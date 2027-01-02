package com.conduit.companion

import android.content.Context
import android.os.Build
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicReference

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
        /** R-76: the stored pairing has been read at least once in this process. */
        val loaded: Boolean = false,
    )

    // R-57: the lock only guards field swaps; disk, Keystore and socket work happen outside it,
    // so the main thread (currentSnapshot, cancel) never waits behind them. R-75: every change is
    // published as an immutable snapshot and announced through CompanionLiveState.
    private val lock = Any()
    private val ioExecutor = Executors.newSingleThreadExecutor { r ->
        Thread(r, "conduit-keystore-io").apply { isDaemon = true }
    }

    private val snapshot = AtomicReference(Snapshot(false, null, null, null, null))

    // Guarded by lock. A cancel() that lands while a server is being built bumps the generation,
    // so the new server is closed instead of installed.
    private var activeServer: PairingServer? = null
    private var generation = 0

    /** A USB pairing the computer's user has not confirmed yet: it grants nothing. */
    private val held = HeldPairing()

    /** Lock-free; safe on the main thread. */
    fun currentSnapshot(): Snapshot = snapshot.get()

    private fun publish(change: (Snapshot) -> Snapshot) {
        val before = snapshot.get()
        val after = snapshot.updateAndGet(change)
        if (after != before) CompanionLiveState.changed()
    }

    fun refreshAsync(context: Context, onDone: () -> Unit = {}) {
        val appCtx = context.applicationContext
        ioExecutor.execute {
            val creds = SecureKeyStore(appCtx.filesDir).load()
            val peerId = creds?.peerId
            val name = creds?.deviceName
            creds?.wipe()
            publish { it.copy(isPaired = peerId != null, peerId = peerId, deviceName = name, loaded = true) }
            onDone()
        }
    }

    /** Opens the 120 s code-pairing window. Progress is published, not called back (R-75). */
    fun startPairing(context: Context) {
        val appCtx = context.applicationContext
        val myGeneration = synchronized(lock) { ++generation }
        ioExecutor.execute {
            val old = synchronized(lock) { activeServer.also { activeServer = null } }
            old?.close()
            held.drop()
            publish { it.copy(lastError = null) }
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
                                // As after QR and USB pairing: the new Mac reaches this phone over
                                // Wi-Fi too, with no toggle to find (it can be turned off later).
                                CompanionPrefs.persistWirelessEnabled(appCtx, enabled = true, commitNow = true)
                            },
                            revoke = { CompanionService.onCredentialsSaved(appCtx) },
                            reload = {
                                CompanionService.start(appCtx, reloadWireless = true, credentialsChanged = true)
                            },
                        )
                        publish {
                            it.copy(isPaired = true, peerId = creds.peerId, deviceName = creds.deviceName, lastError = null)
                        }
                    },
                    onStateChanged = { next -> onServerState(next) },
                )
                val current = synchronized(lock) {
                    (myGeneration == generation).also { if (it) activeServer = server }
                }
                if (!current) {
                    server.close()
                    return@execute
                }
                server.start()
            } catch (_: Exception) {
                synchronized(lock) { activeServer = null }
                publish { it.copy(serverState = null, lastError = "Couldn't make a code. Try again.") }
            }
        }
    }

    /**
     * Opens the one-shot USB pairing window ([UsbPairing]) synchronously, on the caller's (binder)
     * thread, and returns its URI, or null when it could not bind. Replaces any open code window.
     * The Listening state is not published: the app never shows this window's code.
     *
     * [hold]: the computer shows the security code and asks its user first. The new key is neither saved nor
     * accepted until [confirmHeld]; the pairing this phone had stays in use until then.
     */
    fun startUsbPairing(context: Context, hold: Boolean = false): String? {
        val appCtx = context.applicationContext
        val myGeneration = synchronized(lock) { ++generation }
        val old = synchronized(lock) { activeServer.also { activeServer = null } }
        old?.close()
        dropHeld()
        val modelName = Build.MODEL.orEmpty().ifBlank { "Android" }.take(64)
        return try {
            val server = PairingServer(
                deviceName = modelName,
                ttlMs = UsbPairing.TTL_MS,
                maxFailedAttempts = 1,
                onPersist = { creds -> if (hold) holdPairing(appCtx, creds, myGeneration) else saveUsbPairing(appCtx, creds) },
                onStateChanged = { next -> if (next !is PairingServerState.Listening) onServerState(shownState(next, hold)) },
            )
            val current = synchronized(lock) {
                (myGeneration == generation).also { if (it) activeServer = server }
            }
            if (!current) {
                server.close()
                return null
            }
            server.start()
            server.uriString
        } catch (_: Exception) {
            synchronized(lock) { activeServer = null }
            null
        }
    }

    private fun saveUsbPairing(context: Context, creds: PairedCredentials) {
        UsbPairing.persist(context, creds)
        publish { it.copy(isPaired = true, peerId = creds.peerId, deviceName = creds.deviceName, lastError = null) }
    }

    private fun holdPairing(context: Context, creds: PairedCredentials, myGeneration: Int) {
        // Cancelled while the computer was still pairing: that no must stand. One step, because a cancel first
        // raises the generation and then drops what is held.
        synchronized(lock) {
            check(myGeneration == generation) { "cancelled" }
            held.hold(creds, onEnd = { UsbPairing.cancelNotice(context) }) { endHeldState(PairingServerState.Expired) }
        }
        UsbPairing.postCheckNotice(context, creds)
        // It ended while the notice was on its way.
        if (!held.holds(creds.peerId)) UsbPairing.cancelNotice(context)
    }

    /** A held pairing that finished is not "paired": the phone shows its code and waits. */
    internal fun shownState(next: PairingServerState, hold: Boolean): PairingServerState =
        if (hold && next is PairingServerState.Completed) {
            PairingServerState.AwaitingConfirm(next.peerId, next.peerName, next.sasCode)
        } else {
            next
        }

    /**
     * "Codes match" on the computer: now the pairing is saved and its key accepted. True when it is in use,
     * also when asked again because the first answer got lost. Keystore work: never on the main thread.
     */
    fun confirmHeld(context: Context, peerId: String): Boolean {
        val appCtx = context.applicationContext
        val creds = held.take(peerId) ?: return savedBefore(peerId, snapshot.get()) {
            SecureKeyStore(appCtx.filesDir).load()?.let { stored -> stored.peerId.also { stored.wipe() } }
        }
        return try {
            saveUsbPairing(appCtx, creds)
            publish { it.copy(serverState = PairingServerState.Completed(creds.peerId, creds.deviceName, creds.sasCode)) }
            true
        } catch (_: Exception) {
            endHeldState(PairingServerState.Cancelled)
            false
        } finally {
            creds.wipe()
        }
    }

    /** The snapshot knows nothing yet when the app was started again after saving: then the stored pairing counts. */
    internal fun savedBefore(peerId: String, now: Snapshot, storedPeerId: () -> String?): Boolean =
        peerId == if (now.loaded) now.peerId.takeIf { now.isPaired } else runCatching(storedPeerId).getOrNull()

    /** The user of either side said no, or something newer takes its place. */
    fun dropHeld(peerId: String? = null): Boolean {
        val dropped = held.drop(peerId)
        if (dropped) endHeldState(PairingServerState.Cancelled)
        return dropped
    }

    private fun endHeldState(next: PairingServerState) =
        publish { if (it.serverState is PairingServerState.AwaitingConfirm) it.copy(serverState = next) else it }

    private fun onServerState(next: PairingServerState) {
        if (next !is PairingServerState.Listening) synchronized(lock) { activeServer = null }
        publish { it.copy(serverState = next) }
    }

    /** Main-thread safe: swaps the server out under the lock and closes it outside. */
    fun cancel() {
        val server = synchronized(lock) {
            generation++
            activeServer.also { activeServer = null }
        }
        server?.close() // publishes Cancelled through onStateChanged
        dropHeld()
        publish { if (it.serverState is PairingServerState.Listening) it.copy(serverState = PairingServerState.Cancelled) else it }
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

    fun unpairAsync(context: Context) {
        val appCtx = context.applicationContext
        ioExecutor.execute {
            CompanionService.unpair(appCtx)
            publish { Snapshot(false, null, null, null, null, loaded = true) }
        }
    }
}

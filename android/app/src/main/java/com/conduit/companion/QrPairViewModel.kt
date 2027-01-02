package com.conduit.companion

import android.app.Application
import android.os.Build
import android.os.Handler
import android.os.Looper
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.AndroidViewModel
import java.util.concurrent.Executors

/** Where the QR pairing screen is (R-77). One value, so no two fields can disagree. */
sealed interface QrPhase {
    data object Scanning : QrPhase

    /** Contacting the Mac; the camera submits nothing meanwhile. */
    data object Submitting : QrPhase

    /** A pairing is stored and [uri] would replace it: the user is asked first (F-01). */
    data class AskReplace(val uri: String) : QrPhase

    /** The last attempt failed or was declined; the camera does not resubmit it (R-70). */
    data object Failed : QrPhase

    data class Paired(val name: String, val sas: String) : QrPhase
}

/**
 * Everything the QR pairing screen shows, each fact held once (R-77). Pure; the transitions are
 * unit-tested. The camera objects stay in the activity; this survives its recreation.
 */
data class QrPairState(
    val phase: QrPhase = QrPhase.Scanning,
    val message: String = "",
    val cameraGranted: Boolean = false,
    /** The open camera has a flash unit. */
    val hasFlash: Boolean = false,
    /** The torch is lit right now; false whenever the camera is closed. */
    val torchOn: Boolean = false,
) {
    /** A submit is running or waiting for the replace answer. */
    val busy: Boolean get() = phase == QrPhase.Submitting || phase is QrPhase.AskReplace
    val pairedDone: Boolean get() = phase is QrPhase.Paired
    val showTorch: Boolean get() = hasFlash && !pairedDone
    val submitting: Boolean get() = phase == QrPhase.Submitting
    val confirmReplace: Boolean get() = phase is QrPhase.AskReplace
    val canRetry: Boolean get() = phase == QrPhase.Failed

    fun cameraOpened(flash: Boolean) = copy(hasFlash = flash)

    /** Closing the camera puts the LED out, so the button must stop drawing "on". */
    fun cameraClosed() = copy(torchOn = false)

    fun torchToggled(): QrPairState = if (hasFlash && !pairedDone) copy(torchOn = !torchOn) else this

    fun submitting(message: String) = copy(phase = QrPhase.Submitting, message = message)

    fun askReplace(uri: String, message: String) = copy(phase = QrPhase.AskReplace(uri), message = message)

    fun failed(message: String) = copy(phase = QrPhase.Failed, message = message)

    fun scanning(message: String) = copy(phase = QrPhase.Scanning, message = message)

    fun paired(name: String, sas: String, message: String) =
        copy(phase = QrPhase.Paired(name, sas), message = message, hasFlash = false, torchOn = false)
}

/**
 * R-77: owns [QrPairState] and the pairing work, so a configuration change (dark mode, font
 * scale) neither forgets a finished pairing nor drops one in flight. Main thread only, apart from
 * the pairing worker, which posts its result back.
 */
class QrPairViewModel(app: Application) : AndroidViewModel(app) {
    var state by mutableStateOf(QrPairState(message = app.getString(R.string.qr_pair_scanning)))
        private set

    /** The manual-entry field. */
    var manualUri by mutableStateOf("")

    /** R-70: the code that just failed (or whose replace prompt was cancelled). */
    val submitGate = QrSubmitGate()

    private val main = Handler(Looper.getMainLooper())
    private val executor = Executors.newSingleThreadExecutor { r ->
        Thread(r, "conduit-qr-pair").apply { isDaemon = true }
    }

    /** The reverse-dial listener while one waits for the Mac (closed on cancel). */
    @Volatile
    private var reverse: ReversePairingListener? = null

    fun update(change: (QrPairState) -> QrPairState) {
        state = change(state)
    }

    private fun text(id: Int, vararg args: Any): String = getApplication<Application>().getString(id, *args)

    /** Starts pairing with [rawUri]; ignored while busy or after success. */
    fun submit(rawUri: String, replaceConfirmed: Boolean = false) {
        if (state.busy && !replaceConfirmed || state.pairedDone) return
        state = state.submitting(text(R.string.qr_pair_connecting))
        val appCtx = getApplication<Application>()
        val deviceName = Build.MODEL.orEmpty().ifBlank { "Android" }.take(64)
        // F-51: a submit racing onCleared's shutdownNow() must not crash with RejectedExecutionException.
        val queued = BackgroundWork.tryExecute(executor) {
            var direct: Exception? = null
            try {
                // First of all: nobody is asked to replace a pairing for something that isn't a Conduit code.
                PairingUri.parse(rawUri).wipe()
                // F-01: an existing pairing is replaced only after the user confirms, and before
                // the Mac is contacted, so "Keep current" leaves both sides exactly as they were.
                val paired = PairingReplacePolicy.pairIfAllowed({ QrPairActivity.hasStoredPairing(appCtx) }, replaceConfirmed) {
                    val creds = try {
                        if (ReversePairing.forced(appCtx)) throw java.net.ConnectException("forced reverse dial")
                        PairingClient.pair(rawUri, deviceName, routeBinder = QrPairActivity.lanRouteBinder(appCtx))
                    } catch (e: Exception) {
                        // The Mac is behind a router this phone cannot see past (plan 1.3): let the
                        // Mac dial in instead, finding this phone over Bluetooth.
                        if (!ReversePairing.unreachable(e)) throw e
                        direct = e
                        main.post { if (!state.pairedDone) state = state.submitting(text(R.string.qr_pair_reverse)) }
                        ReversePairing.pair(appCtx, rawUri, deviceName) { reverse = it }
                    }
                    try {
                        SecureKeyStore(appCtx.filesDir).save(
                            sessionKey = creds.sessionKey,
                            peerId = creds.peerId,
                            deviceName = creds.deviceName,
                        )
                        creds.deviceName to creds.sasCode
                    } finally {
                        creds.wipe()
                    }
                }
                if (paired == null) {
                    main.post {
                        // Still busy: the camera submits nothing while asking.
                        if (!state.pairedDone) state = state.askReplace(rawUri, text(R.string.qr_pair_replace_title))
                    }
                    return@tryExecute
                }
                val (peerName, sasCode) = paired
                // Sessions and handshakes on the previous key are revoked before anything else.
                CompanionService.onCredentialsSaved(appCtx)
                // Wireless Mode on (durably), then start / reload CompanionService so it drops the
                // old-key session, rebinds 0.0.0.0:27777 and advertises NSD before the Mac dials in.
                CompanionPrefs.persistWirelessEnabled(appCtx, enabled = true, commitNow = true)
                CompanionService.start(appCtx, reloadWireless = true, credentialsChanged = true)
                PairingSessionManager.refreshAsync(appCtx)
                main.post { state = state.paired(peerName, sasCode, text(R.string.qr_pair_success, peerName)) }
            } catch (e: Exception) {
                main.post {
                    submitGate.block(rawUri)
                    state = state.failed(PairingProblem.of(rawUri, e, direct))
                }
            }
        }
        if (!queued) state = state.scanning(text(R.string.qr_pair_scanning))
    }

    fun confirmReplace() {
        val ask = state.phase as? QrPhase.AskReplace ?: return
        submit(ask.uri, replaceConfirmed = true)
    }

    fun cancelReplace() {
        val ask = state.phase as? QrPhase.AskReplace ?: return
        // The QR is probably still in frame: don't ask again on the next decode tick.
        submitGate.block(ask.uri)
        state = state.failed(text(R.string.qr_pair_replace_kept))
    }

    fun retry() {
        if (state.busy || state.pairedDone) return
        submitGate.reset()
        state = state.scanning(text(R.string.qr_pair_scanning))
    }

    override fun onCleared() {
        reverse?.close()
        executor.shutdownNow()
        main.removeCallbacksAndMessages(null)
    }
}

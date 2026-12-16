package com.conduit.companion

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.os.Handler
import android.os.HandlerThread
import android.view.Display

/**
 * Wireless Screen Mirroring with `MediaProjection` -> `VirtualDisplay` -> [H264SurfaceEncoder].
 *
 * Android 14-16 rules, in order, for every session:
 *  1. [start] asks for a fresh consent through [MirrorConsentActivity]
 *     (`createScreenCaptureIntent()`); a token is never reused.
 *  2. On consent, [promote] starts the foreground service with the `mediaProjection` type, and
 *     only then is `getMediaProjection()` called.
 *  3. `MediaProjection.Callback` is registered before `createVirtualDisplay()`; its `onStop`
 *     (status-bar stop chip, screen lock, another capture) releases everything and tells the
 *     Mac the phone ended the stream.
 * Rotation and single-app capture resizes swap in a new encoder without a new consent.
 */
class WirelessMirrorStreamer(
    context: Context,
    private val promote: (Boolean) -> Boolean,
    /** Shows the consent prompt; false when nothing could be shown (R-53). */
    private val requestConsent: (streamId: Int) -> Boolean,
    private val clearConsentPrompt: () -> Unit,
) : MirrorStreamPlatform {
    private val app = context.applicationContext
    private val thread = HandlerThread("conduit-mirror").apply { start() }
    private val handler = Handler(thread.looper)
    private val consentWait = ConsentWait(
        post = { delay, task -> handler.postDelayed(task, delay) },
        cancel = { task -> handler.removeCallbacks(task) },
    )

    // Mirror-thread state.
    @Volatile
    private var callbacks: StreamCallbacks? = null
    private var config: MirrorConfig? = null
    private var awaitingConsent = false
    private var projection: MediaProjection? = null
    private var display: VirtualDisplay? = null
    @Volatile
    private var encoder: H264SurfaceEncoder? = null
    private var displayListener: DisplayManager.DisplayListener? = null
    private var densityDpi = 320
    @Volatile
    private var generation = 0
    private var promoted = false

    override fun start(config: MirrorConfig, callbacks: StreamCallbacks): MediaPhase {
        handler.post {
            teardown()
            this.callbacks = callbacks
            this.config = config
            awaitingConsent = true
            val shown = requestConsent(callbacks.streamId)
            consentWait.begin(shown) { if (awaitingConsent) finish(StopReason.ConsentDenied) }
                ?.let { reason -> finish(reason) }
        }
        return MediaPhase.AwaitingConsent
    }

    /**
     * Neither the consent screen nor its notification could be shown for [streamId] (R-53): end
     * now as `PermissionMissing` instead of waiting out the consent timeout.
     */
    fun consentPromptUnavailable(streamId: Int) {
        handler.post {
            val cb = callbacks
            if (cb == null || cb.streamId != streamId || !awaitingConsent) return@post
            finish(StopReason.PermissionMissing)
        }
    }

    /** Result of [MirrorConsentActivity]; the token in [data] is used once and dropped. */
    fun onConsent(streamId: Int, resultCode: Int, data: Intent?) {
        handler.post {
            val cb = callbacks
            if (cb == null || cb.streamId != streamId || !awaitingConsent) return@post
            awaitingConsent = false
            consentWait.done()
            clearConsentPrompt()
            if (resultCode != Activity.RESULT_OK || data == null) {
                finish(StopReason.ConsentDenied)
                return@post
            }
            // Foreground service type mediaProjection must be active before getMediaProjection().
            if (!promote(true)) {
                finish(StopReason.PermissionMissing)
                return@post
            }
            promoted = true
            val mpm = app.getSystemService(MediaProjectionManager::class.java)
            val mp = try {
                mpm?.getMediaProjection(resultCode, data)
            } catch (_: SecurityException) {
                null
            } catch (_: IllegalStateException) {
                null
            }
            if (mp == null) {
                finish(StopReason.PermissionMissing)
                return@post
            }
            projection = mp
            mp.registerCallback(projectionCallback, handler)
            val size = screenSize()
            if (!startCapture(mp, size)) return@post
            watchDisplay()
            cb.phase(MediaPhase.Streaming)
        }
    }

    private val projectionCallback = object : MediaProjection.Callback() {
        override fun onStop() {
            handler.post { if (projection != null) finish(StopReason.StoppedOnPhone) }
        }

        override fun onCapturedContentResize(width: Int, height: Int) {
            handler.post { resize(EncoderSettings.Size(width, height)) }
        }
    }

    private fun startCapture(mp: MediaProjection, screen: EncoderSettings.Size): Boolean {
        val cfg = config ?: return false
        val enc = newEncoder(screen, cfg) ?: return false
        encoder = enc
        display = try {
            mp.createVirtualDisplay(
                "Conduit Mirror", enc.size.width, enc.size.height, densityDpi,
                DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR, enc.inputSurface, null, handler,
            )
        } catch (_: SecurityException) {
            null
        } catch (_: IllegalStateException) {
            null
        }
        if (display == null) {
            finish(StopReason.CaptureFailed)
            return false
        }
        return true
    }

    private fun newEncoder(screen: EncoderSettings.Size, cfg: MirrorConfig): H264SurfaceEncoder? {
        val gen = ++generation
        return try {
            H264SurfaceEncoder.create(
                EncoderSettings.fit(screen, cfg.maxEdge), cfg.fps, cfg.bitrateBps,
                sink = { flags, pts, data ->
                    val e = encoder
                    if (gen == generation && e != null) callbacks?.frame(flags, pts, e.size.width, e.size.height, 0, data)
                },
                onError = { handler.post { if (gen == generation) finish(StopReason.EncoderFailed) } },
            )
        } catch (_: IllegalStateException) {
            finish(StopReason.EncoderFailed)
            null
        }
    }

    /** Swaps the encoder when the captured content changes shape (rotation, single-app resize). */
    private fun resize(screen: EncoderSettings.Size) {
        val vd = display ?: return
        val cfg = config ?: return
        val old = encoder ?: return
        if (screen.width <= 0 || screen.height <= 0) return
        val target = EncoderSettings.fit(screen, cfg.maxEdge)
        if (target == old.size) return
        val next = newEncoder(screen, cfg) ?: return
        encoder = next
        vd.surface = next.inputSurface
        vd.resize(next.size.width, next.size.height, densityDpi)
        old.release()
    }

    private fun watchDisplay() {
        val dm = app.getSystemService(DisplayManager::class.java) ?: return
        val l = object : DisplayManager.DisplayListener {
            override fun onDisplayAdded(displayId: Int) = Unit
            override fun onDisplayRemoved(displayId: Int) = Unit
            override fun onDisplayChanged(displayId: Int) {
                if (displayId == Display.DEFAULT_DISPLAY) resize(screenSize())
            }
        }
        dm.registerDisplayListener(l, handler)
        displayListener = l
    }

    private fun screenSize(): EncoderSettings.Size {
        densityDpi = app.resources.displayMetrics.densityDpi
        return ScreenGeometry.size(app)
    }

    override fun requestKeyframe() {
        handler.post { encoder?.requestKeyframe() }
    }

    override fun stop() {
        handler.post {
            if (awaitingConsent) clearConsentPrompt()
            teardown()
            callbacks = null
            config = null
        }
    }

    private fun finish(reason: StopReason) {
        val cb = callbacks
        if (awaitingConsent) clearConsentPrompt()
        teardown()
        callbacks = null
        config = null
        cb?.phase(MediaPhase.Stopped, reason)
    }

    private fun teardown() {
        generation++
        awaitingConsent = false
        consentWait.done()
        displayListener?.let { l -> app.getSystemService(DisplayManager::class.java)?.unregisterDisplayListener(l) }
        displayListener = null
        runCatching { display?.release() }
        display = null
        encoder?.release()
        encoder = null
        val mp = projection
        projection = null
        if (mp != null) {
            runCatching { mp.unregisterCallback(projectionCallback) }
            runCatching { mp.stop() }
        }
        if (promoted) {
            promoted = false
            promote(false)
        }
    }

    fun release() {
        stop()
        handler.post { thread.quitSafely() }
    }
}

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
 *
 * A connection that drops (USB unplugged, Wi-Fi changed) does not end the consent at once:
 * [suspendForReconnect] stops all capture (no surface, no encoder) but keeps the projection for
 * [RESUME_WINDOW_MS], and a [start] in that time goes on with it. The token itself is still used
 * once. The system's capture chip stays up meanwhile and its Stop button ends everything.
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
    @Volatile
    private var awaitingConsent = false
    @Volatile
    private var projection: MediaProjection? = null
    private var display: VirtualDisplay? = null
    @Volatile
    private var encoder: H264SurfaceEncoder? = null
    /** Encoders that broke before their first picture since the consent. */
    private var broken = emptySet<String>()
    private var displayListener: DisplayManager.DisplayListener? = null
    private var densityDpi = 320
    @Volatile
    private var generation = 0
    private var promoted = false

    /** What the encoder runs at: the computer's request, or less while the link is behind. */
    private var bitrate = 0

    /** Size of the captured content (the screen, or the one app the user chose to share). */
    private var content: EncoderSettings.Size? = null

    /** A live projection waits for the computer to come back ([suspendForReconnect]). */
    @Volatile
    private var suspended = false
    private val suspendExpired = Runnable { if (suspended) teardown() }

    override fun start(config: MirrorConfig, callbacks: StreamCallbacks): MediaPhase {
        val resuming = suspended
        handler.post {
            if (resume(config, callbacks)) return@post
            teardown()
            this.callbacks = callbacks
            this.config = config
            bitrate = config.bitrateBps
            awaitingConsent = true
            // The reply said "starting"; the consent ran out between then and now.
            if (resuming) callbacks.phase(MediaPhase.AwaitingConsent)
            val shown = requestConsent(callbacks.streamId)
            consentWait.begin(shown) { if (awaitingConsent) finish(StopReason.ConsentDenied) }
                ?.let { reason -> finish(reason) }
        }
        return if (resuming) MediaPhase.Starting else MediaPhase.AwaitingConsent
    }

    /** Mirror thread: goes on with the suspended projection; false when there is none. */
    private fun resume(config: MirrorConfig, callbacks: StreamCallbacks): Boolean {
        val vd = display
        if (!suspended || projection == null || vd == null) return false
        suspended = false
        handler.removeCallbacks(suspendExpired)
        this.callbacks = callbacks
        this.config = config
        bitrate = config.bitrateBps
        val enc = newEncoder(content ?: screenSize(), config) ?: return true // finish() reported it
        encoder = enc
        vd.resize(enc.size.width, enc.size.height, densityDpi)
        vd.surface = enc.inputSurface
        callbacks.phase(MediaPhase.Streaming)
        return true
    }

    override fun suspendForReconnect(streamId: Int) {
        // Set here as well as below, so a start() right behind this call already knows.
        if (isCurrent(streamId)) suspended = projection != null && !awaitingConsent
        handler.post {
            if (!isCurrent(streamId)) return@post
            val vd = display
            if (projection == null || vd == null || awaitingConsent) {
                stopNow()
                return@post
            }
            suspended = true
            generation++
            callbacks = null
            config = null
            vd.surface = null
            encoder?.release()
            encoder = null
            handler.removeCallbacks(suspendExpired)
            handler.postDelayed(suspendExpired, RESUME_WINDOW_MS)
        }
    }

    override fun forgetSuspended() {
        handler.post { if (suspended) teardown() }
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
        content = screen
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
                EncoderSettings.fit(screen, cfg.maxEdge), cfg.fps, bitrate,
                // The size comes with the frame: during a rotation `encoder` is still the old one.
                sink = { flags, pts, size, data ->
                    if (gen == generation) callbacks?.frame(flags, pts, size.width, size.height, 0, data)
                },
                onError = { handler.post { if (gen == generation) encoderBroke() } },
                skip = broken,
            )
        } catch (_: IllegalStateException) {
            finish(StopReason.EncoderFailed)
            null
        }
    }

    /** Before its first picture: goes on with the phone's next encoder. */
    private fun encoderBroke() {
        val old = encoder
        val screen = content
        if (old == null || screen == null || old.gavePicture || !H264SurfaceEncoder.hasAnother(broken + old.name)) {
            return finish(StopReason.EncoderFailed)
        }
        broken = broken + old.name
        swapEncoder(old, screen)
    }

    /** Swaps the encoder when the captured content changes shape (rotation, single-app resize). */
    private fun resize(screen: EncoderSettings.Size) {
        if (screen.width <= 0 || screen.height <= 0) return
        content = screen
        val cfg = config ?: return
        val old = encoder ?: return
        if (EncoderSettings.fit(screen, cfg.maxEdge) != old.size) swapEncoder(old, screen)
    }

    private fun swapEncoder(old: H264SurfaceEncoder, screen: EncoderSettings.Size) {
        val vd = display ?: return
        val cfg = config ?: return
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

    override fun setBitrate(bps: Int) {
        handler.post {
            if (callbacks == null || bps == bitrate) return@post
            bitrate = bps
            encoder?.setBitrate(bps)
        }
    }

    override fun stop(streamId: Int) {
        handler.post { if (isCurrent(streamId)) stopNow() }
    }

    /** A late stop or suspend for a replaced stream must not touch its successor. */
    private fun isCurrent(streamId: Int): Boolean = callbacks?.streamId == streamId

    private fun stopNow() {
        if (awaitingConsent) clearConsentPrompt()
        teardown()
        callbacks = null
        config = null
    }

    private fun finish(reason: StopReason) {
        val cb = callbacks
        stopNow()
        cb?.phase(MediaPhase.Stopped, reason)
    }

    private fun teardown() {
        generation++
        awaitingConsent = false
        suspended = false
        handler.removeCallbacks(suspendExpired)
        content = null
        broken = emptySet()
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
        handler.post {
            stopNow()
            thread.quitSafely()
        }
    }

    private companion object {
        /** Long enough for a USB <-> Wi-Fi change or a computer finding the phone again. */
        const val RESUME_WINDOW_MS = 15_000L
    }
}

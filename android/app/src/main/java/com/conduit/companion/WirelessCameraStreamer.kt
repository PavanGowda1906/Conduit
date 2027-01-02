package com.conduit.companion

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.ImageFormat
import android.graphics.Rect
import android.hardware.camera2.CameraAccessException
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CaptureRequest
import android.hardware.camera2.params.OutputConfiguration
import android.hardware.camera2.params.SessionConfiguration
import android.media.MediaCodec
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.util.Range
import android.view.OrientationEventListener
import androidx.core.content.ContextCompat
import java.util.concurrent.Executor

/**
 * Wireless Phone Camera: Camera2 captures straight into the [H264SurfaceEncoder] input surface
 * (no CPU copies of raw frames). Continuous video autofocus, digital zoom
 * (`CONTROL_ZOOM_RATIO` on Android 11+, `SCALER_CROP_REGION` before), torch on lenses with a
 * flash, and per-frame upright rotation from the phone's gravity sensor (or the Mac's lock).
 *
 * All camera state lives on one camera thread. [promote] adds or removes the `camera`
 * foreground-service type; when Android refuses it from the background the stream waits for
 * the user to tap a notification ([needsPhoneTap]) and resumes through [resumePending].
 */
class WirelessCameraStreamer(
    context: Context,
    promote: (Boolean) -> Boolean,
    /** Posts the "tap to start" prompt; false when it could not be shown (R-53). */
    private val needsPhoneTap: () -> Boolean,
    private val clearPhoneTap: () -> Unit,
) : CameraStreamPlatform {
    private val app = context.applicationContext
    private val thread = HandlerThread("conduit-camera").apply { start() }
    private val handler = Handler(thread.looper)
    private val executor = Executor { handler.post(it) }
    private val consentWait = ConsentWait(
        post = { delay, task -> handler.postDelayed(task, delay) },
        cancel = { task -> handler.removeCallbacks(task) },
    )
    /** R-61: demotes only a stream that was promoted (camera thread only). */
    private val promotion = PromotionLatch(promote)
    private val main = Handler(Looper.getMainLooper())
    private val hysteresis = OrientationHysteresis(20)

    // Camera-thread state.
    @Volatile
    private var callbacks: StreamCallbacks? = null
    private var config: CameraConfig? = null
    private var pending = false
    private var device: CameraDevice? = null
    private var session: CameraCaptureSession? = null
    @Volatile
    private var encoder: H264SurfaceEncoder? = null
    /** Encoders that broke before their first picture since [start]. */
    private var broken = emptySet<String>()

    /** None of them takes the camera's pictures directly on this phone. */
    private var copies = false
    private var chars: CameraCharacteristics? = null
    private var lens = CameraLens.Back
    private var zoomX100 = 100
    private var torch = false
    private var rotationLock = MediaWire.ROTATION_FOLLOW_GRAVITY
    private var bitrate = 6_000_000
    @Volatile
    private var generation = 0

    @Volatile
    private var deviceDeg = 0

    @Volatile
    private var sensorOrientation = 90

    @Volatile
    private var frontFacing = false

    @Volatile
    private var lockedRotation = MediaWire.ROTATION_FOLLOW_GRAVITY

    private var orientation: OrientationEventListener? = null

    override fun start(config: CameraConfig, callbacks: StreamCallbacks) {
        handler.post {
            closeCamera()
            // A start replacing a stream still waiting for its tap must not inherit that wait.
            if (pending) clearPhoneTap()
            pending = false
            consentWait.done()
            this.callbacks = callbacks
            this.config = config
            broken = emptySet()
            copies = false
            lens = config.lens
            zoomX100 = config.zoomX100
            torch = config.torch
            rotationLock = config.rotationLock
            lockedRotation = config.rotationLock
            bitrate = config.bitrateBps
            if (ContextCompat.checkSelfPermission(app, Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) {
                finish(StopReason.PermissionMissing)
                return@post
            }
            if (!promotion.promote()) {
                // Android 14+ refuses a `camera` foreground service started from the background.
                pending = true
                callbacks.phase(MediaPhase.AwaitingConsent)
                consentWait.begin(needsPhoneTap()) { if (pending) finish(StopReason.ConsentDenied) }
                    ?.let { reason -> finish(reason) }
                return@post
            }
            startOrientation()
            open()
        }
    }

    /** Called from the trampoline activity while Conduit is in the foreground. */
    fun resumePending() {
        handler.post {
            if (!pending || callbacks == null) return@post
            if (!promotion.promote()) return@post
            pending = false
            consentWait.done()
            clearPhoneTap()
            startOrientation()
            open()
        }
    }

    override fun update(update: CameraUpdate) {
        handler.post {
            if (callbacks == null) return@post
            val lensChanged = update.lens != lens
            val pictureChanged = update.zoomX100 != zoomX100 || update.torch != torch
            zoomX100 = update.zoomX100
            torch = update.torch
            rotationLock = update.rotationLock
            lockedRotation = update.rotationLock
            if (update.bitrateBps != bitrate) {
                bitrate = update.bitrateBps
                encoder?.setBitrate(bitrate)
            }
            if (lensChanged) {
                lens = update.lens
                if (!pending) {
                    closeCamera()
                    open()
                }
            } else if (pictureChanged) {
                // A bit-rate or rotation change alone never touches the capture session.
                applyRepeating()
            }
        }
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
        handler.post {
            // R-61: a stop for a stream that was already replaced is stale.
            if (callbacks?.streamId == streamId) stopNow()
        }
    }

    /** Camera thread: ends whatever stream holds the camera. */
    private fun stopNow() {
        closeCamera()
        stopOrientation()
        if (pending) clearPhoneTap()
        pending = false
        consentWait.done()
        callbacks = null
        config = null
        promotion.demote()
    }

    // MARK: Camera lifecycle (camera thread)

    private fun open() {
        val cb = callbacks ?: return
        val cfg = config ?: return
        val cm = app.getSystemService(CameraManager::class.java) ?: return finish(StopReason.CaptureFailed)
        val id: String
        val c: CameraCharacteristics
        try {
            val all = cm.cameraIdList.mapNotNull { cid -> runCatching { cid to cm.getCameraCharacteristics(cid) }.getOrNull() }
            fun of(facing: Int) = all.firstOrNull { (_, ch) -> ch.get(CameraCharacteristics.LENS_FACING) == facing }
            val front = of(CameraCharacteristics.LENS_FACING_FRONT)
            val back = of(CameraCharacteristics.LENS_FACING_BACK)
            // A phone with one camera shows that one, and tells the computer which it is.
            val match = (if (lens == CameraLens.Front) front ?: back else back ?: front) ?: all.firstOrNull()
                ?: return finish(StopReason.CaptureFailed)
            lens = if (match === front) CameraLens.Front else CameraLens.Back
            id = match.first
            c = match.second
        } catch (_: CameraAccessException) {
            return finish(StopReason.Busy)
        } catch (_: SecurityException) {
            return finish(StopReason.PermissionMissing)
        }
        chars = c
        sensorOrientation = c.get(CameraCharacteristics.SENSOR_ORIENTATION) ?: 90
        frontFacing = lens == CameraLens.Front
        val map = c.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP) ?: return finish(StopReason.CaptureFailed)
        val offered = if (copies) map.getOutputSizes(ImageFormat.YUV_420_888) else map.getOutputSizes(MediaCodec::class.java)
        val sizes = offered.orEmpty().map { EncoderSettings.Size(it.width, it.height) }
        val size = EncoderSettings.chooseCaptureSize(sizes, if (copies) minOf(cfg.maxEdge, COPIED_EDGE) else cfg.maxEdge) ?: return finish(StopReason.CaptureFailed)
        val gen = ++generation
        val enc = try {
            H264SurfaceEncoder.create(
                size, cfg.fps, bitrate,
                sink = { flags, pts, encoded, data -> emit(gen, flags, pts, encoded, data) },
                onError = { handler.post { if (gen == generation) encoderBroke() } },
                skip = broken,
                copies = copies,
            )
        } catch (_: IllegalStateException) {
            return if (copies) finish(StopReason.EncoderFailed) else openWithCopies()
        }
        encoder = enc
        try {
            cm.openCamera(id, executor, object : CameraDevice.StateCallback() {
                override fun onOpened(camera: CameraDevice) {
                    if (gen != generation) {
                        camera.close()
                        return
                    }
                    device = camera
                    configureSession(camera, enc, gen)
                }

                override fun onDisconnected(camera: CameraDevice) {
                    camera.close()
                    if (gen == generation) finish(StopReason.CaptureFailed)
                }

                override fun onError(camera: CameraDevice, error: Int) {
                    camera.close()
                    if (gen != generation) return
                    finish(
                        when (error) {
                            ERROR_CAMERA_IN_USE, ERROR_MAX_CAMERAS_IN_USE -> StopReason.Busy
                            ERROR_CAMERA_DISABLED -> StopReason.PermissionMissing
                            else -> StopReason.CaptureFailed
                        },
                    )
                }
            })
        } catch (_: CameraAccessException) {
            finish(StopReason.Busy)
        } catch (_: SecurityException) {
            finish(StopReason.PermissionMissing)
        } catch (_: IllegalArgumentException) {
            finish(StopReason.CaptureFailed)
        }
        cb.phase(MediaPhase.Starting, camera = cameraInfo())
    }

    /** Before its first picture: goes on with the phone's next encoder, and after the last one with copies. */
    private fun encoderBroke() {
        val enc = encoder
        if (enc == null || enc.gavePicture) return finish(StopReason.EncoderFailed)
        broken = broken + enc.name
        closeCamera()
        when {
            H264SurfaceEncoder.hasAnother(broken) -> open()
            copies -> finish(StopReason.EncoderFailed)
            else -> openWithCopies()
        }
    }

    private fun openWithCopies() {
        copies = true
        broken = emptySet()
        open()
    }

    private fun configureSession(camera: CameraDevice, enc: H264SurfaceEncoder, gen: Int) {
        val outputs = listOf(OutputConfiguration(enc.inputSurface))
        val sessionConfig = SessionConfiguration(
            SessionConfiguration.SESSION_REGULAR, outputs, executor,
            object : CameraCaptureSession.StateCallback() {
                override fun onConfigured(s: CameraCaptureSession) {
                    if (gen != generation) {
                        s.close()
                        return
                    }
                    session = s
                    applyRepeating()
                    callbacks?.phase(MediaPhase.Streaming, camera = cameraInfo())
                }

                override fun onConfigureFailed(s: CameraCaptureSession) {
                    if (gen == generation) finish(StopReason.CaptureFailed)
                }
            },
        )
        try {
            camera.createCaptureSession(sessionConfig)
        } catch (_: CameraAccessException) {
            finish(StopReason.Busy)
        } catch (_: IllegalStateException) {
            finish(StopReason.CaptureFailed)
        }
    }

    private fun applyRepeating() {
        val s = session ?: return
        val d = device ?: return
        val enc = encoder ?: return
        val c = chars ?: return
        try {
            val b = d.createCaptureRequest(CameraDevice.TEMPLATE_RECORD)
            b.addTarget(enc.inputSurface)
            b.set(CaptureRequest.CONTROL_MODE, CaptureRequest.CONTROL_MODE_AUTO)
            val afModes = c.get(CameraCharacteristics.CONTROL_AF_AVAILABLE_MODES)?.toList().orEmpty()
            if (CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_VIDEO in afModes) {
                b.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_VIDEO)
            }
            fpsRange(c, config?.fps ?: 30)?.let { b.set(CaptureRequest.CONTROL_AE_TARGET_FPS_RANGE, it) }
            applyZoom(b, c)
            val flash = torchAvailable()
            b.set(CaptureRequest.FLASH_MODE, if (flash && torch) CaptureRequest.FLASH_MODE_TORCH else CaptureRequest.FLASH_MODE_OFF)
            s.setRepeatingRequest(b.build(), null, handler)
        } catch (_: CameraAccessException) {
            finish(StopReason.Busy)
        } catch (_: IllegalStateException) {
            // Session closed concurrently.
        }
    }

    private fun applyZoom(b: CaptureRequest.Builder, c: CameraCharacteristics) {
        val ratio = zoomX100 / 100f
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val range = c.get(CameraCharacteristics.CONTROL_ZOOM_RATIO_RANGE)
            if (range != null) {
                b.set(CaptureRequest.CONTROL_ZOOM_RATIO, ratio.coerceIn(range.lower, range.upper))
                return
            }
        }
        val active = c.get(CameraCharacteristics.SENSOR_INFO_ACTIVE_ARRAY_SIZE) ?: return
        val maxDigital = c.get(CameraCharacteristics.SCALER_AVAILABLE_MAX_DIGITAL_ZOOM) ?: 1f
        val z = ratio.coerceIn(1f, maxDigital)
        val w = (active.width() / z).toInt()
        val h = (active.height() / z).toInt()
        val left = (active.width() - w) / 2
        val top = (active.height() - h) / 2
        b.set(CaptureRequest.SCALER_CROP_REGION, Rect(left, top, left + w, top + h))
    }

    private fun fpsRange(c: CameraCharacteristics, fps: Int): Range<Int>? {
        val ranges = c.get(CameraCharacteristics.CONTROL_AE_AVAILABLE_TARGET_FPS_RANGES)?.toList().orEmpty()
        return ranges.firstOrNull { it.lower == fps && it.upper == fps }
            ?: ranges.filter { it.upper == fps }.maxByOrNull { it.lower }
            ?: ranges.filter { it.upper <= fps }.maxByOrNull { it.upper }
    }

    private fun torchAvailable(): Boolean =
        lens == CameraLens.Back && chars?.get(CameraCharacteristics.FLASH_INFO_AVAILABLE) == true

    private fun maxZoomX100(): Int {
        val c = chars ?: return 100
        val max = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            c.get(CameraCharacteristics.CONTROL_ZOOM_RATIO_RANGE)?.upper
        } else {
            null
        } ?: c.get(CameraCharacteristics.SCALER_AVAILABLE_MAX_DIGITAL_ZOOM) ?: 1f
        return (max * 100).toInt().coerceIn(MediaWire.MIN_ZOOM_X100, MediaWire.MAX_ZOOM_X100)
    }

    private fun cameraInfo() = CameraInfo(lens, torchAvailable(), maxZoomX100())

    /** Encoder thread: tags each access unit with the upright rotation and forwards it. */
    private fun emit(gen: Int, flags: Int, ptsUs: Long, size: EncoderSettings.Size, data: ByteArray) {
        if (gen != generation) return
        val rotation = EncoderSettings.cameraRotation(sensorOrientation, deviceDeg, frontFacing, lockedRotation)
        callbacks?.frame(flags, ptsUs, size.width, size.height, rotation, data)
    }

    private fun finish(reason: StopReason) {
        val cb = callbacks
        closeCamera()
        stopOrientation()
        if (pending) clearPhoneTap()
        pending = false
        consentWait.done()
        callbacks = null
        config = null
        promotion.demote()
        cb?.phase(MediaPhase.Stopped, reason)
    }

    private fun closeCamera() {
        generation++
        runCatching { session?.close() }
        session = null
        runCatching { device?.close() }
        device = null
        encoder?.release()
        encoder = null
    }

    private fun startOrientation() {
        main.post {
            if (orientation != null) return@post
            hysteresis.reset()
            val l = object : OrientationEventListener(app) {
                override fun onOrientationChanged(deg: Int) {
                    if (deg == ORIENTATION_UNKNOWN) return
                    hysteresis.offer(deg)
                    hysteresis.quadrant?.let { deviceDeg = it }
                }
            }
            if (l.canDetectOrientation()) l.enable()
            orientation = l
        }
    }

    private fun stopOrientation() {
        main.post {
            orientation?.disable()
            orientation = null
        }
    }

    fun release() {
        handler.post {
            stopNow()
            thread.quitSafely()
        }
    }

    private companion object {
        /** The processor copies and encodes: no more than 720p. */
        const val COPIED_EDGE = 1280
    }
}

/**
 * R-61: pairs every successful `promote(true)` with exactly one `promote(false)`, so a stop of a
 * stream that never got the camera type does not re-issue `startForeground`. Not thread-safe:
 * the camera thread owns it.
 */
internal class PromotionLatch(private val setPromoted: (Boolean) -> Boolean) {
    var promoted = false
        private set

    fun promote(): Boolean = setPromoted(true).also { if (it) promoted = true }

    fun demote() {
        if (!promoted) return
        promoted = false
        setPromoted(false)
    }
}

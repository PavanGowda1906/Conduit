package com.conduit.companion

import android.content.Context
import android.hardware.SensorManager
import android.hardware.camera2.CameraAccessException
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraManager
import android.hardware.display.DisplayManager
import android.os.Handler
import android.os.Looper
import android.view.Display
import android.view.OrientationEventListener
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.RejectedExecutionException
import java.util.concurrent.TimeUnit

/**
 * Camera sensor facts from `CameraManager` and the physical orientation of the phone.
 *
 * `OrientationEventListener` reads the accelerometer directly, so it reports how the phone is
 * physically held even with Auto-Rotate off. It is registered only while a Mac camera preview
 * watches (`camera.watch_orientation(true)`) and unregistered on `watch(false)` or when that
 * session closes, so it costs no battery otherwise. Quadrant changes (with hysteresis) are pushed
 * on a single background thread; the listener callback itself runs on the main looper.
 */
class CameraOrientationBridge(context: Context) : CameraBackend {
    private val app = context.applicationContext
    private val main = Handler(Looper.getMainLooper())
    private val executor = Executors.newSingleThreadExecutor { r -> Thread(r, "conduit-camera-push").apply { isDaemon = true } }
    private val lock = Any()
    private val hysteresis = OrientationHysteresis(DEADBAND_DEG)

    // Guarded by [lock].
    private var owner: Any? = null
    private var sink: ((OrientationEvent) -> Unit)? = null
    private var listener: OrientationEventListener? = null
    private var firstReading = CountDownLatch(0)

    // Torch state, guarded by [torchLock]. The callback keeps [torchOn] true to the hardware, so a
    // flashlight switched from the phone's own Quick Settings reads back correctly.
    private val torchLock = Any()
    private var torchId: String? = null
    private var torchResolved = false
    private var torchOn = false
    private var torchOwner: Any? = null
    private var torchCallback: CameraManager.TorchCallback? = null
    private var torchFirstReport = CountDownLatch(0)

    override fun sensors(): CameraSensorInfo {
        val cm = app.getSystemService(CameraManager::class.java)
            ?: return CameraSensorResolver.resolve(emptyList())
        val cameras = try {
            cm.cameraIdList.mapNotNull { id ->
                try {
                    val c = cm.getCameraCharacteristics(id)
                    c.get(CameraCharacteristics.LENS_FACING) to c.get(CameraCharacteristics.SENSOR_ORIENTATION)
                } catch (_: IllegalArgumentException) {
                    null // camera disappeared (external / foldable) between the list and the query
                }
            }
        } catch (_: CameraAccessException) {
            emptyList()
        } catch (_: SecurityException) {
            emptyList()
        }
        return CameraSensorResolver.resolve(cameras)
    }

    override fun watch(owner: Any, onChange: (OrientationEvent) -> Unit): OrientationEvent {
        val latch: CountDownLatch
        synchronized(lock) {
            this.owner = owner
            sink = onChange
            if (listener == null) {
                hysteresis.reset()
                firstReading = CountDownLatch(1)
                val l = Listener()
                listener = l
                main.post { synchronized(lock) { if (listener === l && l.canDetectOrientation()) l.enable() } }
            }
            latch = firstReading
        }
        // Called on the RPC worker thread: wait briefly for the first real reading so the Mac
        // launches upright, otherwise fall back to the display rotation.
        try {
            latch.await(FIRST_READING_TIMEOUT_MS, TimeUnit.MILLISECONDS)
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
        }
        val rotation = displayRotation()
        val deg = synchronized(lock) {
            hysteresis.seed(OrientationHysteresis.fromDisplayRotation(rotation))
            hysteresis.quadrant ?: 0
        }
        return OrientationEvent(deg, rotation)
    }

    override fun unwatch(owner: Any) {
        val l: OrientationEventListener?
        synchronized(lock) {
            if (this.owner !== owner) return
            this.owner = null
            sink = null
            l = listener
            listener = null
            hysteresis.reset()
            firstReading.countDown()
        }
        if (l != null) main.post { l.disable() }
    }

    override fun torch(owner: Any, action: TorchAction): TorchState {
        val cm = app.getSystemService(CameraManager::class.java)
            ?: throw DeviceException(Rpc.STATUS_UNAVAILABLE, "no camera service")
        val id = torchCameraId(cm) ?: run {
            if (action == TorchAction.On) throw DeviceException(Rpc.STATUS_UNAVAILABLE, "no flash unit")
            return TorchState(available = false, on = false)
        }
        val firstReport = ensureTorchCallback(cm)
        if (action == TorchAction.Query) {
            // Registering reports the current state once; give it a moment on the first read.
            try {
                firstReport.await(TORCH_FIRST_REPORT_MS, TimeUnit.MILLISECONDS)
            } catch (_: InterruptedException) {
                Thread.currentThread().interrupt()
            }
            return TorchState(available = true, on = synchronized(torchLock) { torchOn })
        }
        val on = action == TorchAction.On
        try {
            cm.setTorchMode(id, on)
        } catch (e: CameraAccessException) {
            throw DeviceException(
                when (e.reason) {
                    CameraAccessException.CAMERA_IN_USE, CameraAccessException.MAX_CAMERAS_IN_USE -> Rpc.STATUS_CONFLICT
                    CameraAccessException.CAMERA_DISABLED -> Rpc.STATUS_FORBIDDEN
                    else -> Rpc.STATUS_UNAVAILABLE
                },
                "torch refused",
            )
        } catch (_: IllegalArgumentException) {
            throw DeviceException(Rpc.STATUS_UNAVAILABLE, "no flash unit")
        }
        synchronized(torchLock) {
            torchOn = on
            torchOwner = if (on) owner else null
        }
        return TorchState(available = true, on = on)
    }

    override fun releaseTorch(owner: Any) {
        val id = synchronized(torchLock) {
            if (torchOwner !== owner) return
            torchOwner = null
            if (!torchOn) return
            torchId
        } ?: return
        try {
            app.getSystemService(CameraManager::class.java)?.setTorchMode(id, false)
            synchronized(torchLock) { torchOn = false }
        } catch (_: CameraAccessException) {
            // A camera app took the lens; the torch is already off.
        } catch (_: IllegalArgumentException) {
        }
    }

    /** First back-facing camera with a flash unit, else any camera with one; cached. */
    private fun torchCameraId(cm: CameraManager): String? {
        synchronized(torchLock) { if (torchResolved) return torchId }
        val withFlash = try {
            cm.cameraIdList.mapNotNull { id ->
                try {
                    val c = cm.getCameraCharacteristics(id)
                    if (c.get(CameraCharacteristics.FLASH_INFO_AVAILABLE) == true) id to c.get(CameraCharacteristics.LENS_FACING) else null
                } catch (_: IllegalArgumentException) {
                    null
                }
            }
        } catch (_: CameraAccessException) {
            return null // transient: try again next time
        } catch (_: SecurityException) {
            return null
        }
        val id = (withFlash.firstOrNull { it.second == CameraCharacteristics.LENS_FACING_BACK } ?: withFlash.firstOrNull())?.first
        synchronized(torchLock) {
            torchId = id
            torchResolved = true
        }
        return id
    }

    private fun ensureTorchCallback(cm: CameraManager): CountDownLatch {
        synchronized(torchLock) {
            if (torchCallback != null) return torchFirstReport
            val latch = CountDownLatch(1)
            val cb = object : CameraManager.TorchCallback() {
                override fun onTorchModeChanged(cameraId: String, enabled: Boolean) {
                    synchronized(torchLock) {
                        if (cameraId != torchId) return
                        torchOn = enabled
                        if (!enabled) torchOwner = null
                    }
                    latch.countDown()
                }

                override fun onTorchModeUnavailable(cameraId: String) {
                    // A camera app opened the lens: the torch went off with it.
                    synchronized(torchLock) {
                        if (cameraId != torchId) return
                        torchOn = false
                        torchOwner = null
                    }
                    latch.countDown()
                }
            }
            torchCallback = cb
            torchFirstReport = latch
            cm.registerTorchCallback(cb, main)
            return latch
        }
    }

    /** Service teardown. */
    fun destroy() {
        synchronized(lock) { owner }?.let(::unwatch)
        synchronized(torchLock) { torchOwner }?.let(::releaseTorch)
        synchronized(torchLock) { torchCallback.also { torchCallback = null } }?.let { cb ->
            runCatching { app.getSystemService(CameraManager::class.java)?.unregisterTorchCallback(cb) }
        }
        executor.shutdown()
    }

    private fun displayRotation(): Int = try {
        app.getSystemService(DisplayManager::class.java)?.getDisplay(Display.DEFAULT_DISPLAY)?.rotation ?: 0
    } catch (_: RuntimeException) {
        0
    }

    private inner class Listener : OrientationEventListener(app, SensorManager.SENSOR_DELAY_NORMAL) {
        override fun onOrientationChanged(orientation: Int) {
            val changed: Int?
            val target: ((OrientationEvent) -> Unit)?
            synchronized(lock) {
                if (listener !== this) return
                changed = hysteresis.offer(orientation)
                if (orientation != ORIENTATION_UNKNOWN) firstReading.countDown()
                target = sink
            }
            if (changed == null || target == null) return
            try {
                executor.execute { runCatching { target(OrientationEvent(changed, displayRotation())) } }
            } catch (_: RejectedExecutionException) {
                // shutting down
            }
        }
    }

    private companion object {
        const val DEADBAND_DEG = 20
        const val FIRST_READING_TIMEOUT_MS = 400L
        const val TORCH_FIRST_REPORT_MS = 300L
    }
}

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

    /** Service teardown. */
    fun destroy() {
        synchronized(lock) { owner }?.let(::unwatch)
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
    }
}

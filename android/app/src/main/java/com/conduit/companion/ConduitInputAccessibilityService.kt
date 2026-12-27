package com.conduit.companion

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.GestureDescription
import android.graphics.Path
import android.view.accessibility.AccessibilityEvent

/**
 * Opt-in wireless touch, typing and navigation control while the Mac mirrors this screen. Off
 * until the user enables "Conduit Input" in Accessibility settings. It reads no window content (no
 * `canRetrieveWindowContent`, no event types) and only injects taps, swipes, live pointer strokes
 * ([LiveInput]), Back / Home / Recents, and (Android 13+, `flagInputMethodEditor`) keys and text
 * into the focused text field, all accepted by [WirelessMediaCoordinator] from the mirroring Mac
 * session. Typed text is never logged or stored. When it is off, mirroring is view-only.
 */
class ConduitInputAccessibilityService : AccessibilityService() {
    override fun onServiceConnected() {
        super.onServiceConnected()
        instance = this
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) = Unit

    override fun onInterrupt() = Unit

    override fun onUnbind(intent: android.content.Intent?): Boolean {
        if (instance === this) instance = null
        return super.onUnbind(intent)
    }

    override fun onDestroy() {
        if (instance === this) instance = null
        super.onDestroy()
    }

    fun dispatch(event: InputEvent): Boolean {
        when (event.kind) {
            InputKind.Back -> return performGlobalAction(GLOBAL_ACTION_BACK)
            InputKind.Home -> return performGlobalAction(GLOBAL_ACTION_HOME)
            InputKind.Recents -> return performGlobalAction(GLOBAL_ACTION_RECENTS)
            else -> Unit
        }
        val screen = ScreenGeometry.size(this)
        val x0 = EncoderSettings.denormalize(event.x0, screen.width)
        val y0 = EncoderSettings.denormalize(event.y0, screen.height)
        val path = Path().apply { moveTo(x0, y0) }
        val duration = when (event.kind) {
            InputKind.Tap -> event.durationMs.coerceIn(1, 200)
            InputKind.LongPress -> event.durationMs.coerceIn(500, 3_000)
            else -> {
                path.lineTo(EncoderSettings.denormalize(event.x1, screen.width), EncoderSettings.denormalize(event.y1, screen.height))
                event.durationMs.coerceIn(20, MediaWire.MAX_GESTURE_MS)
            }
        }
        val gesture = GestureDescription.Builder()
            .addStroke(GestureDescription.StrokeDescription(path, 0, duration.toLong()))
            .build()
        return dispatchGesture(gesture, null, null)
    }

    companion object {
        @Volatile
        var instance: ConduitInputAccessibilityService? = null
            private set(value) {
                val changed = field !== value
                field = value
                if (changed) CompanionLiveState.changed()
            }
    }
}

/** [InputPlatform] backed by the accessibility service, if the user enabled it. */
object AccessibilityInputPlatform : InputPlatform {
    /**
     * Waits for the main-thread dispatch. The RPC worker is interrupted when its session closes:
     * that reads as "not dispatched" (false) with the interrupt flag kept, never a crash (F-15).
     */
    internal fun awaitDispatch(latch: java.util.concurrent.CountDownLatch, timeoutMs: Long = 1_000): Boolean =
        try {
            latch.await(timeoutMs, java.util.concurrent.TimeUnit.MILLISECONDS)
            true
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
            false
        }

    override val available: Boolean get() = ConduitInputAccessibilityService.instance != null

    override fun touch(event: TouchEvent): Boolean {
        val svc = ConduitInputAccessibilityService.instance ?: return false
        LiveInput.touch(svc, event)
        return true
    }

    override fun scroll(event: ScrollEvent): Boolean {
        val svc = ConduitInputAccessibilityService.instance ?: return false
        LiveInput.scroll(svc, event)
        return true
    }

    override fun key(key: KeyPress): Boolean {
        val svc = ConduitInputAccessibilityService.instance ?: return false
        if (android.os.Build.VERSION.SDK_INT < android.os.Build.VERSION_CODES.TIRAMISU) return false
        LiveInput.key(svc, key)
        return true
    }

    override fun text(text: String): Boolean {
        val svc = ConduitInputAccessibilityService.instance ?: return false
        if (android.os.Build.VERSION.SDK_INT < android.os.Build.VERSION_CODES.TIRAMISU) return false
        LiveInput.text(svc, text)
        return true
    }

    override fun edit(action: EditAction): Boolean {
        val svc = ConduitInputAccessibilityService.instance ?: return false
        if (android.os.Build.VERSION.SDK_INT < android.os.Build.VERSION_CODES.TIRAMISU) return false
        LiveInput.edit(svc, action)
        return true
    }

    override fun release() = LiveInput.release()

    override fun dispatch(event: InputEvent): Boolean {
        val svc = ConduitInputAccessibilityService.instance ?: return false
        // Gesture dispatch must happen on the service's main thread.
        val latch = java.util.concurrent.CountDownLatch(1)
        val ok = java.util.concurrent.atomic.AtomicBoolean(false)
        android.os.Handler(svc.mainLooper).post {
            ok.set(runCatching { svc.dispatch(event) }.getOrDefault(false))
            latch.countDown()
        }
        if (!awaitDispatch(latch)) return false
        return ok.get()
    }
}

package com.conduit.companion

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.GestureDescription
import android.graphics.Path
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.os.SystemClock
import android.view.KeyEvent

/**
 * Live pointer, wheel and typing input for the wireless mirror (`media.touch`, `media.scroll`,
 * `media.key`, `media.text`, `media.edit`).
 *
 * The RPC worker only hands events to [handler] and returns, so the Mac gets its answer at once
 * and a slow gesture never holds up file or clipboard calls queued behind it. Events run in
 * arrival order on one thread. [StrokePlanner] and [WheelPlanner] decide the strokes;
 * this object only turns them into `GestureDescription`s, dispatched on the service's main thread
 * as the original tap code did. Typing goes through the accessibility
 * `InputMethod` (Android 13+) into whatever text field has focus, on the same thread, so keys
 * and touches keep their order. No coordinates, keys or text are logged.
 */
object LiveInput {
    private val thread = HandlerThread("conduit-input").apply { start() }
    private val handler = Handler(thread.looper)
    /** Gestures are dispatched on the service's main thread (FIFO, so order is kept). */
    private val main = Handler(Looper.getMainLooper())

    // Input-thread state.
    private val strokes = StrokePlanner()
    private var wheel: WheelPlanner? = null
    private var wheelSize: EncoderSettings.Size? = null
    private var lastStroke: Pair<Long, GestureDescription.StrokeDescription>? = null
    private var service: AccessibilityService? = null

    private val settle = Runnable { wheel?.settle(SystemClock.uptimeMillis())?.let(::dispatch) }

    /**
     * A pointer held with no step for [IDLE_LIFT_MS] is lifted: a Mac whose Up got lost (a
     * failed call, a race with the mirror stopping) must not leave the phone long-pressing.
     */
    private val idleLift = Runnable {
        wheel?.abandon()
        strokes.cancel(SystemClock.uptimeMillis())?.let(::dispatch)
    }

    fun touch(svc: AccessibilityService, event: TouchEvent) {
        handler.post {
            service = svc
            val size = ScreenGeometry.size(svc)
            val now = SystemClock.uptimeMillis()
            val pts = event.points.map { point(it.x, it.y, size) }
            if (event.action != TouchAction.Move || !strokes.isDown) {
                handler.removeCallbacks(settle)
                wheel?.abandon()
            }
            val seg = when (event.action) {
                TouchAction.Down -> strokes.down(pts.first(), now)
                TouchAction.Move -> strokes.move(pts, now)
                TouchAction.Up -> strokes.up(pts.first(), now)
                TouchAction.Cancel -> strokes.cancel(now)
            }
            seg?.let(::dispatch)
            handler.removeCallbacks(idleLift)
            if (strokes.isDown) handler.postDelayed(idleLift, IDLE_LIFT_MS)
        }
    }

    fun scroll(svc: AccessibilityService, event: ScrollEvent) {
        handler.post {
            service = svc
            val size = ScreenGeometry.size(svc)
            val w = wheelFor(size)
            val now = SystemClock.uptimeMillis()
            val dx = event.dx.toFloat() / MediaWire.SCROLL_FULL_SCREEN * size.width
            val dy = event.dy.toFloat() / MediaWire.SCROLL_FULL_SCREEN * size.height
            w.wheel(point(event.x, event.y, size), dx, dy, now).forEach(::dispatch)
            handler.removeCallbacks(settle)
            handler.postDelayed(settle, w.settleMs + 5)
        }
    }

    fun key(svc: AccessibilityService, key: KeyPress) {
        handler.post {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return@post
            val conn = svc.inputMethod?.currentInputConnection
            if (conn == null) {
                // No text field: arrows and Enter still move focus around the screen.
                KeyRouting.dpadAction(key.keycode)?.let { svc.performGlobalAction(it) }
                return@post
            }
            val now = SystemClock.uptimeMillis()
            runCatching {
                conn.sendKeyEvent(KeyEvent(now, now, KeyEvent.ACTION_DOWN, key.keycode, 0, key.meta))
                conn.sendKeyEvent(KeyEvent(now, now, KeyEvent.ACTION_UP, key.keycode, 0, key.meta))
            }
        }
    }

    fun text(svc: AccessibilityService, text: String) {
        handler.post {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return@post
            runCatching { svc.inputMethod?.currentInputConnection?.commitText(text, 1, null) }
        }
    }

    fun edit(svc: AccessibilityService, action: EditAction) {
        handler.post {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return@post
            runCatching { svc.inputMethod?.currentInputConnection?.performContextMenuAction(KeyRouting.menuId(action)) }
        }
    }

    /** The mirror stopped or the session closed: lift anything still held. */
    fun release() {
        handler.post {
            handler.removeCallbacks(settle)
            handler.removeCallbacks(idleLift)
            wheel?.abandon()
            strokes.cancel(SystemClock.uptimeMillis())?.let(::dispatch)
            lastStroke = null
        }
    }

    private fun wheelFor(size: EncoderSettings.Size): WheelPlanner {
        val current = wheel
        if (current != null && wheelSize == size) return current
        return WheelPlanner(strokes, size.width.toFloat(), size.height.toFloat()).also {
            wheel = it
            wheelSize = size
        }
    }

    /** Whole pixels: see [StrokePlanner] (continued strokes must start exactly at the last end). */
    private fun point(x: Int, y: Int, size: EncoderSettings.Size) = StrokePlanner.Point(
        Math.round(EncoderSettings.denormalize(x, size.width)).toFloat(),
        Math.round(EncoderSettings.denormalize(y, size.height)).toFloat(),
    )

    /** Longest a pointer may stay down with no step from the Mac (the protocol's gesture cap). */
    private const val IDLE_LIFT_MS = 10_000L

    private fun dispatch(seg: StrokePlanner.Segment) {
        val svc = service ?: return
        val path = Path().apply {
            val first = seg.path.first()
            moveTo(first.x, first.y)
            for (p in seg.path.drop(1)) lineTo(p.x, p.y)
        }
        val prev = lastStroke
        val stroke = try {
            if (seg.continuesId != null && prev != null && prev.first == seg.continuesId) {
                prev.second.continueStroke(path, 0, seg.durationMs, seg.willContinue)
            } else {
                GestureDescription.StrokeDescription(path, 0, seg.durationMs, seg.willContinue)
            }
        } catch (_: IllegalArgumentException) {
            strokes.onCancelled(seg.id)
            return
        }
        lastStroke = if (seg.willContinue) seg.id to stroke else null
        val gesture = GestureDescription.Builder().addStroke(stroke).build()
        // Results come back on the input thread, where all planner state lives.
        val callback = object : AccessibilityService.GestureResultCallback() {
            override fun onCancelled(gestureDescription: GestureDescription?) = broken(seg.id)
        }
        main.post {
            val sent = runCatching { svc.dispatchGesture(gesture, callback, handler) }.getOrDefault(false)
            if (!sent) handler.post { broken(seg.id) }
        }
    }

    /** Input thread: segment [id] was cancelled or refused, so its chain is gone. */
    private fun broken(id: Long) {
        strokes.onCancelled(id)
        if (lastStroke?.first == id) lastStroke = null
    }
}

/** Pure key routing for [LiveInput]. */
object KeyRouting {
    /** With no text field focused: D-pad global actions (Android 13+) for arrows and Enter. */
    fun dpadAction(keycode: Int): Int? = when (keycode) {
        KeyEvent.KEYCODE_DPAD_UP -> AccessibilityService.GLOBAL_ACTION_DPAD_UP
        KeyEvent.KEYCODE_DPAD_DOWN -> AccessibilityService.GLOBAL_ACTION_DPAD_DOWN
        KeyEvent.KEYCODE_DPAD_LEFT -> AccessibilityService.GLOBAL_ACTION_DPAD_LEFT
        KeyEvent.KEYCODE_DPAD_RIGHT -> AccessibilityService.GLOBAL_ACTION_DPAD_RIGHT
        KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_DPAD_CENTER -> AccessibilityService.GLOBAL_ACTION_DPAD_CENTER
        else -> null
    }

    /** The text field's own context-menu action for an edit. */
    fun menuId(action: EditAction): Int = when (action) {
        EditAction.SelectAll -> android.R.id.selectAll
        EditAction.Cut -> android.R.id.cut
        EditAction.Copy -> android.R.id.copy
        EditAction.Paste -> android.R.id.paste
    }
}

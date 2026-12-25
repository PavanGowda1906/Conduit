package com.conduit.companion.remotepc

import com.conduit.companion.CompanionLiveState
import com.conduit.companion.ProtocolException
import com.conduit.companion.Rpc
import com.conduit.companion.SessionRegistry
import com.conduit.companion.remotepc.RemotePcWire.Control
import com.conduit.companion.remotepc.RemotePcWire.Event
import java.util.concurrent.CopyOnWriteArraySet
import java.util.concurrent.Executor
import java.util.concurrent.Executors
import kotlin.math.abs
import kotlin.math.hypot

/**
 * Batches input for the computer. Pointer motion and scrolling are accumulated (fractions kept)
 * and flushed with the next send, so a burst of touch events becomes one push. One executor
 * thread does every socket write (never the main thread). Pure JVM: [sink] and [executor] are
 * injectable for tests.
 *
 * Privacy: typed text and key codes are only encoded and sent, never logged.
 */
class InputSender(
    private val sink: (topic: String, body: ByteArray) -> Boolean,
    private val executor: Executor,
) {
    private val lock = Any()
    private var moveX = 0f
    private var moveY = 0f
    private var scrollX = 0f
    private var scrollY = 0f
    private val queue = ArrayList<Event>()
    private var scheduled = false

    /** Relative pointer motion in desktop pixels. */
    fun move(dx: Float, dy: Float) {
        synchronized(lock) {
            moveX += dx
            moveY += dy
        }
        schedule()
    }

    /** Scrolling in 1/120 notches (+dy scrolls down). */
    fun scroll(dx: Float, dy: Float) {
        synchronized(lock) {
            scrollX += dx
            scrollY += dy
        }
        schedule()
    }

    fun send(e: Event) {
        synchronized(lock) {
            flushMotionLocked()
            if (e is Event.Text) queue.addAll(splitText(e.text).map { Event.Text(it) }) else queue.add(e)
        }
        schedule()
    }

    private fun flushMotionLocked() {
        val mx = moveX.toInt()
        val my = moveY.toInt()
        if (mx != 0 || my != 0) {
            queue.add(Event.Move(mx, my))
            moveX -= mx
            moveY -= my
        }
        val sx = scrollX.toInt()
        val sy = scrollY.toInt()
        if (sx != 0 || sy != 0) {
            queue.add(Event.Scroll(sx, sy))
            scrollX -= sx
            scrollY -= sy
        }
    }

    private fun schedule() {
        synchronized(lock) {
            if (scheduled) return
            scheduled = true
        }
        executor.execute(::drain)
    }

    /** Takes what is pending (motion included) and sends it in batches of at most 64. */
    internal fun drain() {
        val batch = synchronized(lock) {
            flushMotionLocked()
            scheduled = false
            val b = ArrayList(queue)
            queue.clear()
            b
        }
        for (chunk in batch.chunked(RemotePcWire.MAX_EVENTS_PER_BATCH)) {
            runCatching { sink(RemotePcWire.TOPIC_INPUT, RemotePcWire.encodeInput(chunk)) }
        }
    }

    companion object {
        /** Splits text into typeable pieces of at most [RemotePcWire.MAX_TEXT_BYTES] UTF-8 bytes. */
        fun splitText(text: String): List<String> {
            val clean = buildString {
                text.codePoints().forEach { cp ->
                    when {
                        cp == '\r'.code -> Unit
                        cp == '\n'.code || cp == '\t'.code || !Character.isISOControl(cp) -> appendCodePoint(cp)
                    }
                }
            }
            val out = ArrayList<String>()
            val cur = StringBuilder()
            var bytes = 0
            clean.codePoints().forEach { cp ->
                val n = String(Character.toChars(cp)).toByteArray(Charsets.UTF_8).size
                if (bytes + n > RemotePcWire.MAX_TEXT_BYTES) {
                    out += cur.toString()
                    cur.setLength(0)
                    bytes = 0
                }
                cur.appendCodePoint(cp)
                bytes += n
            }
            if (cur.isNotEmpty()) out += cur.toString()
            return out
        }
    }
}

/** Touchpad maths (pure). */
object Touchpad {
    /**
     * Pointer gain for a finger moving at [dpPerMs]: slow moves stay precise, fast flicks cross
     * the screen. [sensitivity] scales the whole curve (0.5..2).
     */
    fun gain(dpPerMs: Float, sensitivity: Float): Float {
        val speed = dpPerMs.coerceIn(0f, 5f)
        return sensitivity.coerceIn(0.25f, 3f) * (1.1f + (speed * 1.6f).coerceAtMost(3.2f))
    }

    /** 1/120-notch wheel units for a two-finger drag of [dyDp]; natural scrolling follows the content. */
    fun scrollUnits(dyDp: Float, natural: Boolean): Float = (if (natural) -dyDp else dyDp) * UNITS_PER_DP

    const val UNITS_PER_DP = 4f
    /** Longest press that still counts as a tap, and the hold that starts a drag. */
    const val TAP_MS = 250L
    const val HOLD_TO_DRAG_MS = 450L

    /** The click a tap with [fingers] fingers means. */
    fun tapButton(fingers: Int): RemotePcWire.Button? = when (fingers) {
        1 -> RemotePcWire.Button.Left
        2 -> RemotePcWire.Button.Right
        3 -> RemotePcWire.Button.Middle
        else -> null
    }

    /** Distance helper for slop checks. */
    fun moved(dx: Float, dy: Float, slop: Float): Boolean = hypot(dx, dy) > slop || abs(dx) > slop || abs(dy) > slop

    /** Position on the shared screen (0..65535) for a tap at [x],[y] in a view of [w]x[h]. */
    fun toScreen(x: Float, y: Float, w: Float, h: Float): Pair<Int, Int> {
        if (w <= 0f || h <= 0f) return 0 to 0
        val fx = (x / w).coerceIn(0f, 1f)
        val fy = (y / h).coerceIn(0f, 1f)
        return (fx * 65535f).toInt() to (fy * 65535f).toInt()
    }
}

/** US key positions for shortcuts typed with a modifier armed (Ctrl + c...). */
object UsKeys {
    private val letters = intArrayOf(30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22, 47, 17, 45, 21, 44)

    fun codeFor(c: Char): Int? = when (c) {
        in 'a'..'z' -> letters[c - 'a']
        in 'A'..'Z' -> letters[c - 'A']
        in '1'..'9' -> 2 + (c - '1')
        '0' -> 11
        ' ' -> Keys.SPACE
        else -> null
    }
}

/**
 * The phone side of Remote PC: what the computer said ([Ui]), the shared screen's latest frame,
 * and the input sender. Process-wide; the Compose screen opens and closes it.
 *
 * The computer reaches the phone with RPCs answered by [onRpc] (called from
 * `CompanionSession.dispatch` on the session's RPC worker thread).
 */
object RemotePcLink {
    data class Ui(
        val screenOpen: Boolean = false,
        val connected: Boolean = false,
        /** `null` until the computer answers [Control.Open]. */
        val status: RemotePcWire.Status? = null,
        val viewing: Boolean = false,
        val frame: RemotePcWire.Frame? = null,
        /** Bumped on every Open, so the UI can time out a computer that never answers. */
        val openEpoch: Int = 0,
    )

    @Volatile
    var sink: (String, ByteArray) -> Boolean = { topic, body ->
        SessionRegistry.shared.current?.sendPush(topic, body) ?: false
    }

    private val executor: Executor = Executors.newSingleThreadExecutor { r ->
        Thread(r, "conduit-remote-pc").apply { isDaemon = true }
    }

    val input = InputSender({ t, b -> sink(t, b) }, executor)

    @Volatile
    var ui: Ui = Ui()
        private set

    private val listeners = CopyOnWriteArraySet<() -> Unit>()
    private var viewParams: Control.ViewStart? = null
    private var lastSession: Any? = null

    fun subscribe(l: () -> Unit) {
        listeners += l
    }

    fun unsubscribe(l: () -> Unit) {
        listeners -= l
    }

    private fun update(f: (Ui) -> Ui) {
        synchronized(this) { ui = f(ui) }
        for (l in listeners) runCatching { l() }
    }

    private fun control(c: Control) {
        executor.execute { runCatching { sink(RemotePcWire.TOPIC_CONTROL, RemotePcWire.encodeControl(c)) } }
    }

    /** The phone's control session changed (reconnect, USB <-> Wi-Fi): say hello again. */
    private val live: () -> Unit = live@{
        val registry = SessionRegistry.shared
        if (registry.current == null && registry.shownRouteIsLan() != null) return@live // a short gap: keep the screen
        val session = registry.current
        val connected = registry.isClientConnected
        val changed = synchronized(this) {
            val c = session !== lastSession
            lastSession = session
            c
        }
        update { it.copy(connected = connected, status = if (changed && !connected) null else it.status) }
        if (changed && connected && ui.screenOpen) {
            reopen()
        }
    }

    private fun reopen() {
        update { it.copy(openEpoch = it.openEpoch + 1) }
        control(Control.Open)
        viewParams?.let { if (ui.viewing) control(it) }
    }

    fun openScreen() {
        synchronized(this) { lastSession = SessionRegistry.shared.current }
        update { Ui(screenOpen = true, connected = SessionRegistry.shared.isClientConnected, openEpoch = it.openEpoch + 1) }
        CompanionLiveState.subscribe(live)
        control(Control.Open)
    }

    fun closeScreen() {
        CompanionLiveState.unsubscribe(live)
        if (ui.viewing) control(Control.ViewStop)
        control(Control.Close)
        viewParams = null
        update { Ui(openEpoch = it.openEpoch) }
    }

    /** Asks for a fresh status (the user may have just turned remote control on). */
    fun retry() {
        if (ui.screenOpen) reopen()
    }

    fun startView(maxEdge: Int, fps: Int, quality: Int) {
        val v = Control.ViewStart(maxEdge, fps, quality)
        viewParams = v
        update { it.copy(viewing = true) }
        control(v)
    }

    fun stopView() {
        viewParams = null
        update { it.copy(viewing = false, frame = null) }
        control(Control.ViewStop)
    }

    /** RPCs from the computer. Returns the status to answer with. */
    fun onRpc(method: String, body: ByteArray): Int = try {
        when (method) {
            RemotePcWire.METHOD_STATUS -> {
                val s = RemotePcWire.decodeStatus(body)
                update { it.copy(status = s) }
                Rpc.STATUS_OK
            }
            RemotePcWire.METHOD_FRAME -> {
                val f = RemotePcWire.decodeFrame(body)
                val u = ui
                if (!u.screenOpen || !u.viewing) {
                    Rpc.STATUS_GONE
                } else {
                    update { it.copy(frame = f) }
                    Rpc.STATUS_OK
                }
            }
            else -> Rpc.STATUS_NOT_FOUND
        }
    } catch (_: ProtocolException) {
        Rpc.STATUS_BAD_REQUEST
    }

    /** Test hook: back to the initial state. */
    internal fun resetForTest() {
        CompanionLiveState.unsubscribe(live)
        viewParams = null
        synchronized(this) {
            ui = Ui()
            lastSession = null
        }
    }
}

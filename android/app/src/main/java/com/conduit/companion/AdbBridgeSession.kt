package com.conduit.companion

import java.io.Closeable
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.net.Socket
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.withLock

/**
 * Bytes this side may still send on one stream (mirror of Rust `bridge::SendWindow`).
 *
 * Starts at [StreamWire.INITIAL_WINDOW] and refuses any grant that would push it above that, so
 * a buggy or hostile Mac can never make the phone buffer more than one window per stream.
 */
class BridgeSendWindow {
    private val lock = ReentrantLock()
    private val changed = lock.newCondition()
    private var available = StreamWire.INITIAL_WINDOW
    private var closed = false

    val availableBytes: Int get() = lock.withLock { available }

    /** Blocks until credit is available; 0 once closed. Never more than one chunk. */
    fun awaitAllowance(): Int = lock.withLock {
        while (available == 0 && !closed) changed.await()
        if (closed) 0 else minOf(available, StreamWire.MAX_CHUNK)
    }

    /** Spends credit; false when asked for more than is held (a bug on this side). */
    fun consume(n: Int): Boolean = lock.withLock {
        if (n < 0 || n > available) return false
        available -= n
        true
    }

    /** Applies a peer CREDIT; false when it would exceed the initial window. */
    fun grant(n: Int): Boolean = lock.withLock {
        if (n <= 0 || n > StreamWire.INITIAL_WINDOW - available) return false
        available += n
        changed.signalAll()
        true
    }

    fun close() = lock.withLock {
        closed = true
        changed.signalAll()
    }
}

/** Bytes drained to the local socket and not yet credited back (mirror of Rust `RecvWindow`). */
class BridgeRecvWindow {
    private var drained = 0

    fun recordDrained(n: Int) {
        drained = minOf(StreamWire.INITIAL_WINDOW.toLong(), drained.toLong() + n).toInt()
    }

    /** A grant once half the window has drained; resets the counter. */
    fun takeGrant(): Int? {
        if (drained < GRANT_THRESHOLD) return null
        return drained.also { drained = 0 }
    }

    companion object {
        const val GRANT_THRESHOLD = StreamWire.INITIAL_WINDOW / 2
    }
}

/**
 * One authenticated `AdbBridge` session from the Mac: multiplexes ADB connections to the phone's
 * own `adbd`. Pure JVM so it can be unit-tested over loopback sockets.
 *
 * Only [FrameKind.Stream], `PING` and `PONG` are accepted; any control frame closes the session,
 * so a bridge session can never reach the RPC surface.
 *
 * Where bytes go is decided here, never by the wire: every `OPEN` reads [policy] and connects
 * through [connect] with the stored armed port. [connect] takes only a port, so a destination
 * host cannot be expressed at all; production binds it to `127.0.0.1`.
 *
 * Stream bytes are ADB traffic (keystrokes, file contents) and are never logged.
 */
class AdbBridgeSession(
    private val aead: AeadSession,
    private val input: InputStream,
    private val output: OutputStream,
    private val policy: () -> AdbBridgeStatus,
    private val connect: (port: Int) -> Socket,
    private val maxStreams: Int = MAX_STREAMS,
    private val onClosed: (AdbBridgeSession) -> Unit = {},
    writeStallMs: Long = StallBoundedLock.WRITE_STALL_MS,
) : Closeable {
    /** R-52: bounded like [CompanionSession]'s; a stall closes the socket streams. */
    private val writeLock = StallBoundedLock(writeStallMs) {
        runCatching { input.close() }
        runCatching { output.close() }
    }
    private val streams = ConcurrentHashMap<Long, BridgeStream>()
    private val closed = AtomicBoolean(false)

    val isClosed: Boolean get() = closed.get()

    fun run() {
        try {
            while (!closed.get()) {
                val frame = ProtocolCodec.readEncrypted(input, aead, MAX_FRAME_PAYLOAD)
                when (frame.kind) {
                    FrameKind.Ping -> write(Frame(FrameKind.Pong, frame.streamId))
                    FrameKind.Pong -> Unit
                    FrameKind.Stream -> onStream(frame)
                    else -> throw ProtocolException("unexpected ${frame.kind} on a bridge session")
                }
            }
        } finally {
            close()
        }
    }

    private fun onStream(frame: Frame) {
        val (id, message) = StreamWire.fromFrame(frame)
        when (message) {
            is StreamMessage.Open -> open(id)
            is StreamMessage.Data -> streams[id]?.deliver(message.bytes)
            is StreamMessage.Close -> streams[id]?.peerClosed()
            is StreamMessage.Credit -> streams[id]?.let { s ->
                if (!s.send.grant(message.bytes)) s.fail(StreamCloseReason.ProtocolError)
            }
        }
    }

    private fun open(id: Long) {
        if (streams.containsKey(id)) throw ProtocolException("bridge stream $id opened twice")
        val status = policy()
        val reason = when {
            !status.enabled -> StreamCloseReason.Disabled
            status.armedPort == null -> StreamCloseReason.NotArmed
            streams.size >= maxStreams -> StreamCloseReason.TooManyStreams
            else -> null
        }
        if (reason != null) return sendClose(id, reason)
        val port = status.armedPort ?: return sendClose(id, StreamCloseReason.NotArmed)
        // Defence in depth: AdbBridgeStatus already guarantees the range.
        if (!AdbBridgeWire.isValidArmedPort(port)) return sendClose(id, StreamCloseReason.NotArmed)
        // R-63: register first and dial on the stream's own thread, so this reader keeps
        // answering PING and serving the other streams while adbd is connected. Data the Mac
        // sends meanwhile waits in the stream's inbound queue (bounded by the credit window).
        val stream = BridgeStream(id)
        streams[id] = stream
        stream.start(port)
    }

    private fun sendClose(id: Long, reason: StreamCloseReason) {
        runCatching { write(StreamWire.frame(id, StreamMessage.Close(reason))) }
    }

    private fun write(frame: Frame) {
        writeLock.withLock { ProtocolCodec.writeEncrypted(output, aead, frame) }
    }

    override fun close() {
        if (!closed.compareAndSet(false, true)) return
        for (s in streams.values) s.shutdown()
        streams.clear()
        // Close the streams first so a writer blocked on a stalled socket fails fast.
        runCatching { input.close() }
        runCatching { output.close() }
        writeLock.withLockOrForce { runCatching { aead.close() } }
        onClosed(this)
    }

    /** One ADB connection: the Mac's adb on one side, the phone's adbd on the other. */
    private inner class BridgeStream(val id: Long) {
        @Volatile
        private var socket: Socket? = null
        val send = BridgeSendWindow()
        private val recv = BridgeRecvWindow()
        private val inbound = LinkedBlockingQueue<ByteArray>()
        private val inboundBytes = AtomicInteger(0)
        private val done = AtomicBoolean(false)

        /** Dials adbd on [port] off the session's reader thread, then runs both pumps. */
        fun start(port: Int) {
            Thread({
                val s = try {
                    connect(port)
                } catch (_: IOException) {
                    fail(StreamCloseReason.ConnectFailed)
                    return@Thread
                } catch (_: IllegalArgumentException) {
                    fail(StreamCloseReason.ConnectFailed)
                    return@Thread
                }
                socket = s
                // A teardown that ran while dialing could not see the socket yet.
                if (done.get() || closed.get()) {
                    runCatching { s.close() }
                    return@Thread
                }
                Thread({ pumpToMac(s) }, "conduit-bridge-up-$id").apply { isDaemon = true; start() }
                pumpToAdbd(s)
            }, "conduit-bridge-down-$id").apply { isDaemon = true; start() }
        }

        /** Mac -> phone bytes. More than one window outstanding means the Mac ignored credit. */
        fun deliver(bytes: ByteArray) {
            if (done.get()) return
            if (inboundBytes.addAndGet(bytes.size) > StreamWire.INITIAL_WINDOW) {
                fail(StreamCloseReason.ProtocolError)
                return
            }
            inbound.put(bytes)
        }

        /** The Mac finished: flush what is queued, then close the local socket. */
        fun peerClosed() {
            inbound.put(END)
        }

        /** Ends the stream and tells the Mac why. */
        fun fail(reason: StreamCloseReason) {
            if (!done.compareAndSet(false, true)) return
            sendClose(id, reason)
            teardown()
        }

        /** Session teardown: no Close frame, the whole session is going away. */
        fun shutdown() {
            if (!done.compareAndSet(false, true)) return
            teardown()
        }

        private fun teardown() {
            streams.remove(id, this)
            send.close()
            inbound.clear()
            inbound.offer(END)
            runCatching { socket?.close() }
        }

        /** adbd -> Mac, paced by the credit the Mac returns. */
        private fun pumpToMac(socket: Socket) {
            val buf = ByteArray(StreamWire.MAX_CHUNK)
            try {
                val local = socket.getInputStream()
                while (!done.get()) {
                    val allowance = send.awaitAllowance()
                    if (allowance == 0) return
                    val n = local.read(buf, 0, allowance)
                    if (n < 0) break
                    if (n == 0) continue
                    if (!send.consume(n)) {
                        fail(StreamCloseReason.ProtocolError)
                        return
                    }
                    write(StreamWire.frame(id, StreamMessage.Data(buf.copyOf(n))))
                }
                // adbd closed its end: the normal end of an ADB connection.
                fail(StreamCloseReason.Normal)
            } catch (_: IOException) {
                fail(StreamCloseReason.Normal)
            }
        }

        /** Mac -> adbd, returning credit as bytes are drained. */
        private fun pumpToAdbd(socket: Socket) {
            try {
                val local = socket.getOutputStream()
                while (true) {
                    val bytes = inbound.take()
                    if (bytes === END) break
                    local.write(bytes)
                    local.flush()
                    inboundBytes.addAndGet(-bytes.size)
                    recv.recordDrained(bytes.size)
                    recv.takeGrant()?.let { write(StreamWire.frame(id, StreamMessage.Credit(it))) }
                }
                fail(StreamCloseReason.Normal)
            } catch (_: IOException) {
                fail(StreamCloseReason.Normal)
            } catch (_: InterruptedException) {
                Thread.currentThread().interrupt()
            }
        }
    }

    companion object {
        /** Concurrent ADB connections per session; `adb` keeps one per device. */
        const val MAX_STREAMS = 4

        /** One `DATA` frame: an op byte plus [StreamWire.MAX_CHUNK]. */
        const val MAX_FRAME_PAYLOAD = StreamWire.MAX_CHUNK + 1

        private val END = ByteArray(0)
    }
}

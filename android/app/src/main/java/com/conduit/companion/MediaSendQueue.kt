package com.conduit.companion

import java.util.ArrayDeque
import java.util.concurrent.TimeUnit
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.withLock

/** One encoded access unit waiting to be sealed and written. */
class EncodedChunk(
    val streamId: Int,
    val flags: Int,
    val ptsUs: Long,
    val width: Int,
    val height: Int,
    val rotation: Int,
    val data: ByteArray,
) {
    val isKey: Boolean get() = flags and MediaWire.FLAG_KEY != 0
    val isConfig: Boolean get() = flags and MediaWire.FLAG_CONFIG != 0
    val isEos: Boolean get() = flags and MediaWire.FLAG_EOS != 0
    val isDelta: Boolean get() = !isKey && !isConfig && !isEos

    override fun toString(): String = "EncodedChunk(flags=$flags, pts=$ptsUs, len=${data.size})"
}

/**
 * Bounded, drop-oldest encoder -> socket queue (same policy as Rust `MediaQueue`). [offer] never
 * blocks, so a slow Wi-Fi moment never stalls the encoder or camera thread. On overflow the
 * oldest P-frame and every P-frame predicted from it are dropped, later P-frames are refused
 * until the next IDR, and [keyframeWanted] tells the encoder to emit one. SPS/PPS and IDR frames
 * are dropped only when nothing else is left to drop.
 */
class MediaSendQueue(
    private val maxFrames: Int = DEFAULT_FRAMES,
    private val maxBytes: Int = DEFAULT_BYTES,
) {
    private val lock = ReentrantLock()
    private val ready = lock.newCondition()
    private val frames = ArrayDeque<EncodedChunk>()
    private var bytes = 0
    private var awaitingKey = false
    private var keyRequested = false
    private var closed = false

    var dropped = 0L
        private set

    val size: Int get() = lock.withLock { frames.size }
    val queuedBytes: Int get() = lock.withLock { bytes }
    val isAwaitingKeyframe: Boolean get() = lock.withLock { awaitingKey }

    /** Returns false only when the chunk was refused (closed, or a P-frame with a lost reference). */
    fun offer(chunk: EncodedChunk): Boolean = lock.withLock {
        if (closed) return false
        if (chunk.isKey) awaitingKey = false
        if (chunk.isDelta && awaitingKey) {
            dropped++
            return false
        }
        while (frames.isNotEmpty() && (frames.size >= maxFrames.coerceAtLeast(2) || bytes + chunk.data.size > maxBytes)) {
            dropOneLocked()
        }
        if (chunk.isKey) {
            // Evicting an older IDR above may have set this; the new IDR resynchronises.
            awaitingKey = false
        } else if (chunk.isDelta && awaitingKey) {
            dropped++
            return false
        }
        frames.addLast(chunk)
        bytes += chunk.data.size
        ready.signal()
        true
    }

    /** R-65: removes in place through an iterator (no copy of the deque per drop). */
    private fun dropOneLocked() {
        val victimIsFirst = frames.none { it.isDelta }
        val it = frames.iterator()
        var removed: EncodedChunk? = null
        var sawKey = false
        while (it.hasNext()) {
            val f = it.next()
            if (removed == null) {
                if (victimIsFirst || f.isDelta) {
                    it.remove()
                    removed = f
                    bytes -= f.data.size
                    dropped++
                    if (!(f.isDelta || f.isKey)) break
                }
                continue
            }
            // Every P-frame predicted from the dropped one, up to the next IDR, goes too.
            if (f.isKey) {
                sawKey = true
                break
            }
            if (f.isDelta) {
                it.remove()
                bytes -= f.data.size
                dropped++
            }
        }
        if (removed != null && (removed.isDelta || removed.isKey)) {
            if (!sawKey) awaitingKey = true
            keyRequested = true
        }
    }

    /** True once after a drop: the encoder should emit an IDR (`PARAMETER_KEY_REQUEST_SYNC_FRAME`). */
    fun keyframeWanted(): Boolean = lock.withLock {
        val v = keyRequested
        keyRequested = false
        v
    }

    /** R-65: waits with no timeout; null once [close] ran and nothing is left. */
    fun take(): EncodedChunk? = lock.withLock {
        while (frames.isEmpty()) {
            if (closed) return null
            ready.await()
        }
        val f = frames.removeFirst()
        bytes -= f.data.size
        f
    }

    /** Waits up to [timeoutMs]; null on timeout or when closed and empty. */
    fun take(timeoutMs: Long): EncodedChunk? = lock.withLock {
        var nanos = TimeUnit.MILLISECONDS.toNanos(timeoutMs)
        while (frames.isEmpty()) {
            if (closed || nanos <= 0) return null
            nanos = ready.awaitNanos(nanos)
        }
        val f = frames.removeFirst()
        bytes -= f.data.size
        f
    }

    fun close() = lock.withLock {
        closed = true
        frames.clear()
        bytes = 0
        ready.signalAll()
    }

    companion object {
        const val DEFAULT_FRAMES = 10
        const val DEFAULT_BYTES = 8 * 1024 * 1024
    }
}

/**
 * Drains a [MediaSendQueue] on its own thread into [write] (the session's encrypted writer).
 * Stops on [close] or the first failed write (session gone).
 */
class MediaSender(
    private val queue: MediaSendQueue,
    private val write: (EncodedChunk) -> Boolean,
    private val onKeyframeNeeded: () -> Unit,
    name: String = "conduit-media-tx",
    /** After every offered frame: how many wait for the socket, and whether any was dropped. */
    private val onQueued: (queued: Int, dropped: Boolean) -> Unit = { _, _ -> },
) {
    @Volatile
    private var running = true
    private val thread = Thread({ loop() }, name).apply {
        isDaemon = true
        // Live video: a busy phone must not leave encoded frames waiting for this thread.
        priority = Thread.MAX_PRIORITY
    }

    fun start() = thread.start()

    fun offer(chunk: EncodedChunk) {
        val accepted = queue.offer(chunk)
        val wantsKey = queue.keyframeWanted()
        if (wantsKey) onKeyframeNeeded()
        if (running) onQueued(queue.size, !accepted || wantsKey)
    }

    /** R-65: blocks until a frame arrives or [close] / a failed write closes the queue. */
    private fun loop() {
        while (running) {
            val next = try {
                queue.take()
            } catch (_: InterruptedException) {
                null
            } ?: break
            val ok = try {
                write(next)
            } catch (_: Exception) {
                false
            }
            if (!ok) {
                running = false
                queue.close()
            }
        }
    }

    fun close() {
        running = false
        queue.close()
        thread.interrupt()
    }
}

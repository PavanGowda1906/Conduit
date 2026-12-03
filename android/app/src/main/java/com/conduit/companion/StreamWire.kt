package com.conduit.companion

import java.nio.ByteBuffer
import java.nio.ByteOrder

/*
 * Lossless ADB bridge streams, byte-compatible with Rust `conduit-protocol::stream`.
 *
 * STREAM frame payload: op u8 | body. The frame header's stream_id says which ADB connection.
 *   op 1 OPEN     (empty)      new connection, Mac -> phone only
 *   op 2 DATA     bytes        1..=MAX_CHUNK opaque bytes, either direction
 *   op 3 CLOSE    reason u8    this half is finished
 *   op 4 CREDIT   bytes u32    receiver grants the peer that many more bytes to send
 *
 * Unlike MediaWire, nothing here may be dropped: ADB bytes must all arrive in order. Pacing comes
 * from credits instead, so a slow reader applies backpressure rather than growing a queue.
 *
 * Stream bytes are ADB traffic (keystrokes, file contents) and are never logged.
 */

enum class StreamOp(val code: Int) {
    Open(1), Data(2), Close(3), Credit(4);

    companion object {
        fun fromCode(c: Int): StreamOp =
            entries.firstOrNull { it.code == c } ?: throw ProtocolException("unknown stream op $c")
    }
}

enum class StreamCloseReason(val code: Int) {
    /** The local socket reached end of file: the normal end of an ADB connection. */
    Normal(0),
    /** Wireless scrcpy is switched off on the phone. */
    Disabled(1),
    /** No ADB port has been armed yet (the phone needs the cable once after a reboot). */
    NotArmed(2),
    /** The phone could not reach `adbd` on its own loopback. */
    ConnectFailed(3),
    /** Too many bridge streams are already open. */
    TooManyStreams(4),
    /** The peer broke the stream contract (bad op, chunk or credit). */
    ProtocolError(5);

    companion object {
        fun fromCode(c: Int): StreamCloseReason =
            entries.firstOrNull { it.code == c } ?: throw ProtocolException("invalid stream close reason")
    }
}

/** One message on a bridge stream. [toString] never prints stream bytes. */
sealed class StreamMessage {
    object Open : StreamMessage() {
        override fun toString() = "Open"
    }

    class Data(val bytes: ByteArray) : StreamMessage() {
        override fun toString() = "Data(len=${bytes.size})"
    }

    class Close(val reason: StreamCloseReason) : StreamMessage() {
        override fun toString() = "Close($reason)"
    }

    class Credit(val bytes: Int) : StreamMessage() {
        override fun toString() = "Credit($bytes)"
    }
}

object StreamWire {
    /** Largest DATA body; matches Rust `MAX_STREAM_CHUNK`. */
    const val MAX_CHUNK = 64 * 1024

    /** Bytes a sender may transmit on a fresh stream before it needs fresh credit. */
    const val INITIAL_WINDOW = 512 * 1024

    /** stream_id 0 is reserved. */
    const val MIN_STREAM_ID = 1L

    fun encode(message: StreamMessage): ByteArray = when (message) {
        is StreamMessage.Open -> byteArrayOf(StreamOp.Open.code.toByte())
        is StreamMessage.Data -> {
            if (message.bytes.isEmpty()) throw ProtocolException("empty stream chunk")
            if (message.bytes.size > MAX_CHUNK) throw ProtocolException("stream chunk too large")
            ByteArray(1 + message.bytes.size).also {
                it[0] = StreamOp.Data.code.toByte()
                message.bytes.copyInto(it, 1)
            }
        }
        is StreamMessage.Close -> byteArrayOf(StreamOp.Close.code.toByte(), message.reason.code.toByte())
        is StreamMessage.Credit -> {
            if (message.bytes <= 0 || message.bytes > INITIAL_WINDOW) {
                throw ProtocolException("invalid stream credit")
            }
            ByteBuffer.allocate(5).order(ByteOrder.LITTLE_ENDIAN)
                .put(StreamOp.Credit.code.toByte())
                .putInt(message.bytes)
                .array()
        }
    }

    fun decode(payload: ByteArray): StreamMessage {
        if (payload.isEmpty()) throw ProtocolException("empty stream payload")
        return when (StreamOp.fromCode(payload[0].toInt() and 0xFF)) {
            StreamOp.Open -> {
                if (payload.size != 1) throw ProtocolException("trailing bytes")
                StreamMessage.Open
            }
            StreamOp.Data -> {
                val len = payload.size - 1
                if (len <= 0) throw ProtocolException("empty stream chunk")
                if (len > MAX_CHUNK) throw ProtocolException("stream chunk too large")
                StreamMessage.Data(payload.copyOfRange(1, payload.size))
            }
            StreamOp.Close -> {
                if (payload.size != 2) throw ProtocolException("trailing bytes")
                StreamMessage.Close(StreamCloseReason.fromCode(payload[1].toInt() and 0xFF))
            }
            StreamOp.Credit -> {
                if (payload.size != 5) throw ProtocolException("trailing bytes")
                val n = ByteBuffer.wrap(payload, 1, 4).order(ByteOrder.LITTLE_ENDIAN).int
                if (n <= 0 || n > INITIAL_WINDOW) throw ProtocolException("invalid stream credit")
                StreamMessage.Credit(n)
            }
        }
    }

    fun frame(streamId: Long, message: StreamMessage): Frame {
        if (streamId < MIN_STREAM_ID) throw ProtocolException("empty bridge stream id")
        return Frame(FrameKind.Stream, streamId, encode(message))
    }

    /** Returns the ADB connection id paired with the decoded message. */
    fun fromFrame(frame: Frame): Pair<Long, StreamMessage> {
        if (frame.kind != FrameKind.Stream) throw ProtocolException("not a stream frame")
        if (frame.streamId < MIN_STREAM_ID) throw ProtocolException("empty bridge stream id")
        return frame.streamId to decode(frame.payload)
    }
}

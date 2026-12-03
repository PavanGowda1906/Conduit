package com.conduit.companion

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

/** Lossless ADB bridge stream codec; the golden vector is shared with the Rust crate. */
class StreamWireTest {
    private fun hex(b: ByteArray) = b.joinToString("") { "%02x".format(it) }

    @Test
    fun `every op round trips`() {
        val messages = listOf(
            StreamMessage.Open,
            StreamMessage.Data(byteArrayOf(1, 2, 3, 4)),
            StreamMessage.Close(StreamCloseReason.Normal),
            StreamMessage.Close(StreamCloseReason.NotArmed),
            StreamMessage.Credit(64 * 1024),
        )
        for (m in messages) {
            val frame = StreamWire.frame(7, m)
            assertEquals(FrameKind.Stream, frame.kind)
            assertEquals(7L, frame.streamId)
            val (id, back) = StreamWire.fromFrame(frame)
            assertEquals(7L, id)
            assertEquals(m::class, back::class)
            when (m) {
                is StreamMessage.Data -> assertEquals(hex(m.bytes), hex((back as StreamMessage.Data).bytes))
                is StreamMessage.Close -> assertEquals(m.reason, (back as StreamMessage.Close).reason)
                is StreamMessage.Credit -> assertEquals(m.bytes, (back as StreamMessage.Credit).bytes)
                is StreamMessage.Open -> {}
            }
        }
    }

    @Test
    fun `max chunk is accepted and one more byte is not`() {
        val ok = StreamMessage.Data(ByteArray(StreamWire.MAX_CHUNK) { 0xAB.toByte() })
        assertEquals(StreamWire.MAX_CHUNK, (StreamWire.decode(StreamWire.encode(ok)) as StreamMessage.Data).bytes.size)
        assertThrows(ProtocolException::class.java) {
            StreamWire.encode(StreamMessage.Data(ByteArray(StreamWire.MAX_CHUNK + 1)))
        }
        val oversized = ByteArray(StreamWire.MAX_CHUNK + 2).also { it[0] = StreamOp.Data.code.toByte() }
        assertThrows(ProtocolException::class.java) { StreamWire.decode(oversized) }
    }

    @Test
    fun `empty data is rejected so eof cannot be faked`() {
        assertThrows(ProtocolException::class.java) { StreamWire.encode(StreamMessage.Data(ByteArray(0))) }
        assertThrows(ProtocolException::class.java) {
            StreamWire.decode(byteArrayOf(StreamOp.Data.code.toByte()))
        }
    }

    @Test
    fun `credit must be non zero and within the window`() {
        assertThrows(ProtocolException::class.java) { StreamWire.encode(StreamMessage.Credit(0)) }
        assertThrows(ProtocolException::class.java) { StreamWire.encode(StreamMessage.Credit(-1)) }
        assertThrows(ProtocolException::class.java) {
            StreamWire.encode(StreamMessage.Credit(StreamWire.INITIAL_WINDOW + 1))
        }
        val tooBig = byteArrayOf(StreamOp.Credit.code.toByte(), 0, 0, 9, 0)
        assertThrows(ProtocolException::class.java) { StreamWire.decode(tooBig) }
    }

    @Test
    fun `unknown op and zero stream id are rejected`() {
        assertThrows(ProtocolException::class.java) { StreamWire.decode(byteArrayOf(0)) }
        assertThrows(ProtocolException::class.java) { StreamWire.decode(byteArrayOf(5)) }
        assertThrows(ProtocolException::class.java) { StreamWire.frame(0, StreamMessage.Open) }
        val zero = Frame(FrameKind.Stream, 0, byteArrayOf(StreamOp.Open.code.toByte()))
        assertThrows(ProtocolException::class.java) { StreamWire.fromFrame(zero) }
    }

    @Test
    fun `trailing bytes and wrong kind are rejected`() {
        assertThrows(ProtocolException::class.java) {
            StreamWire.decode(byteArrayOf(StreamOp.Open.code.toByte(), 0))
        }
        assertThrows(ProtocolException::class.java) {
            StreamWire.decode(byteArrayOf(StreamOp.Close.code.toByte(), 0, 9))
        }
        val media = Frame(FrameKind.Media, 1, byteArrayOf(StreamOp.Open.code.toByte()))
        assertThrows(ProtocolException::class.java) { StreamWire.fromFrame(media) }
    }

    @Test
    fun `invalid close reason is rejected`() {
        assertThrows(ProtocolException::class.java) {
            StreamWire.decode(byteArrayOf(StreamOp.Close.code.toByte(), 6))
        }
    }

    /** Stream bytes must never reach a log or a crash report. */
    @Test
    fun `toString redacts stream bytes`() {
        val text = StreamMessage.Data("password hunter2".toByteArray()).toString()
        assertEquals("Data(len=16)", text)
        assertTrue(!text.contains("hunter2"))
    }

    @Test
    fun `frame kind code matches rust`() {
        assertEquals(16, FrameKind.Stream.code)
        assertEquals(FrameKind.Stream, FrameKind.fromCode(16))
    }

    /** Same vector the Rust `stream::tests::stream_golden_bytes` test checks. */
    @Test
    fun `golden bytes`() {
        val wire = listOf(
            1L to StreamMessage.Open,
            1L to StreamMessage.Data(byteArrayOf(0xDE.toByte(), 0xAD.toByte(), 0xBE.toByte(), 0xEF.toByte())),
            1L to StreamMessage.Credit(StreamWire.INITIAL_WINDOW),
            2L to StreamMessage.Close(StreamCloseReason.NotArmed),
        ).fold(ByteArray(0)) { acc, (id, m) -> acc + ProtocolCodec.encode(StreamWire.frame(id, m)) }
        val golden = File("../../crates/conduit-protocol/testdata/stream_frames.hex").readText().trim()
        assertNotEquals("", golden)
        assertEquals(golden, hex(wire))
    }
}

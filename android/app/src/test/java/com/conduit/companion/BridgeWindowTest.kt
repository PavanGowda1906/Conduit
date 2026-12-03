package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Credit accounting on the phone; mirrors the Rust `bridge::SendWindow` / `RecvWindow` tests. */
class BridgeWindowTest {
    @Test
    fun `send window starts full and is capped to one chunk`() {
        val w = BridgeSendWindow()
        assertEquals(StreamWire.INITIAL_WINDOW, w.availableBytes)
        assertEquals(StreamWire.MAX_CHUNK, w.awaitAllowance())
    }

    @Test
    fun `send window empties and resumes on credit`() {
        val w = BridgeSendWindow()
        repeat(StreamWire.INITIAL_WINDOW / StreamWire.MAX_CHUNK) { assertTrue(w.consume(StreamWire.MAX_CHUNK)) }
        assertEquals(0, w.availableBytes)
        assertTrue(w.grant(1024))
        assertEquals(1024, w.awaitAllowance())
    }

    @Test
    fun `overspending is refused`() {
        val w = BridgeSendWindow()
        assertFalse(w.consume(StreamWire.INITIAL_WINDOW + 1))
        assertFalse(w.consume(-1))
        assertEquals(StreamWire.INITIAL_WINDOW, w.availableBytes)
    }

    /** The 512 KiB ceiling: the Mac can only ever return credit the phone already spent. */
    @Test
    fun `credit above the initial window is rejected`() {
        val w = BridgeSendWindow()
        assertFalse("window is already full", w.grant(1))
        assertTrue(w.consume(StreamWire.MAX_CHUNK))
        assertFalse(w.grant(StreamWire.MAX_CHUNK + 1))
        assertFalse(w.grant(0))
        assertFalse(w.grant(-5))
        assertFalse(w.grant(Int.MAX_VALUE))
        assertTrue(w.grant(StreamWire.MAX_CHUNK))
        assertEquals(StreamWire.INITIAL_WINDOW, w.availableBytes)
    }

    @Test
    fun `a waiting sender wakes on credit and on close`() {
        val w = BridgeSendWindow()
        repeat(StreamWire.INITIAL_WINDOW / StreamWire.MAX_CHUNK) { w.consume(StreamWire.MAX_CHUNK) }
        var got = -1
        val waiter = Thread { got = w.awaitAllowance() }.apply { start() }
        Thread.sleep(100)
        assertTrue("sender must block with no credit", waiter.isAlive)
        w.grant(4096)
        waiter.join(2_000)
        assertEquals(4096, got)

        w.consume(4096)
        var afterClose = -1
        val closer = Thread { afterClose = w.awaitAllowance() }.apply { start() }
        Thread.sleep(100)
        w.close()
        closer.join(2_000)
        assertEquals(0, afterClose)
    }

    @Test
    fun `recv window grants only after half the window drains`() {
        val r = BridgeRecvWindow()
        r.recordDrained(StreamWire.MAX_CHUNK)
        assertNull(r.takeGrant())
        r.recordDrained(BridgeRecvWindow.GRANT_THRESHOLD)
        val g = r.takeGrant()
        assertTrue(g != null && g >= BridgeRecvWindow.GRANT_THRESHOLD && g <= StreamWire.INITIAL_WINDOW)
        assertNull("counter resets after granting", r.takeGrant())
    }

    /** Every grant the phone can produce is encodable, so a stream never wedges. */
    @Test
    fun `every grant fits the wire format`() {
        val r = BridgeRecvWindow()
        repeat(64) {
            r.recordDrained(StreamWire.MAX_CHUNK)
            r.takeGrant()?.let { StreamWire.encode(StreamMessage.Credit(it)) }
        }
        r.recordDrained(StreamWire.INITIAL_WINDOW * 4)
        val g = r.takeGrant()
        assertEquals(StreamWire.INITIAL_WINDOW, g)
        StreamWire.encode(StreamMessage.Credit(g!!))
    }
}

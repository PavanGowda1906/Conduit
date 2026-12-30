package com.conduit.companion

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

class NotificationCodecTest {
    private fun hex(b: ByteArray) = b.joinToString("") { "%02x".format(it) }

    private fun sample() = NotificationRecord(
        key = "0|com.example.chat|-559038737|thread:42|10123",
        packageName = "com.example.chat",
        appLabel = "Chat",
        id = 0xDEADBEEF.toInt(),
        tag = "thread:42",
        postTimeMs = 1_700_000_000_123L,
        isOngoing = false,
        isSensitive = true,
        title = "Ana",
        text = "Code 482913",
        actions = listOf(NotificationAction(0, "Reply", true), NotificationAction(1, "Mark read", false)),
    )

    /** Same vector the Rust `notif::tests::record_golden_bytes` test checks. */
    @Test
    fun recordMatchesRustGoldenBytes() {
        val golden = File("../../crates/conduit-protocol/testdata/notification_record.hex").readText().trim()
        assertEquals(golden, hex(NotificationCodec.encodeRecord(sample())))
    }

    /** Bit 3 marks a silent row; matches Rust `silent_flag_is_bit3_and_roundtrips`. */
    @Test
    fun silentFlagIsBit3AndMovesNothingElse() {
        val plain = NotificationCodec.encodeRecord(sample())
        val silent = NotificationCodec.encodeRecord(sample().copy(isSilent = true))
        assertEquals(plain.size, silent.size)
        val diff = plain.indices.filter { plain[it] != silent[it] }
        assertEquals(1, diff.size)
        assertEquals(0x08, (plain[diff[0]].toInt() xor silent[diff[0]].toInt()) and 0xFF)
    }

    /** Bit 4 marks an alerting post (R-14); matches Rust `FLAG_ALERTING`. Same size, one bit. */
    @Test
    fun alertingFlagIsBit4AndMovesNothingElse() {
        val plain = NotificationCodec.encodeRecord(sample())
        val alerting = NotificationCodec.encodeRecord(sample().copy(isAlerting = true))
        assertEquals(plain.size, alerting.size)
        val diff = plain.indices.filter { plain[it] != alerting[it] }
        assertEquals(1, diff.size)
        assertEquals(0x10, (plain[diff[0]].toInt() xor alerting[diff[0]].toInt()) and 0xFF)
    }

    /** Bit 5 marks the phone's own call; matches Rust `FLAG_CALL`. */
    @Test
    fun callFlagIsBit5AndMovesNothingElse() {
        val plain = NotificationCodec.encodeRecord(sample())
        val call = NotificationCodec.encodeRecord(sample().copy(isCall = true))
        assertEquals(plain.size, call.size)
        val diff = plain.indices.filter { plain[it] != call[it] }
        assertEquals(1, diff.size)
        assertEquals(0x20, (plain[diff[0]].toInt() xor call[diff[0]].toInt()) and 0xFF)
    }

    @Test
    fun refSnapshotPermissionsAndListenerEncodings() {
        val ref = NotificationCodec.encodeRef(NotificationRef("k", "a.b", -1, null))
        assertArrayEquals(byteArrayOf(1, 0, 'k'.code.toByte(), 3, 0, 'a'.code.toByte(), '.'.code.toByte(), 'b'.code.toByte(), -1, -1, -1, -1, 0), ref)

        assertArrayEquals(byteArrayOf(0, 0, 0), NotificationCodec.encodeSnapshot(NotificationSnapshot(false, emptyList())))
        val snap = NotificationCodec.encodeSnapshot(NotificationSnapshot(true, listOf(sample(), sample())))
        val one = NotificationCodec.encodeRecord(sample())
        assertArrayEquals(byteArrayOf(1, 2, 0) + one + one, snap)

        assertArrayEquals(byteArrayOf(1, 0, 1, 0), NotificationCodec.encodePermissions(PermissionsState(true, false, true, false)))
        assertArrayEquals(byteArrayOf(1), NotificationCodec.encodeEvent(NotificationEvent.ListenerState(true)))
        assertEquals("notif.removed", NotificationEvent.Removed(sample().ref).topic)
    }

    @Test
    fun snapshotIsCappedAtListLimit() {
        val many = List(NotificationCodec.MAX_LIST_LEN + 5) { sample() }
        val bytes = NotificationCodec.encodeSnapshot(NotificationSnapshot(true, many))
        assertEquals(NotificationCodec.MAX_LIST_LEN, (bytes[1].toInt() and 0xFF) or ((bytes[2].toInt() and 0xFF) shl 8))
    }

    @Test
    fun freeTextIsClampedAtCodePointBoundaries() {
        assertEquals("ab", Utf8.truncate("abc", 2))
        // "é" is 2 bytes; cutting at 2 must not split it.
        assertEquals("a", Utf8.truncate("aé", 2))
        // Emoji is 4 bytes (surrogate pair).
        assertEquals("x", Utf8.truncate("x😀", 4))
        val long = "😀".repeat(2000)
        val r = NotificationCodec.record("k", "a.b", "L", 1, null, 0, false, false, long, long, emptyList())
        assertTrue(Utf8.length(r.title) <= NotificationCodec.MAX_TITLE_LEN)
        assertTrue(Utf8.length(r.text) <= NotificationCodec.MAX_BODY_LEN)
        assertTrue(r.text.endsWith("😀"))
        NotificationCodec.encodeRecord(r) // must not throw
    }

    @Test
    fun oversizedKeyIsRejectedNotTruncated() {
        val bad = sample().copy(key = "k".repeat(NotificationCodec.MAX_KEY_LEN + 1))
        assertThrows(ProtocolException::class.java) { NotificationCodec.encodeRecord(bad) }
    }

    @Test
    fun decodesRequestsAndRejectsMalformed() {
        assertEquals("ab", NotificationCodec.decodeKeyRequest(byteArrayOf(2, 0, 'a'.code.toByte(), 'b'.code.toByte())))
        assertEquals("k" to "hi", NotificationCodec.decodeReplyRequest(byteArrayOf(1, 0, 'k'.code.toByte(), 2, 0, 'h'.code.toByte(), 'i'.code.toByte())))
        assertEquals("ab" to 3, NotificationCodec.decodeActionRequest(byteArrayOf(2, 0, 'a'.code.toByte(), 'b'.code.toByte(), 3)))

        assertThrows(ProtocolException::class.java) { NotificationCodec.decodeKeyRequest(byteArrayOf(0, 0)) }
        assertThrows(ProtocolException::class.java) { NotificationCodec.decodeKeyRequest(byteArrayOf(2, 0, 'a'.code.toByte())) }
        assertThrows(ProtocolException::class.java) { NotificationCodec.decodeKeyRequest(byteArrayOf(1, 0, 'a'.code.toByte(), 9)) }
        assertThrows(ProtocolException::class.java) { NotificationCodec.decodeReplyRequest(byteArrayOf(1, 0, 'k'.code.toByte(), 1, 0, ' '.code.toByte())) }
        assertThrows(ProtocolException::class.java) { NotificationCodec.decodeKeyRequest(byteArrayOf(1, 0, 0xC3.toByte())) }
    }

    @Test
    fun toStringNeverContainsContent() {
        val s = sample().toString() + NotificationEvent.Added(sample()).toString()
        assertFalse(s, s.contains("482913") || s.contains("Ana") || s.contains("Reply"))
    }
}

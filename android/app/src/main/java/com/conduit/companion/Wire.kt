package com.conduit.companion

import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.charset.CharacterCodingException
import java.nio.charset.StandardCharsets

/** Little-endian writer matching Rust `conduit-protocol::wire`. */
class WireWriter(initial: Int = 64) {
    private val out = ByteArrayOutputStream(initial)
    private val scratch = ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN)

    fun bytes(): ByteArray = out.toByteArray()
    val size: Int get() = out.size()

    fun u8(v: Int) = apply { out.write(v and 0xFF) }
    fun bool(v: Boolean) = u8(if (v) 1 else 0)
    fun u16(v: Int) = apply { scratch.clear(); scratch.putShort(v.toShort()); out.write(scratch.array(), 0, 2) }
    fun i16(v: Int) = u16(v)
    fun u32(v: Long) = apply { scratch.clear(); scratch.putInt(v.toInt()); out.write(scratch.array(), 0, 4) }
    fun u64(v: Long) = apply { scratch.clear(); scratch.putLong(v); out.write(scratch.array(), 0, 8) }
    fun i64(v: Long) = u64(v)

    fun string(s: String, max: Int) = apply {
        val b = s.toByteArray(StandardCharsets.UTF_8)
        if (b.size > max || b.size > 0xFFFF) throw ProtocolException("string too long")
        u16(b.size)
        out.write(b)
    }

    /** `u32` length-prefixed bytes. */
    fun blob(b: ByteArray, max: Int) = apply {
        if (b.size > max) throw PayloadTooLargeException()
        u32(b.size.toLong())
        out.write(b)
    }
}

/** Bounds-checked little-endian reader; every malformed input throws [ProtocolException]. */
class WireReader(body: ByteArray) {
    private val buf: ByteBuffer = ByteBuffer.wrap(body).order(ByteOrder.LITTLE_ENDIAN)

    private fun need(n: Int) {
        if (buf.remaining() < n) throw ProtocolException("truncated")
    }

    fun u8(): Int { need(1); return buf.get().toInt() and 0xFF }
    fun bool(): Boolean = when (u8()) { 0 -> false; 1 -> true; else -> throw ProtocolException("invalid bool") }
    fun u16(): Int { need(2); return buf.short.toInt() and 0xFFFF }
    fun i16(): Int { need(2); return buf.short.toInt() }
    fun u32(): Long { need(4); return buf.int.toLong() and 0xFFFFFFFFL }
    fun u64(): Long { need(8); return buf.long }

    fun string(max: Int): String {
        val len = u16()
        if (len > max) throw ProtocolException("string too long")
        need(len)
        val slice = buf.slice().limit(len) as ByteBuffer
        buf.position(buf.position() + len)
        return try {
            StandardCharsets.UTF_8.newDecoder().decode(slice).toString()
        } catch (_: CharacterCodingException) {
            throw ProtocolException("invalid utf-8")
        }
    }

    /** `u32` length-prefixed bytes as a read-only view (no copy). */
    fun blob(max: Int): ByteBuffer {
        val len = u32()
        if (len > max) throw PayloadTooLargeException()
        need(len.toInt())
        val slice = (buf.slice().limit(len.toInt()) as ByteBuffer).asReadOnlyBuffer()
        buf.position(buf.position() + len.toInt())
        return slice
    }

    /** Everything not read yet (an RPC body after its method name). */
    fun hasRemaining(): Boolean = buf.hasRemaining()

    fun rest(): ByteArray = ByteArray(buf.remaining()).also { buf.get(it) }

    fun finish() {
        if (buf.hasRemaining()) throw ProtocolException("trailing bytes")
    }
}

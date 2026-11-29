package com.conduit.companion

import java.io.EOFException
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.charset.StandardCharsets
import java.security.MessageDigest
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec

/** Wire-compatible with the Rust `conduit-protocol` crate. All integers are little-endian. */
class ProtocolException(message: String) : IOException(message)

enum class FrameKind(val code: Int) {
    AuthHello(1), AuthChallenge(2), AuthOk(3), AuthErr(4),
    Ping(5), Pong(6), RpcRequest(7), RpcResponse(8), Push(9);

    companion object {
        fun fromCode(code: Int): FrameKind =
            entries.firstOrNull { it.code == code } ?: throw ProtocolException("unknown frame kind $code")
    }
}

class Frame(
    val kind: FrameKind,
    val streamId: Long = 0,
    val payload: ByteArray = ByteArray(0),
    val flags: Int = 0,
)

object ProtocolCodec {
    const val MAGIC = 0x4332
    const val HEADER_LEN = 12
    /** Fits an 8 MiB clipboard image plus its MIME type; matches Rust `MAX_PAYLOAD`. */
    const val MAX_PAYLOAD = 9 * 1024 * 1024

    fun encode(frame: Frame): ByteArray {
        if (frame.payload.size > MAX_PAYLOAD) throw ProtocolException("payload too large")
        val buf = ByteBuffer.allocate(HEADER_LEN + frame.payload.size).order(ByteOrder.LITTLE_ENDIAN)
        buf.putShort(MAGIC.toShort())
        buf.put(frame.flags.toByte())
        buf.put(frame.kind.code.toByte())
        buf.putInt(frame.streamId.toInt())
        buf.putInt(frame.payload.size)
        buf.put(frame.payload)
        return buf.array()
    }

    fun writeFrame(out: OutputStream, frame: Frame) {
        out.write(encode(frame))
        out.flush()
    }

    /** Writes one frame whose payload is the concatenation of [parts], without joining them first. */
    fun writeFrameParts(out: OutputStream, kind: FrameKind, streamId: Long, parts: List<ByteArray>) {
        val len = parts.sumOf { it.size.toLong() }
        if (len > MAX_PAYLOAD) throw ProtocolException("payload too large")
        val head = ByteBuffer.allocate(HEADER_LEN).order(ByteOrder.LITTLE_ENDIAN)
        head.putShort(MAGIC.toShort())
        head.put(0)
        head.put(kind.code.toByte())
        head.putInt(streamId.toInt())
        head.putInt(len.toInt())
        out.write(head.array())
        for (p in parts) out.write(p)
        out.flush()
    }

    /** Reads one frame; [maxPayload] bounds allocation (use a small cap before auth completes). */
    fun readFrame(input: InputStream, maxPayload: Int = MAX_PAYLOAD): Frame {
        val head = ByteArray(HEADER_LEN)
        readFully(input, head)
        val buf = ByteBuffer.wrap(head).order(ByteOrder.LITTLE_ENDIAN)
        val magic = buf.short.toInt() and 0xFFFF
        if (magic != MAGIC) throw ProtocolException("bad magic 0x%04x".format(magic))
        val flags = buf.get().toInt() and 0xFF
        val kind = FrameKind.fromCode(buf.get().toInt() and 0xFF)
        val streamId = buf.int.toLong() and 0xFFFFFFFFL
        val len = buf.int
        if (len < 0 || len > maxPayload || len > MAX_PAYLOAD) throw ProtocolException("payload too large")
        val payload = ByteArray(len)
        readFully(input, payload)
        return Frame(kind, streamId, payload, flags)
    }

    private fun readFully(input: InputStream, dst: ByteArray) {
        var off = 0
        while (off < dst.size) {
            val n = input.read(dst, off, dst.size - off)
            if (n < 0) throw EOFException("connection closed")
            off += n
        }
    }
}

/** Server side of the mutual challenge-response handshake (see Rust `auth.rs`). */
object Auth {
    const val VERSION = 1
    const val NONCE_LEN = 16
    const val MAC_LEN = 32
    const val FLAG_PROOF = 0x01
    const val MIN_SECRET_LEN = 16
    const val ERR_BAD_VERSION = 1
    const val ERR_BAD_PROOF = 2
    const val ERR_MALFORMED = 3

    private val CTX_C2S = "conduit-c2s".toByteArray(StandardCharsets.US_ASCII)
    private val CTX_S2C = "conduit-s2c".toByteArray(StandardCharsets.US_ASCII)

    private fun mac(secret: ByteArray, ctx: ByteArray, cn: ByteArray, sn: ByteArray): ByteArray {
        val m = Mac.getInstance("HmacSHA256")
        m.init(SecretKeySpec(secret, "HmacSHA256"))
        m.update(ctx)
        m.update(cn)
        m.update(sn)
        return m.doFinal()
    }

    fun clientProof(secret: ByteArray, cn: ByteArray, sn: ByteArray) = mac(secret, CTX_C2S, cn, sn)
    fun serverProof(secret: ByteArray, cn: ByteArray, sn: ByteArray) = mac(secret, CTX_S2C, cn, sn)

    fun errFrame(code: Int) = Frame(FrameKind.AuthErr, 0, byteArrayOf(code.toByte()))
}

class ServerHandshake(private val secret: ByteArray, private val serverNonce: ByteArray) {
    private var clientNonce: ByteArray? = null

    init {
        require(secret.size >= Auth.MIN_SECRET_LEN) { "session secret too short" }
        require(serverNonce.size == Auth.NONCE_LEN) { "bad nonce" }
    }

    /** Returns the AUTH_CHALLENGE frame. */
    fun onHello(frame: Frame): Frame {
        if (frame.kind != FrameKind.AuthHello || frame.flags and Auth.FLAG_PROOF != 0) {
            throw AuthException(Auth.ERR_MALFORMED, "unexpected frame")
        }
        if (frame.payload.size != 1 + Auth.NONCE_LEN) throw AuthException(Auth.ERR_MALFORMED, "bad hello")
        val version = frame.payload[0].toInt() and 0xFF
        if (version != Auth.VERSION) throw AuthException(Auth.ERR_BAD_VERSION, "unsupported version $version")
        clientNonce = frame.payload.copyOfRange(1, 1 + Auth.NONCE_LEN)
        return Frame(FrameKind.AuthChallenge, 0, serverNonce)
    }

    /** Verifies the client proof in constant time; returns the AUTH_OK frame. */
    fun onProof(frame: Frame): Frame {
        val cn = clientNonce
        if (cn == null || frame.kind != FrameKind.AuthHello || frame.flags and Auth.FLAG_PROOF == 0) {
            throw AuthException(Auth.ERR_MALFORMED, "unexpected frame")
        }
        if (frame.payload.size != Auth.MAC_LEN) throw AuthException(Auth.ERR_MALFORMED, "bad proof")
        val expected = Auth.clientProof(secret, cn, serverNonce)
        if (!MessageDigest.isEqual(expected, frame.payload)) throw AuthException(Auth.ERR_BAD_PROOF, "bad proof")
        return Frame(FrameKind.AuthOk, 0, Auth.serverProof(secret, cn, serverNonce))
    }
}

class AuthException(val code: Int, message: String) : IOException(message)

/** RPC / push / hello payload codecs. Strings are u16-length-prefixed UTF-8. */
object Rpc {
    const val METHOD_SYS_HELLO = "sys.hello"
    const val STATUS_OK = 200
    const val STATUS_BAD_REQUEST = 400
    const val STATUS_FORBIDDEN = 403
    const val STATUS_NOT_FOUND = 404
    const val STATUS_CONFLICT = 409
    const val STATUS_GONE = 410
    const val STATUS_PAYLOAD_TOO_LARGE = 413
    const val STATUS_RANGE_NOT_SATISFIABLE = 416
    const val STATUS_INTERNAL = 500
    const val STATUS_UNAVAILABLE = 503
    const val STATUS_INSUFFICIENT_STORAGE = 507
    const val MAX_NAME_LEN = 128
    const val MAX_TEXT_LEN = 256

    class Request(val id: Long, val method: String, val body: ByteArray)

    fun parseRequest(frame: Frame): Request {
        if (frame.kind != FrameKind.RpcRequest) throw ProtocolException("not an rpc request")
        val buf = ByteBuffer.wrap(frame.payload).order(ByteOrder.LITTLE_ENDIAN)
        val method = readString(buf, MAX_NAME_LEN)
        val body = ByteArray(buf.remaining())
        buf.get(body)
        return Request(frame.streamId, method, body)
    }

    fun response(id: Long, status: Int, body: ByteArray = ByteArray(0)): Frame {
        val buf = ByteBuffer.allocate(2 + body.size).order(ByteOrder.LITTLE_ENDIAN)
        buf.putShort(status.toShort())
        buf.put(body)
        return Frame(FrameKind.RpcResponse, id, buf.array())
    }

    fun push(topic: String, body: ByteArray = ByteArray(0)): Frame {
        val t = encodeString(topic, MAX_NAME_LEN)
        return Frame(FrameKind.Push, 0, t + body)
    }

    fun encodeHello(sdkInt: Int, appVersion: String, deviceModel: String): ByteArray {
        val head = ByteBuffer.allocate(5).order(ByteOrder.LITTLE_ENDIAN)
        head.put(Auth.VERSION.toByte())
        head.putInt(sdkInt)
        return head.array() + encodeString(appVersion, MAX_TEXT_LEN) + encodeString(deviceModel, MAX_TEXT_LEN)
    }

    private fun encodeString(s: String, max: Int): ByteArray {
        var bytes = s.toByteArray(StandardCharsets.UTF_8)
        if (bytes.size > max) bytes = bytes.copyOf(max) // callers pass bounded text; truncate defensively
        val buf = ByteBuffer.allocate(2 + bytes.size).order(ByteOrder.LITTLE_ENDIAN)
        buf.putShort(bytes.size.toShort())
        buf.put(bytes)
        return buf.array()
    }

    private fun readString(buf: ByteBuffer, max: Int): String {
        if (buf.remaining() < 2) throw ProtocolException("truncated")
        val len = buf.short.toInt() and 0xFFFF
        if (len > max || len > buf.remaining()) throw ProtocolException("bad string length")
        val bytes = ByteArray(len)
        buf.get(bytes)
        return String(bytes, StandardCharsets.UTF_8)
    }
}

package com.conduit.companion

import java.io.EOFException
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.charset.StandardCharsets
import java.security.MessageDigest
import java.util.Arrays
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec

/** Wire-compatible with the Rust `conduit-protocol` crate. All integers are little-endian. */
class ProtocolException(message: String) : IOException(message)

enum class FrameKind(val code: Int) {
    AuthHello(1), AuthChallenge(2), AuthOk(3), AuthErr(4),
    Ping(5), Pong(6), RpcRequest(7), RpcResponse(8), Push(9),
    PairHello(10), PairChallenge(11), PairConfirm(12), PairOk(13), PairErr(14),
    /** Phone -> Mac H.264 access unit (`MediaWire`), sealed like every post-auth frame. */
    Media(15),
    /** Lossless bidirectional ADB bridge bytes (`StreamWire`); never dropped, paced by credits. */
    Stream(16);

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
    /** Post-auth wire payload ceiling: plaintext plus the Poly1305 tag. */
    const val MAX_WIRE_PAYLOAD = MAX_PAYLOAD + AeadSession.TAG_LEN

    fun encode(frame: Frame): ByteArray {
        if (frame.payload.size > MAX_PAYLOAD) throw ProtocolException("payload too large")
        val head = headerBytes(frame.flags, frame.kind, frame.streamId, frame.payload.size)
        return head + frame.payload
    }

    /** Builds the exact 12-byte wire header. Encrypted frames pass `plaintext + 16`. */
    fun headerBytes(flags: Int, kind: FrameKind, streamId: Long, payloadLen: Int): ByteArray {
        val head = ByteArray(HEADER_LEN)
        writeHeader(head, flags, kind, streamId, payloadLen)
        return head
    }

    /** Writes the 12-byte header into `out[0 until HEADER_LEN]`. */
    fun writeHeader(out: ByteArray, flags: Int, kind: FrameKind, streamId: Long, payloadLen: Int) {
        if (payloadLen < 0 || payloadLen > MAX_WIRE_PAYLOAD) throw ProtocolException("payload too large")
        val head = ByteBuffer.wrap(out, 0, HEADER_LEN).order(ByteOrder.LITTLE_ENDIAN)
        head.putShort(MAGIC.toShort())
        head.put(flags.toByte())
        head.put(kind.code.toByte())
        head.putInt(streamId.toInt())
        head.putInt(payloadLen)
    }

    fun writeFrame(out: OutputStream, frame: Frame) {
        out.write(encode(frame))
        out.flush()
    }

    /** Writes one encrypted post-auth frame. */
    fun writeEncrypted(out: OutputStream, session: AeadSession, frame: Frame) {
        out.write(session.sealFrame(frame))
        out.flush()
    }

    /** Writes one encrypted frame whose payload is the concatenation of [parts]. */
    fun writeEncryptedParts(
        out: OutputStream,
        session: AeadSession,
        kind: FrameKind,
        streamId: Long,
        parts: List<ByteArray>,
    ) {
        out.write(session.sealFrameParts(kind, streamId, parts))
        out.flush()
    }

    /** Writes one plaintext frame (handshake only). */
    fun writeFrameParts(out: OutputStream, kind: FrameKind, streamId: Long, parts: List<ByteArray>) {
        val len = parts.sumOf { it.size.toLong() }
        if (len > MAX_PAYLOAD) throw ProtocolException("payload too large")
        out.write(headerBytes(0, kind, streamId, len.toInt()))
        for (p in parts) out.write(p)
        out.flush()
    }

    /** Reads one plaintext frame; [maxPayload] bounds allocation (use a small cap before auth). */
    fun readFrame(input: InputStream, maxPayload: Int = MAX_PAYLOAD): Frame {
        val h = readHead(input)
        if (h.len > maxPayload || h.len > MAX_PAYLOAD) throw ProtocolException("payload too large")
        val payload = ByteArray(h.len)
        readFully(input, payload)
        return Frame(h.kind, h.streamId, payload, h.flags)
    }

    /** Reads one post-auth frame and authenticates it. */
    fun readEncrypted(
        input: InputStream,
        session: AeadSession,
        maxPayload: Int = MAX_PAYLOAD,
    ): Frame {
        val h = readHead(input)
        if (h.len > maxPayload + AeadSession.TAG_LEN || h.len > MAX_WIRE_PAYLOAD) {
            throw ProtocolException("payload too large")
        }
        val payload = ByteArray(h.len)
        readFully(input, payload)
        return session.openFrame(h.raw, payload)
    }

    private class Head(
        val raw: ByteArray,
        val flags: Int,
        val kind: FrameKind,
        val streamId: Long,
        val len: Int,
    )

    private fun readHead(input: InputStream): Head {
        val head = ByteArray(HEADER_LEN)
        readFully(input, head)
        val buf = ByteBuffer.wrap(head).order(ByteOrder.LITTLE_ENDIAN)
        val magic = buf.short.toInt() and 0xFFFF
        if (magic != MAGIC) throw ProtocolException("bad magic 0x%04x".format(magic))
        val flags = buf.get().toInt() and 0xFF
        val kind = FrameKind.fromCode(buf.get().toInt() and 0xFF)
        val streamId = buf.int.toLong() and 0xFFFFFFFFL
        val len = buf.int
        if (len < 0 || len > MAX_WIRE_PAYLOAD) throw ProtocolException("payload too large")
        return Head(head, flags, kind, streamId, len)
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

/** Server side of the v3 mutual challenge-response + P-256 PFS handshake (see Rust `auth.rs`). */
object Auth {
    /** Bumped to 3 for ephemeral P-256 ECDH PFS and transcript-bound HMAC proofs. */
    const val VERSION = 3
    const val NONCE_LEN = 16
    const val MAC_LEN = 32
    const val FLAG_PROOF = 0x01
    const val MIN_SECRET_LEN = 16
    const val ERR_BAD_VERSION = 1
    const val ERR_BAD_PROOF = 2
    const val ERR_MALFORMED = 3
    /** The user disconnected the Mac (or turned Conduit off): retry later, don't re-pair. */
    const val ERR_PAUSED = 4

    private val CTX_C2S = "conduit-v3-c2s".toByteArray(StandardCharsets.US_ASCII)
    private val CTX_S2C = "conduit-v3-s2c".toByteArray(StandardCharsets.US_ASCII)

    private fun mac(
        secret: ByteArray,
        ctx: ByteArray,
        cn: ByteArray,
        sn: ByteArray,
        clientPub: ByteArray,
        serverPub: ByteArray,
        role: SessionRole?,
    ): ByteArray {
        val m = Mac.getInstance("HmacSHA256")
        m.init(SecretKeySpec(secret, "HmacSHA256"))
        m.update(ctx)
        m.update(cn)
        m.update(sn)
        m.update(clientPub)
        m.update(serverPub)
        // Absent role keeps the transcript byte-identical to the pre-role v3 handshake.
        if (role != null) m.update(byteArrayOf(role.code.toByte()))
        return m.doFinal()
    }

    fun clientProof(
        secret: ByteArray,
        cn: ByteArray,
        sn: ByteArray,
        clientPub: ByteArray,
        serverPub: ByteArray,
        role: SessionRole? = null,
    ) = mac(secret, CTX_C2S, cn, sn, clientPub, serverPub, role)

    fun serverProof(
        secret: ByteArray,
        cn: ByteArray,
        sn: ByteArray,
        clientPub: ByteArray,
        serverPub: ByteArray,
        role: SessionRole? = null,
    ) = mac(secret, CTX_S2C, cn, sn, clientPub, serverPub, role)

    fun errFrame(code: Int) = Frame(FrameKind.AuthErr, 0, byteArrayOf(code.toByte()))
}

/**
 * What a Mac session is for, from the optional trailing `AUTH_HELLO` role byte.
 *
 * `Control` sessions carry RPCs, pushes, telemetry and media; `AdbBridge` sessions carry only
 * [FrameKind.Stream] frames for the encrypted ADB bridge. The byte is folded into both proofs,
 * so a role cannot be stripped, added or flipped in flight without failing authentication.
 */
enum class SessionRole(val code: Int) {
    Control(0),
    AdbBridge(1);

    companion object {
        /** Strict: only 0 and 1 exist. Anything else is rejected, never defaulted to Control. */
        fun fromCode(code: Int): SessionRole =
            entries.firstOrNull { it.code == code }
                ?: throw AuthException(Auth.ERR_MALFORMED, "unknown session role $code")
    }
}

class ServerAuthResult(val reply: Frame, val aead: AeadSession)

class ServerHandshake(
    private val secret: ByteArray,
    private val serverNonce: ByteArray,
    private val ephemeral: EcdhP256.KeyPair = EcdhP256.generateKeyPair(),
) {
    private var clientNonce: ByteArray? = null
    private var clientPubBytes: ByteArray? = null
    /** Exactly what the Mac sent: null when no role byte was present. */
    private var declaredRole: SessionRole? = null

    /** The role the Mac declared, defaulting to [SessionRole.Control] when absent. */
    val role: SessionRole
        get() = declaredRole ?: SessionRole.Control

    init {
        require(secret.size >= Auth.MIN_SECRET_LEN) { "session secret too short" }
        require(serverNonce.size == Auth.NONCE_LEN) { "bad nonce" }
    }

    /** Returns the AUTH_CHALLENGE frame (`server_nonce[16] || server_pub[65]`). */
    fun onHello(frame: Frame): Frame {
        if (frame.kind != FrameKind.AuthHello || frame.flags and Auth.FLAG_PROOF != 0) {
            throw AuthException(Auth.ERR_MALFORMED, "unexpected frame")
        }
        if (frame.payload.isEmpty()) throw AuthException(Auth.ERR_MALFORMED, "bad hello")
        val version = frame.payload[0].toInt() and 0xFF
        if (version != Auth.VERSION) throw AuthException(Auth.ERR_BAD_VERSION, "unsupported version $version")
        val base = 1 + Auth.NONCE_LEN + EcdhP256.PUB_KEY_LEN
        // An optional single trailing role byte; anything longer is malformed.
        val role = when (frame.payload.size) {
            base -> null
            base + 1 -> SessionRole.fromCode(frame.payload[base].toInt() and 0xFF)
            else -> throw AuthException(Auth.ERR_MALFORMED, "bad hello")
        }
        val cn = frame.payload.copyOfRange(1, 1 + Auth.NONCE_LEN)
        val cPub = frame.payload.copyOfRange(1 + Auth.NONCE_LEN, base)
        try {
            EcdhP256.validateAndDecodePublicKey(cPub)
        } catch (_: ProtocolException) {
            throw AuthException(Auth.ERR_MALFORMED, "invalid client public key")
        }
        clientNonce = cn
        clientPubBytes = cPub
        declaredRole = role
        return Frame(FrameKind.AuthChallenge, 0, serverNonce + ephemeral.publicBytes)
    }

    /** Verifies the client proof in constant time; returns AUTH_OK plus the forward-secret AEAD session. */
    fun onProof(frame: Frame): ServerAuthResult {
        val cn = clientNonce
        val cPub = clientPubBytes
        if (cn == null || cPub == null || frame.kind != FrameKind.AuthHello || frame.flags and Auth.FLAG_PROOF == 0) {
            throw AuthException(Auth.ERR_MALFORMED, "unexpected frame")
        }
        if (frame.payload.size != Auth.MAC_LEN) throw AuthException(Auth.ERR_MALFORMED, "bad proof")
        val expected = Auth.clientProof(secret, cn, serverNonce, cPub, ephemeral.publicBytes, declaredRole)
        if (!MessageDigest.isEqual(expected, frame.payload)) throw AuthException(Auth.ERR_BAD_PROOF, "bad proof")
        val shared = EcdhP256.agree(ephemeral.privateKey, cPub)
        return try {
            val aead = AeadSession.derive(secret, shared, cn, serverNonce, AeadRole.SERVER)
            val ok = Frame(
                FrameKind.AuthOk,
                0,
                Auth.serverProof(secret, cn, serverNonce, cPub, ephemeral.publicBytes, declaredRole),
            )
            ServerAuthResult(ok, aead)
        } finally {
            Arrays.fill(shared, 0)
            ephemeral.destroy()
        }
    }

    fun destroy() {
        ephemeral.destroy()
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

    /** `sys.hello` capability bit: AUTH_HELLO understands the optional session role byte. */
    const val CAP_SESSION_ROLES = 1 shl 0

    /** `sys.hello` capability bit: AdbBridge sessions and the `adb.bridge.*` calls are served. */
    const val CAP_ADB_BRIDGE = 1 shl 1

    /**
     * Hello with the explicit capability tail (`capabilities u32 | AdbBridgeStatus`), so the Mac
     * never infers support from the version string. Matches Rust `HelloInfo` with `features`.
     */
    fun encodeHello(
        sdkInt: Int,
        appVersion: String,
        deviceModel: String,
        capabilities: Int,
        bridge: AdbBridgeStatus,
    ): ByteArray {
        val caps = ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(capabilities).array()
        return encodeHello(sdkInt, appVersion, deviceModel) + caps + AdbBridgeWire.encodeStatus(bridge)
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

package com.conduit.companion

import java.io.Closeable
import java.io.InputStream
import java.io.OutputStream

/**
 * One authenticated connection from the Mac. Pure JVM so it can be unit-tested over a socket pair.
 * [run] blocks until the peer disconnects, a protocol error occurs, or [close] is called.
 */
class CompanionSession(
    private val secret: ByteArray,
    private val input: InputStream,
    private val output: OutputStream,
    private val helloBody: ByteArray,
    private val nonce: () -> ByteArray,
    private val onAuthenticated: (CompanionSession) -> Unit = {},
    private val backend: NotificationBackend = NotificationBackend.Unavailable,
) : Closeable {
    private val writeLock = Any()

    @Volatile
    var authenticated = false
        private set

    @Volatile
    private var closed = false

    fun run() {
        try {
            handshake()
            authenticated = true
            onAuthenticated(this)
            while (!closed) {
                val frame = ProtocolCodec.readFrame(input)
                when (frame.kind) {
                    FrameKind.Ping -> write(Frame(FrameKind.Pong, frame.streamId))
                    FrameKind.RpcRequest -> handleRpc(frame)
                    FrameKind.Pong, FrameKind.Push, FrameKind.RpcResponse -> Unit
                    else -> throw ProtocolException("unexpected ${frame.kind} after handshake")
                }
            }
        } finally {
            authenticated = false
            close()
        }
    }

    /** Thread-safe; silently dropped unless the session is authenticated. */
    fun sendPush(topic: String, body: ByteArray = ByteArray(0)): Boolean {
        if (!authenticated || closed) return false
        return try {
            write(Rpc.push(topic, body))
            true
        } catch (_: java.io.IOException) {
            false
        }
    }

    /** Live notification push; thread-safe, dropped unless authenticated. */
    fun pushNotification(event: NotificationEvent): Boolean =
        sendPush(event.topic, NotificationCodec.encodeEvent(event))

    override fun close() {
        closed = true
        runCatching { input.close() }
        runCatching { output.close() }
    }

    private fun handshake() {
        val hs = ServerHandshake(secret, nonce())
        try {
            write(hs.onHello(ProtocolCodec.readFrame(input, HANDSHAKE_MAX_PAYLOAD)))
            write(hs.onProof(ProtocolCodec.readFrame(input, HANDSHAKE_MAX_PAYLOAD)))
        } catch (e: AuthException) {
            runCatching { write(Auth.errFrame(e.code)) }
            throw e
        } catch (e: ProtocolException) {
            runCatching { write(Auth.errFrame(Auth.ERR_MALFORMED)) }
            throw e
        }
    }

    private fun handleRpc(frame: Frame) {
        val req = try {
            Rpc.parseRequest(frame)
        } catch (_: ProtocolException) {
            write(Rpc.response(frame.streamId, Rpc.STATUS_BAD_REQUEST))
            return
        }
        val (status, body) = try {
            dispatch(req)
        } catch (_: ProtocolException) {
            Rpc.STATUS_BAD_REQUEST to EMPTY
        } catch (_: RuntimeException) {
            // e.g. SecurityException when the listener is revoked mid-call
            Rpc.STATUS_INTERNAL to EMPTY
        }
        write(Rpc.response(req.id, status, body))
    }

    private fun dispatch(req: Rpc.Request): Pair<Int, ByteArray> = when (req.method) {
        Rpc.METHOD_SYS_HELLO -> Rpc.STATUS_OK to helloBody
        NotificationCodec.METHOD_LIST -> Rpc.STATUS_OK to NotificationCodec.encodeSnapshot(backend.snapshot())
        NotificationCodec.METHOD_REPLY -> {
            val (key, text) = NotificationCodec.decodeReplyRequest(req.body)
            backend.reply(key, text) to EMPTY
        }
        NotificationCodec.METHOD_ACTION -> {
            val (key, index) = NotificationCodec.decodeActionRequest(req.body)
            backend.action(key, index) to EMPTY
        }
        NotificationCodec.METHOD_DISMISS -> backend.dismiss(NotificationCodec.decodeKeyRequest(req.body)) to EMPTY
        NotificationCodec.METHOD_CLEAR -> {
            if (req.body.isNotEmpty()) throw ProtocolException("unexpected body")
            backend.clearAll() to EMPTY
        }
        NotificationCodec.METHOD_PERMISSIONS ->
            Rpc.STATUS_OK to NotificationCodec.encodePermissions(backend.permissions())
        else -> Rpc.STATUS_NOT_FOUND to EMPTY
    }

    private fun write(frame: Frame) {
        synchronized(writeLock) { ProtocolCodec.writeFrame(output, frame) }
    }

    private companion object {
        const val HANDSHAKE_MAX_PAYLOAD = 256
        val EMPTY = ByteArray(0)
    }
}

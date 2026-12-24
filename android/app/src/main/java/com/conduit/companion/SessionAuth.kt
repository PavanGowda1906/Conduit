package com.conduit.companion

import java.io.InputStream
import java.io.OutputStream
import java.util.Arrays

/**
 * Server side of the Protocol v3 handshake, shared by control sessions and ADB bridge sessions.
 *
 * Runs before anything else on a fresh socket, so the caller learns the declared
 * [SessionRole] from an authenticated transcript and only then decides what to serve. A role
 * outside [allowed] is refused with `AUTH_ERR` before the challenge is sent.
 *
 * [secret] is zeroed on return, success or failure.
 */
object SessionAuth {
    /** Pre-auth frames are tiny (version, nonces, public keys, proofs). */
    const val HANDSHAKE_MAX_PAYLOAD = 256

    class Result(val role: SessionRole, val aead: AeadSession)

    fun accept(
        secret: ByteArray,
        input: InputStream,
        output: OutputStream,
        serverNonce: ByteArray,
        allowed: Set<SessionRole> = SessionRole.entries.toSet(),
        writePlain: (Frame) -> Unit = { ProtocolCodec.writeFrame(output, it) },
    ): Result {
        var hs: ServerHandshake? = null
        try {
            // Read first: a peer that says nothing costs no key pair.
            val hello = ProtocolCodec.readFrame(input, HANDSHAKE_MAX_PAYLOAD)
            hs = ServerHandshake(secret, serverNonce)
            val challenge = hs.onHello(hello)
            if (hs.role !in allowed) throw AuthException(Auth.ERR_MALFORMED, "role ${hs.role} not served here")
            writePlain(challenge)
            val result = hs.onProof(ProtocolCodec.readFrame(input, HANDSHAKE_MAX_PAYLOAD))
            writePlain(result.reply)
            return Result(hs.role, result.aead)
        } catch (e: AuthException) {
            runCatching { writePlain(Auth.errFrame(e.code)) }
            throw e
        } catch (e: ProtocolException) {
            runCatching { writePlain(Auth.errFrame(Auth.ERR_MALFORMED)) }
            throw e
        } finally {
            hs?.destroy()
            Arrays.fill(secret, 0)
        }
    }
}

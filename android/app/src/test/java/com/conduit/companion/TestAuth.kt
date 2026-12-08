package com.conduit.companion

import java.net.Socket

/**
 * The service authenticates before it builds a [CompanionSession]; tests run the same
 * [SessionAuth.accept] (Control role only) inside the session's `authenticate` hook.
 */
internal fun controlAuth(secret: ByteArray, socket: Socket, serverNonce: ByteArray): () -> AeadSession = {
    SessionAuth.accept(
        secret.copyOf(), socket.getInputStream(), socket.getOutputStream(), serverNonce,
        allowed = setOf(SessionRole.Control),
    ).aead
}

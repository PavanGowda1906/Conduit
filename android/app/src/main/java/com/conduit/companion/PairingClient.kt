package com.conduit.companion

import java.net.InetSocketAddress
import java.net.Socket

/**
 * Pure-JVM TCP pairing initiator for Phone-scans-Mac (`PairingClient.pair`) against a peer's
 * ephemeral `conduit://pair?...` listener. Enforces private/link-local/loopback IP allowlisting,
 * 3-second connect/read timeouts, and constant-time responder fingerprint verification.
 */
object PairingClient {
    fun pair(rawUri: String, deviceName: String): PairedCredentials {
        val parsed = PairingUri.parse(rawUri)
        if (!LanAccessGuard.isAllowedSource(parsed.host)) {
            parsed.wipe()
            throw ProtocolException("pairing host IP must be loopback, private, or link-local")
        }
        val socket = Socket()
        return try {
            socket.connect(InetSocketAddress(parsed.host, parsed.port), PairingProtocol.READ_TIMEOUT_MS)
            socket.tcpNoDelay = true
            socket.soTimeout = PairingProtocol.READ_TIMEOUT_MS
            val input = socket.getInputStream()
            val output = socket.getOutputStream()

            val (initiator, helloFrame) = PairingInitiator.start(parsed, deviceName)
            initiator.use {
                output.write(ProtocolCodec.encode(helloFrame))
                output.flush()

                val challenge = ProtocolCodec.readFrame(input, PairingProtocol.MAX_PAYLOAD)
                val confirm = initiator.onChallenge(challenge)
                output.write(ProtocolCodec.encode(confirm))
                output.flush()

                val ok = ProtocolCodec.readFrame(input, PairingProtocol.MAX_PAYLOAD)
                initiator.onOk(ok)
            }
        } finally {
            parsed.wipe()
            runCatching { socket.close() }
        }
    }
}

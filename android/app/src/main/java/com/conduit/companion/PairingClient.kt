package com.conduit.companion

import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.Socket

/**
 * Pure-JVM TCP pairing initiator for Phone-scans-Mac (`PairingClient.pair`) against a peer's
 * ephemeral `conduit://pair?...` listener. Enforces private/link-local/loopback IP allowlisting,
 * 3-second connect/read timeouts, and constant-time responder fingerprint verification.
 *
 * For LAN hosts the socket is pinned to the local Wi-Fi / hotspot interface whose subnet contains
 * the Mac (CIDR match), so pairing never leaves over the default cellular route (e.g. CLAT
 * `192.0.0.4` on 5G).
 */
object PairingClient {
    /**
     * Pins a not-yet-connected socket to an Android network. [interfaceName] is the matched local
     * interface, or null to request "any Wi-Fi network". Returns true if the socket was bound.
     */
    fun interface RouteBinder {
        fun bind(socket: Socket, interfaceName: String?): Boolean

        companion object {
            val NONE = RouteBinder { _, _ -> false }
        }
    }

    fun pair(
        rawUri: String,
        deviceName: String,
        routeBinder: RouteBinder = RouteBinder.NONE,
        localMatcher: (InetAddress) -> NetworkAddressHelper.LocalMatch? = NetworkAddressHelper::findMatchingLocalAddress,
    ): PairedCredentials {
        val parsed = PairingUri.parse(rawUri)
        if (!LanAccessGuard.isAllowedSource(parsed.host)) {
            parsed.wipe()
            throw ProtocolException("pairing host IP must be loopback, private, or link-local")
        }
        val socket = Socket()
        return try {
            pinToLocalNetwork(socket, parsed.host, routeBinder, localMatcher)
            socket.connect(InetSocketAddress(parsed.host, parsed.port), PairingProtocol.READ_TIMEOUT_MS)
            runInitiator(socket, parsed, deviceName)
        } finally {
            parsed.wipe()
            runCatching { socket.close() }
        }
    }

    /** The initiator's exchange over an open socket (forward dial, or one the Mac dialed in). */
    internal fun runInitiator(socket: Socket, parsed: PairingUri, deviceName: String): PairedCredentials {
        socket.tcpNoDelay = true
        socket.soTimeout = PairingProtocol.READ_TIMEOUT_MS
        val input = socket.getInputStream()
        val output = socket.getOutputStream()

        val (initiator, helloFrame) = PairingInitiator.start(parsed, deviceName)
        return initiator.use {
            output.write(ProtocolCodec.encode(helloFrame))
            output.flush()

            val challenge = ProtocolCodec.readFrame(input, PairingProtocol.MAX_PAYLOAD)
            val confirm = initiator.onChallenge(challenge)
            output.write(ProtocolCodec.encode(confirm))
            output.flush()

            val ok = ProtocolCodec.readFrame(input, PairingProtocol.MAX_PAYLOAD)
            initiator.onOk(ok)
        }
    }

    /**
     * Loopback (USB `adb reverse`) needs no pinning. Otherwise bind the Android network for the
     * subnet-matched interface (best effort; hotspot SoftAP interfaces have no `Network`) and the
     * matched local IPv4 as the source address. With no subnet match, fall back to any Wi-Fi
     * network, and fail fast rather than let the connect leak out over cellular.
     */
    internal fun pinToLocalNetwork(
        socket: Socket,
        host: InetAddress,
        routeBinder: RouteBinder,
        localMatcher: (InetAddress) -> NetworkAddressHelper.LocalMatch?,
    ) {
        if (host.isLoopbackAddress) return
        val match = localMatcher(host)
        if (match != null) {
            routeBinder.bind(socket, match.interfaceName)
            socket.bind(InetSocketAddress(match.address, 0))
            return
        }
        if (!routeBinder.bind(socket, null)) {
            throw ProtocolException(
                "phone is not on the same Wi-Fi or hotspot as the computer (${host.hostAddress}); join that network and retry",
            )
        }
    }
}

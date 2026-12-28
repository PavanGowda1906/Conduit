package com.conduit.companion

import java.io.Closeable
import java.io.IOException
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.SocketTimeoutException
import java.security.SecureRandom

/**
 * Reverse-dial QR pairing (anywhere-link plan 1.3), the phone's half: when the phone cannot reach
 * the Mac from the scanned QR (the Mac sits behind a router's NAT), the phone listens instead and
 * the Mac dials in, after reading this listener's address over Bluetooth ([BleBeacon] in pairing
 * mode). Roles do not change: the phone is still the initiator and still pins the Mac's key
 * fingerprint from the QR; only the TCP direction reverses.
 *
 * - Wildcard address, port 0, for at most [ttlMs]; LAN peers only ([isLanPeer], F-08).
 * - On accept the phone sends `CPK1 || nonce[16]` and says nothing else until the dialer answers
 *   the [PairKnock] MAC (proof it saw the QR) within the read timeout.
 * - A wrong answer is a guess; [maxGuesses] close the listener. A silent or broken connection is
 *   a probe and costs nothing (F-44), so a LAN scanner cannot end the pairing.
 * - Closed after the first success. Pure JVM: unit-tested over loopback.
 */
class ReversePairingListener(
    private val rawUri: String,
    private val deviceName: String,
    bindAddress: InetAddress = InetAddress.getByAddress(ByteArray(4)),
    private val ttlMs: Long = TTL_MS,
    private val readTimeoutMs: Int = PairingProtocol.READ_TIMEOUT_MS,
    private val maxGuesses: Int = PairingProtocol.MAX_FAILED_ATTEMPTS,
    private val isLanPeer: (local: InetAddress?, remote: InetAddress?) -> Boolean = NetworkAddressHelper::isLanPeer,
) : Closeable {
    private val server = ServerSocket().apply {
        reuseAddress = true
        bind(InetSocketAddress(bindAddress, 0), 4)
    }
    private val random = SecureRandom()

    @Volatile
    private var closed = false

    val port: Int get() = server.localPort

    /** Blocks until paired, the window ends, too many wrong knocks, or [close]. */
    fun awaitPairing(): PairedCredentials {
        val parsed = PairingUri.parse(rawUri)
        val knock = PairKnock.derive(parsed.token)
        val deadline = System.currentTimeMillis() + ttlMs
        var guesses = 0
        try {
            while (!closed) {
                val remaining = deadline - System.currentTimeMillis()
                if (remaining <= 0) throw ProtocolException("your computer did not connect in time")
                server.soTimeout = remaining.coerceAtMost(Int.MAX_VALUE.toLong()).toInt()
                val socket = try {
                    server.accept()
                } catch (_: SocketTimeoutException) {
                    continue
                }
                socket.use { s ->
                    if (!isLanPeer(s.localAddress, s.inetAddress)) return@use
                    when (knocked(s, knock)) {
                        Knock.Ok -> return PairingClient.runInitiator(s, parsed, deviceName)
                        Knock.Wrong -> if (++guesses >= maxGuesses) throw ProtocolException("too many wrong attempts")
                        Knock.Silent -> Unit
                    }
                }
            }
            throw ProtocolException("cancelled")
        } catch (e: IOException) {
            if (closed) throw ProtocolException("cancelled")
            throw e
        } finally {
            knock.close()
            parsed.wipe()
            close()
        }
    }

    private enum class Knock { Ok, Wrong, Silent }

    private fun knocked(s: Socket, knock: PairKnock): Knock {
        val nonce = ByteArray(PairKnock.NONCE_LEN).also(random::nextBytes)
        return try {
            s.soTimeout = readTimeoutMs
            s.getOutputStream().apply {
                write(PairKnock.MAGIC + nonce)
                flush()
            }
            val answer = ByteArray(PairKnock.MAC_LEN)
            var n = 0
            val input = s.getInputStream()
            while (n < answer.size) {
                val r = input.read(answer, n, answer.size - n)
                if (r < 0) return Knock.Silent
                n += r
            }
            if (knock.verify(nonce, answer)) Knock.Ok else Knock.Wrong
        } catch (_: IOException) {
            Knock.Silent
        }
    }

    override fun close() {
        closed = true
        runCatching { server.close() }
    }

    companion object {
        /** Shorter than the Mac's 120 s QR: the phone starts listening only after a failed dial. */
        const val TTL_MS = 90_000L
    }
}

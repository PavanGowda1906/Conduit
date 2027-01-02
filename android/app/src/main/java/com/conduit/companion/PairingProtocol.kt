package com.conduit.companion

import java.io.Closeable
import java.io.IOException
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.SocketTimeoutException
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.charset.CodingErrorAction
import java.nio.charset.StandardCharsets
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.Arrays
import java.util.Locale
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec

/**
 * Out-of-band pairing protocol (v1) over an ephemeral TCP listener.
 * Mirrors Rust `conduit_protocol::pairing` bit-for-bit.
 */
object PairingProtocol {
    const val VERSION = 1
    const val TOKEN_LEN = 32
    const val FINGERPRINT_LEN = 32
    const val SESSION_KEY_LEN = 32
    const val PEER_ID_LEN = 16
    const val TTL_MS = 120_000L
    const val MAX_FAILED_ATTEMPTS = 3
    const val READ_TIMEOUT_MS = 3_000
    const val MAX_PAYLOAD = 512
    const val MAX_PEER_NAME_LEN = 256

    const val ERR_BAD_VERSION = 1
    const val ERR_BAD_PROOF = 2
    const val ERR_MALFORMED = 3

    private val INFO_PAIR_MAC = "conduit-v3-pair-mac".toByteArray(StandardCharsets.US_ASCII)
    private val INFO_PAIRED_KEY = "conduit-v3-paired-key".toByteArray(StandardCharsets.US_ASCII)
    private val INFO_PEER_ID = "conduit-v3-peer-id".toByteArray(StandardCharsets.US_ASCII)
    private val INFO_SAS = "conduit-v3-sas".toByteArray(StandardCharsets.US_ASCII)
    private val CTX_PAIR_C2S = "conduit-v3-pair-c2s".toByteArray(StandardCharsets.US_ASCII)
    private val CTX_PAIR_S2C = "conduit-v3-pair-s2c".toByteArray(StandardCharsets.US_ASCII)

    fun pubkeyFingerprint(pubKey: ByteArray): ByteArray {
        require(pubKey.size == EcdhP256.PUB_KEY_LEN) { "bad public key length" }
        return MessageDigest.getInstance("SHA-256").digest(pubKey)
    }

    fun newToken(random: SecureRandom = SecureRandom()): ByteArray =
        ByteArray(TOKEN_LEN).also(random::nextBytes)

    fun newNonce(random: SecureRandom = SecureRandom()): ByteArray =
        ByteArray(Auth.NONCE_LEN).also(random::nextBytes)

    fun errFrame(code: Int): Frame = Frame(FrameKind.PairErr, 0, byteArrayOf(code.toByte()))

    internal fun hexLower(bytes: ByteArray): String =
        bytes.joinToString("") { "%02x".format(Locale.US, it) }

    internal fun decodeHexFixed(hex: String, expectedBytes: Int): ByteArray {
        if (hex.length != expectedBytes * 2) throw ProtocolException("bad hex length")
        val out = ByteArray(expectedBytes)
        for (i in 0 until expectedBytes) {
            val hi = hexNibble(hex[i * 2]) ?: throw ProtocolException("bad hex digit")
            val lo = hexNibble(hex[i * 2 + 1]) ?: throw ProtocolException("bad hex digit")
            out[i] = ((hi shl 4) or lo).toByte()
        }
        return out
    }

    private fun hexNibble(c: Char): Int? = when (c) {
        in '0'..'9' -> c - '0'
        in 'a'..'f' -> c - 'a' + 10
        in 'A'..'F' -> c - 'A' + 10
        else -> null
    }

    internal fun validatePeerName(name: String) {
        val bytes = name.toByteArray(StandardCharsets.UTF_8)
        if (bytes.isEmpty() || bytes.size > MAX_PEER_NAME_LEN || name.any { it.isISOControl() }) {
            throw ProtocolException("invalid peer name")
        }
    }

    internal fun percentEncode(input: String): String {
        val hex = "0123456789ABCDEF"
        val bytes = input.toByteArray(StandardCharsets.UTF_8)
        val sb = StringBuilder(bytes.size)
        for (b in bytes) {
            val u = b.toInt() and 0xFF
            val ch = u.toChar()
            if (ch in 'A'..'Z' || ch in 'a'..'z' || ch in '0'..'9' || ch == '-' || ch == '_' || ch == '.' || ch == '~') {
                sb.append(ch)
            } else {
                sb.append('%')
                sb.append(hex[(u ushr 4) and 0x0F])
                sb.append(hex[u and 0x0F])
            }
        }
        return sb.toString()
    }

    internal fun percentDecode(input: String): String {
        val out = java.io.ByteArrayOutputStream(input.length)
        var i = 0
        while (i < input.length) {
            val ch = input[i]
            if (ch == '%') {
                if (i + 2 >= input.length) throw ProtocolException("truncated percent escape")
                val hi = hexNibble(input[i + 1]) ?: throw ProtocolException("bad percent escape")
                val lo = hexNibble(input[i + 2]) ?: throw ProtocolException("bad percent escape")
                out.write((hi shl 4) or lo)
                i += 3
            } else {
                if (ch.code > 0x7F) throw ProtocolException("non-ascii unescaped char")
                out.write(ch.code)
                i += 1
            }
        }
        return try {
            StandardCharsets.UTF_8.newDecoder()
                .onMalformedInput(CodingErrorAction.REPORT)
                .onUnmappableCharacter(CodingErrorAction.REPORT)
                .decode(ByteBuffer.wrap(out.toByteArray()))
                .toString()
        } catch (_: CharacterCodingException) {
            throw ProtocolException("invalid utf-8")
        }
    }

    internal fun parseIpLiteral(raw: String): InetAddress {
        val clean = if (raw.startsWith("[") && raw.endsWith("]") && raw.length >= 2) {
            raw.substring(1, raw.length - 1)
        } else {
            raw
        }
        val isV4 = isStrictIpv4(clean)
        val isV6 = !isV4 && isStrictIpv6(clean)
        if (!isV4 && !isV6) throw ProtocolException("host must be an IP literal")
        val addr = try {
            InetAddress.getByName(clean)
        } catch (_: IOException) {
            throw ProtocolException("invalid IP address")
        }
        if (addr.isAnyLocalAddress) throw ProtocolException("unspecified host IP")
        return addr
    }

    private fun isStrictIpv4(s: String): Boolean {
        val parts = s.split('.')
        if (parts.size != 4) return false
        for (p in parts) {
            if (p.isEmpty() || p.length > 3 || !p.all { it in '0'..'9' }) return false
            if (p.length > 1 && p[0] == '0') return false
            val v = p.toIntOrNull() ?: return false
            if (v !in 0..255) return false
        }
        return true
    }

    private fun isStrictIpv6(s: String): Boolean {
        if (!s.contains(':')) return false
        return s.all { it in '0'..'9' || it in 'a'..'f' || it in 'A'..'F' || it == ':' || it == '.' }
    }

    internal fun derivePairing(
        shared: ByteArray,
        pairingToken: ByteArray,
        initiatorNonce: ByteArray,
        responderNonce: ByteArray,
        transcript: ByteArray,
        peerName: String,
    ): DerivedPairing {
        val salt = initiatorNonce + responderNonce
        val ikm = shared + pairingToken
        val prk = AeadSession.hkdfExtract(salt, ikm)
        Arrays.fill(ikm, 0)
        Arrays.fill(salt, 0)
        var macKey = ByteArray(0)
        var sessionKey = ByteArray(0)
        return try {
            macKey = AeadSession.hkdfExpand(prk, INFO_PAIR_MAC, 32)
            sessionKey = AeadSession.hkdfExpand(prk, INFO_PAIRED_KEY, SESSION_KEY_LEN)
            val peerIdRaw = AeadSession.hkdfExpand(prk, INFO_PEER_ID, PEER_ID_LEN)
            val sasRaw = AeadSession.hkdfExpand(prk, INFO_SAS, 4)

            val c2sMac = pairMac(macKey, CTX_PAIR_C2S, transcript)
            val s2cMac = pairMac(macKey, CTX_PAIR_S2C, transcript)
            val sasInt = ByteBuffer.wrap(sasRaw).order(ByteOrder.BIG_ENDIAN).int.toLong() and 0xFFFFFFFFL
            val sasCode = "%06d".format(Locale.US, sasInt % 1_000_000L)
            val peerId = hexLower(peerIdRaw)
            DerivedPairing(
                c2sMac = c2sMac,
                s2cMac = s2cMac,
                credentials = PairedCredentials(sessionKey, peerId, peerName, sasCode),
            )
        } catch (t: Throwable) {
            Arrays.fill(sessionKey, 0)
            throw t
        } finally {
            Arrays.fill(prk, 0)
            Arrays.fill(macKey, 0)
        }
    }

    private fun pairMac(key: ByteArray, ctx: ByteArray, transcript: ByteArray): ByteArray {
        val m = Mac.getInstance("HmacSHA256")
        m.init(SecretKeySpec(key, "HmacSHA256"))
        m.update(ctx)
        m.update(transcript)
        return m.doFinal()
    }

    internal class DerivedPairing(
        val c2sMac: ByteArray,
        val s2cMac: ByteArray,
        val credentials: PairedCredentials,
    )
}

class PairingUri(
    val version: Int,
    val host: InetAddress,
    val port: Int,
    val token: ByteArray,
    val fingerprint: ByteArray,
    val name: String,
) {
    init {
        require(version == PairingProtocol.VERSION) { "bad pairing version" }
        require(port in 1..65535) { "bad port" }
        require(token.size == PairingProtocol.TOKEN_LEN) { "bad token size" }
        require(fingerprint.size == PairingProtocol.FINGERPRINT_LEN) { "bad fingerprint size" }
        PairingProtocol.validatePeerName(name)
    }

    fun encode(): String {
        val rawHost = host.hostAddress ?: throw ProtocolException("missing host address")
        val hostStr = if (rawHost.contains(':')) PairingProtocol.percentEncode(rawHost) else rawHost
        return "conduit://pair?v=$version&host=$hostStr&port=$port" +
            "&tok=${PairingProtocol.hexLower(token)}" +
            "&fp=${PairingProtocol.hexLower(fingerprint)}" +
            "&name=${PairingProtocol.percentEncode(name)}"
    }

    fun wipe() {
        Arrays.fill(token, 0)
    }

    override fun toString(): String =
        "PairingUri(v=$version, host=${host.hostAddress}, port=$port, token=<redacted>, fp=${PairingProtocol.hexLower(fingerprint)}, name=$name)"

    companion object {
        fun parse(raw: String): PairingUri {
            val trimmed = raw.trim()
            if (!trimmed.startsWith("conduit://pair?")) {
                throw ProtocolException("expected conduit://pair? scheme")
            }
            val query = trimmed.substring("conduit://pair?".length)
            if (query.isEmpty()) throw ProtocolException("empty pairing query")

            val seen = HashSet<String>()
            var version: Int? = null
            var host: InetAddress? = null
            var port: Int? = null
            var token: ByteArray? = null
            var fp: ByteArray? = null
            var name: String? = null

            for (part in query.split('&')) {
                val eq = part.indexOf('=')
                if (eq <= 0) throw ProtocolException("malformed query parameter")
                val k = part.substring(0, eq)
                val v = part.substring(eq + 1)
                if (!seen.add(k)) throw ProtocolException("duplicate query parameter $k")
                when (k) {
                    "v" -> {
                        val pv = v.toIntOrNull() ?: throw ProtocolException("invalid version")
                        if (pv != PairingProtocol.VERSION) throw AuthException(PairingProtocol.ERR_BAD_VERSION, "unsupported pairing version $pv")
                        version = pv
                    }
                    "host" -> {
                        val parsedHost = PairingProtocol.parseIpLiteral(PairingProtocol.percentDecode(v))
                        if (!LanAccessGuard.isAllowedSource(parsedHost)) {
                            throw ProtocolException("pairing host IP must be loopback, private, or link-local")
                        }
                        host = parsedHost
                    }
                    "port" -> {
                        val p = v.toIntOrNull() ?: throw ProtocolException("invalid port")
                        if (p !in 1..65535) throw ProtocolException("port out of range")
                        port = p
                    }
                    "tok" -> token = PairingProtocol.decodeHexFixed(v, PairingProtocol.TOKEN_LEN)
                    "fp" -> fp = PairingProtocol.decodeHexFixed(v, PairingProtocol.FINGERPRINT_LEN)
                    "name" -> {
                        val decoded = PairingProtocol.percentDecode(v)
                        PairingProtocol.validatePeerName(decoded)
                        name = decoded
                    }
                    else -> throw ProtocolException("unknown query parameter $k")
                }
            }

            return PairingUri(
                version = version ?: throw ProtocolException("missing v"),
                host = host ?: throw ProtocolException("missing host"),
                port = port ?: throw ProtocolException("missing port"),
                token = token ?: throw ProtocolException("missing tok"),
                fingerprint = fp ?: throw ProtocolException("missing fp"),
                name = name ?: throw ProtocolException("missing name"),
            )
        }
    }
}

class PairedCredentials(
    val sessionKey: ByteArray,
    val peerId: String,
    val deviceName: String,
    val sasCode: String,
) {
    fun wipe() {
        Arrays.fill(sessionKey, 0)
    }

    override fun toString(): String =
        "PairedCredentials(sessionKey=<redacted>, peerId=$peerId, deviceName=$deviceName, sasCode=$sasCode)"
}

class PairingResponder(
    host: InetAddress,
    port: Int,
    name: String,
    token: ByteArray,
    private val ephemeral: EcdhP256.KeyPair = EcdhP256.generateKeyPair(),
) : Closeable {
    val uri: PairingUri = PairingUri(
        version = PairingProtocol.VERSION,
        host = host,
        port = port,
        token = token.copyOf(),
        fingerprint = PairingProtocol.pubkeyFingerprint(ephemeral.publicBytes),
        name = name,
    )

    init {
        if (!LanAccessGuard.isAllowedSource(host)) {
            throw ProtocolException("pairing host IP must be loopback, private, or link-local")
        }
    }

    fun uriString(): String = uri.encode()

    fun accept(responderNonce: ByteArray = PairingProtocol.newNonce()): Attempt {
        require(responderNonce.size == Auth.NONCE_LEN) { "bad responder nonce" }
        return Attempt(responderNonce)
    }

    override fun close() {
        uri.wipe()
        ephemeral.destroy()
    }

    inner class Attempt internal constructor(private val responderNonce: ByteArray) {
        private var expectedC2sMac: ByteArray? = null
        private var s2cMac: ByteArray? = null
        private var pendingCreds: PairedCredentials? = null

        fun onHello(frame: Frame): Frame {
            if (frame.kind != FrameKind.PairHello || frame.flags != 0) {
                throw AuthException(PairingProtocol.ERR_MALFORMED, "unexpected pairing frame")
            }
            if (frame.payload.isEmpty()) throw AuthException(PairingProtocol.ERR_MALFORMED, "empty pair hello")
            val version = frame.payload[0].toInt() and 0xFF
            if (version != PairingProtocol.VERSION) {
                throw AuthException(PairingProtocol.ERR_BAD_VERSION, "unsupported pairing version $version")
            }
            val minLen = 1 + EcdhP256.PUB_KEY_LEN + Auth.NONCE_LEN + 2
            if (frame.payload.size < minLen) {
                throw AuthException(PairingProtocol.ERR_MALFORMED, "truncated pair hello")
            }
            val rawInitPub = frame.payload.copyOfRange(1, 1 + EcdhP256.PUB_KEY_LEN)
            val initNonce = frame.payload.copyOfRange(
                1 + EcdhP256.PUB_KEY_LEN,
                1 + EcdhP256.PUB_KEY_LEN + Auth.NONCE_LEN,
            )
            val rest = frame.payload.copyOfRange(1 + EcdhP256.PUB_KEY_LEN + Auth.NONCE_LEN, frame.payload.size)
            val reader = WireReader(rest)
            val initiatorName = try {
                reader.string(PairingProtocol.MAX_PEER_NAME_LEN).also {
                    reader.finish()
                    PairingProtocol.validatePeerName(it)
                }
            } catch (e: ProtocolException) {
                throw AuthException(PairingProtocol.ERR_MALFORMED, e.message ?: "bad peer name")
            }

            try {
                EcdhP256.validateAndDecodePublicKey(rawInitPub)
            } catch (_: ProtocolException) {
                throw AuthException(PairingProtocol.ERR_MALFORMED, "invalid initiator public key")
            }

            val challengePayload = ephemeral.publicBytes + responderNonce +
                WireWriter(2 + uri.name.length).string(uri.name, PairingProtocol.MAX_PEER_NAME_LEN).bytes()

            val shared = EcdhP256.agree(ephemeral.privateKey, rawInitPub)
            try {
                val transcript = frame.payload + challengePayload
                val derived = PairingProtocol.derivePairing(
                    shared = shared,
                    pairingToken = uri.token,
                    initiatorNonce = initNonce,
                    responderNonce = responderNonce,
                    transcript = transcript,
                    peerName = initiatorName,
                )
                expectedC2sMac = derived.c2sMac
                s2cMac = derived.s2cMac
                pendingCreds = derived.credentials
            } finally {
                Arrays.fill(shared, 0)
            }
            return Frame(FrameKind.PairChallenge, 0, challengePayload)
        }

        fun onConfirm(frame: Frame): Pair<Frame, PairedCredentials> {
            val expected = expectedC2sMac
            val s2c = s2cMac
            val creds = pendingCreds
            if (expected == null || s2c == null || creds == null || frame.kind != FrameKind.PairConfirm || frame.flags != 0) {
                wipeSecrets()
                throw AuthException(PairingProtocol.ERR_MALFORMED, "unexpected pairing confirm")
            }
            if (frame.payload.size != Auth.MAC_LEN || !MessageDigest.isEqual(expected, frame.payload)) {
                wipeSecrets()
                throw AuthException(PairingProtocol.ERR_BAD_PROOF, "pairing MAC mismatch")
            }
            val reply = Frame(FrameKind.PairOk, 0, s2c.copyOf())
            Arrays.fill(expected, 0)
            Arrays.fill(s2c, 0)
            Arrays.fill(responderNonce, 0)
            expectedC2sMac = null
            s2cMac = null
            pendingCreds = null
            return reply to creds
        }

        fun wipeSecrets() {
            expectedC2sMac?.let { Arrays.fill(it, 0) }
            s2cMac?.let { Arrays.fill(it, 0) }
            pendingCreds?.wipe()
            Arrays.fill(responderNonce, 0)
            expectedC2sMac = null
            s2cMac = null
            pendingCreds = null
        }
    }
}

/** Pure JVM pairing initiator (mirrors Rust `PairingInitiator`; used in JVM tests). */
class PairingInitiator private constructor(
    private val token: ByteArray,
    private val expectedFingerprint: ByteArray,
    private val initiatorNonce: ByteArray,
    private val ephemeral: EcdhP256.KeyPair,
    private val helloPayload: ByteArray,
) : Closeable {
    private var expectedS2cMac: ByteArray? = null
    private var pendingCreds: PairedCredentials? = null

    fun onChallenge(frame: Frame): Frame {
        if (frame.kind == FrameKind.PairErr) {
            val code = frame.payload.firstOrNull()?.toInt()?.and(0xFF) ?: 0
            throw AuthException(code, "peer rejected pairing (code $code)")
        }
        if (frame.kind != FrameKind.PairChallenge || frame.flags != 0) {
            throw ProtocolException("unexpected pairing frame ${frame.kind}")
        }
        val minLen = EcdhP256.PUB_KEY_LEN + Auth.NONCE_LEN + 2
        if (frame.payload.size < minLen) throw ProtocolException("truncated pair challenge")
        val rawRespPub = frame.payload.copyOfRange(0, EcdhP256.PUB_KEY_LEN)
        val respNonce = frame.payload.copyOfRange(EcdhP256.PUB_KEY_LEN, EcdhP256.PUB_KEY_LEN + Auth.NONCE_LEN)
        val rest = frame.payload.copyOfRange(EcdhP256.PUB_KEY_LEN + Auth.NONCE_LEN, frame.payload.size)
        val reader = WireReader(rest)
        val responderName = reader.string(PairingProtocol.MAX_PEER_NAME_LEN)
        reader.finish()
        PairingProtocol.validatePeerName(responderName)

        EcdhP256.validateAndDecodePublicKey(rawRespPub)
        val actualFp = PairingProtocol.pubkeyFingerprint(rawRespPub)
        if (!MessageDigest.isEqual(actualFp, expectedFingerprint)) {
            throw AuthException(PairingProtocol.ERR_BAD_PROOF, "responder fingerprint mismatch")
        }

        val shared = EcdhP256.agree(ephemeral.privateKey, rawRespPub)
        return try {
            val transcript = helloPayload + frame.payload
            val derived = PairingProtocol.derivePairing(
                shared = shared,
                pairingToken = token,
                initiatorNonce = initiatorNonce,
                responderNonce = respNonce,
                transcript = transcript,
                peerName = responderName,
            )
            expectedS2cMac = derived.s2cMac
            pendingCreds = derived.credentials
            Frame(FrameKind.PairConfirm, 0, derived.c2sMac)
        } finally {
            Arrays.fill(shared, 0)
        }
    }

    fun onOk(frame: Frame): PairedCredentials {
        if (frame.kind == FrameKind.PairErr) {
            val code = frame.payload.firstOrNull()?.toInt()?.and(0xFF) ?: 0
            throw AuthException(code, "peer rejected pairing (code $code)")
        }
        val expected = expectedS2cMac ?: throw ProtocolException("unexpected PAIR_OK")
        val creds = pendingCreds ?: throw ProtocolException("missing credentials")
        if (frame.kind != FrameKind.PairOk || frame.payload.size != Auth.MAC_LEN || !MessageDigest.isEqual(expected, frame.payload)) {
            throw AuthException(PairingProtocol.ERR_BAD_PROOF, "bad PAIR_OK")
        }
        expectedS2cMac = null
        pendingCreds = null
        return creds
    }

    override fun close() {
        Arrays.fill(token, 0)
        Arrays.fill(initiatorNonce, 0)
        expectedS2cMac?.let { Arrays.fill(it, 0) }
        pendingCreds?.wipe()
        ephemeral.destroy()
    }

    companion object {
        fun start(
            uri: PairingUri,
            hostName: String,
            initiatorNonce: ByteArray = PairingProtocol.newNonce(),
            ephemeral: EcdhP256.KeyPair = EcdhP256.generateKeyPair(),
        ): Pair<PairingInitiator, Frame> {
            PairingProtocol.validatePeerName(hostName)
            require(initiatorNonce.size == Auth.NONCE_LEN) { "bad nonce" }
            val nameBytes = WireWriter(2 + hostName.length)
                .string(hostName, PairingProtocol.MAX_PEER_NAME_LEN)
                .bytes()
            val helloPayload = byteArrayOf(PairingProtocol.VERSION.toByte()) +
                ephemeral.publicBytes + initiatorNonce + nameBytes
            val init = PairingInitiator(
                token = uri.token.copyOf(),
                expectedFingerprint = uri.fingerprint.copyOf(),
                initiatorNonce = initiatorNonce.copyOf(),
                ephemeral = ephemeral,
                helloPayload = helloPayload,
            )
            return init to Frame(FrameKind.PairHello, 0, helloPayload)
        }
    }
}

sealed class PairingServerState {
    data class Listening(val uri: String, val expiresAtMs: Long) : PairingServerState()
    data class Completed(val peerId: String, val peerName: String, val sasCode: String) : PairingServerState()
    /** Finished, but worth nothing until the computer's user confirms the code ([HeldPairing]). */
    data class AwaitingConfirm(val peerId: String, val peerName: String, val sasCode: String) : PairingServerState()
    data object FailedLocked : PairingServerState()
    data object Expired : PairingServerState()
    data object Cancelled : PairingServerState()
}

/**
 * Ephemeral TCP listener for out-of-band pairing:
 * - Strict 120s TTL (configurable in tests)
 * - Max 1 successful pairing -> immediate close
 * - Max 3 failed attempts -> immediate shutdown
 * - 3s per-socket read timeout
 */
class PairingServer(
    deviceName: String,
    private val bindAddress: InetAddress = InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1)),
    port: Int = 0,
    private val ttlMs: Long = PairingProtocol.TTL_MS,
    private val readTimeoutMs: Int = PairingProtocol.READ_TIMEOUT_MS,
    private val maxFailedAttempts: Int = PairingProtocol.MAX_FAILED_ATTEMPTS,
    private val onPersist: (PairedCredentials) -> Unit,
    private val onStateChanged: (PairingServerState) -> Unit = {},
) : Closeable {
    private val serverSocket = ServerSocket().apply {
        reuseAddress = true
        bind(InetSocketAddress(bindAddress, port), 4)
    }
    private val responder = PairingResponder(
        host = bindAddress,
        port = serverSocket.localPort,
        name = deviceName,
        token = PairingProtocol.newToken(),
    )
    private val deadlineMs = System.currentTimeMillis() + ttlMs

    @Volatile
    var state: PairingServerState = PairingServerState.Listening(responder.uriString(), deadlineMs)
        private set

    @Volatile
    private var closed = false
    private var thread: Thread? = null

    val uriString: String get() = responder.uriString()
    val localPort: Int get() = serverSocket.localPort

    fun start(): PairingServer {
        onStateChanged(state)
        thread = Thread(::serveLoop, "conduit-pair-server").apply {
            isDaemon = true
            start()
        }
        return this
    }

    private fun updateState(next: PairingServerState) {
        state = next
        onStateChanged(next)
    }

    private fun serveLoop() {
        var failedAttempts = 0
        try {
            while (!closed) {
                val remaining = deadlineMs - System.currentTimeMillis()
                if (remaining <= 0) {
                    updateState(PairingServerState.Expired)
                    break
                }
                // R-65: wait for a client or the deadline, not a 500 ms poll; close() closes the
                // socket, which ends accept() at once.
                val client = try {
                    serverSocket.soTimeout = acceptTimeoutMs(remaining)
                    serverSocket.accept()
                } catch (_: SocketTimeoutException) {
                    continue
                } catch (_: IOException) {
                    if (!closed && state is PairingServerState.Listening) {
                        updateState(PairingServerState.Cancelled)
                    }
                    break
                }

                if ((bindAddress.isLoopbackAddress && !client.inetAddress.isLoopbackAddress) ||
                    !LanAccessGuard.isAllowedSource(client.inetAddress)
                ) {
                    runCatching { client.close() }
                    continue
                }

                val outcome = handleClient(client)
                if (outcome != null) {
                    updateState(PairingServerState.Completed(outcome.peerId, outcome.deviceName, outcome.sasCode))
                    outcome.wipe()
                    break
                }

                failedAttempts += 1
                if (failedAttempts >= maxFailedAttempts) {
                    updateState(PairingServerState.FailedLocked)
                    break
                }
            }
        } finally {
            closeInternal(markCancelled = false)
        }
    }

    private fun handleClient(socket: Socket): PairedCredentials? {
        val attempt = responder.accept()
        return try {
            socket.tcpNoDelay = true
            socket.soTimeout = readTimeoutMs
            val input = socket.getInputStream()
            val output = socket.getOutputStream()

            val hello = ProtocolCodec.readFrame(input, PairingProtocol.MAX_PAYLOAD)
            val challenge = attempt.onHello(hello)
            ProtocolCodec.writeFrame(output, challenge)

            val confirm = ProtocolCodec.readFrame(input, PairingProtocol.MAX_PAYLOAD)
            val (okFrame, creds) = attempt.onConfirm(confirm)
            try {
                onPersist(creds)
            } catch (t: Throwable) {
                creds.wipe()
                throw t
            }
            ProtocolCodec.writeFrame(output, okFrame)
            creds
        } catch (e: AuthException) {
            attempt.wipeSecrets()
            runCatching {
                ProtocolCodec.writeFrame(socket.getOutputStream(), PairingProtocol.errFrame(e.code))
            }
            null
        } catch (_: Exception) {
            attempt.wipeSecrets()
            runCatching {
                ProtocolCodec.writeFrame(
                    socket.getOutputStream(),
                    PairingProtocol.errFrame(PairingProtocol.ERR_MALFORMED),
                )
            }
            null
        } finally {
            runCatching { socket.close() }
        }
    }

    fun join(timeoutMs: Long = 5_000) {
        thread?.join(timeoutMs)
    }

    internal companion object {
        /** `soTimeout` for one accept: the time left, at least 1 ms (0 would mean "forever"). */
        fun acceptTimeoutMs(remainingMs: Long): Int = remainingMs.coerceIn(1, Int.MAX_VALUE.toLong()).toInt()
    }

    override fun close() {
        closeInternal(markCancelled = true)
    }

    private fun closeInternal(markCancelled: Boolean) {
        if (closed) return
        closed = true
        if (markCancelled && state is PairingServerState.Listening) {
            updateState(PairingServerState.Cancelled)
        }
        runCatching { serverSocket.close() }
        responder.close()
    }
}

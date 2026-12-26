package com.conduit.companion

/*
 * Encrypted ADB bridge control calls, byte-compatible with Rust `conduit-protocol::adb_bridge`.
 * These travel on the Control session; the bridge bytes travel on AdbBridge sessions (StreamWire).
 *
 *   adb.bridge.set_enabled   enabled bool    -> AdbBridgeStatus
 *   adb.bridge.arm           port u16        -> AdbBridgeStatus   400 bad port, 409 not enabled
 *   adb.bridge.disarm        (empty)         -> AdbBridgeStatus
 *   PUSH adb.bridge.state    AdbBridgeStatus
 *
 *   AdbBridgeStatus   enabled bool | armed_port u16 (0 = none)
 *
 * Invariants: an armed port is 5555 (shared with Shizuku) or in 49152..65535, and only ever
 * stored while enabled.
 */

/** The phone's `wireless_scrcpy_enabled` switch and the `adb tcpip` port it forwards to. */
data class AdbBridgeStatus(val enabled: Boolean = false, val armedPort: Int? = null) {
    init {
        if (armedPort != null) {
            require(AdbBridgeWire.isValidArmedPort(armedPort)) { "armed port out of range" }
            require(enabled) { "armed port while disabled" }
        }
    }

    val hasArmedPort: Boolean get() = armedPort != null

    /** True when a bridge stream opened now would be forwarded. */
    val isReady: Boolean get() = enabled && armedPort != null

    companion object {
        val DISABLED = AdbBridgeStatus()
    }
}

object AdbBridgeWire {
    const val METHOD_SET_ENABLED = "adb.bridge.set_enabled"
    const val METHOD_ARM = "adb.bridge.arm"
    const val METHOD_DISARM = "adb.bridge.disarm"
    const val TOPIC_STATE = "adb.bridge.state"

    /**
     * adbd's conventional TCP port, shared with Shizuku's start script: adbd listens on one TCP
     * port only, so the Mac arms this one and one cable plug-in after a reboot serves both.
     */
    const val SHARED_ADB_PORT = 5555

    /** The dynamic range older builds armed in, still accepted. */
    const val ARMED_PORT_MIN = 49152
    const val ARMED_PORT_MAX = 65535
    const val STATUS_WIRE_LEN = 3

    /** 5555 or the dynamic range: never adb's server port 5037 or another service port. */
    fun isValidArmedPort(port: Int): Boolean = port == SHARED_ADB_PORT || port in ARMED_PORT_MIN..ARMED_PORT_MAX

    fun encodeStatus(status: AdbBridgeStatus): ByteArray {
        val port = status.armedPort ?: 0
        return byteArrayOf(
            if (status.enabled) 1 else 0,
            (port and 0xFF).toByte(),
            ((port ushr 8) and 0xFF).toByte(),
        )
    }

    fun decodeStatus(b: ByteArray): AdbBridgeStatus {
        if (b.size != STATUS_WIRE_LEN) throw ProtocolException("bad bridge status")
        return statusAt(b, 0)
    }

    /** Reads a status at [offset]; used by the hello tail as well. */
    internal fun statusAt(b: ByteArray, offset: Int): AdbBridgeStatus {
        val enabled = strictBool(b[offset])
        val raw = (b[offset + 1].toInt() and 0xFF) or ((b[offset + 2].toInt() and 0xFF) shl 8)
        if (raw != 0 && !isValidArmedPort(raw)) throw ProtocolException("armed port out of range")
        if (raw != 0 && !enabled) throw ProtocolException("armed port while disabled")
        return AdbBridgeStatus(enabled, raw.takeIf { it != 0 })
    }

    fun decodeSetEnabled(b: ByteArray): Boolean {
        if (b.size != 1) throw ProtocolException("bad set_enabled body")
        return strictBool(b[0])
    }

    fun decodeArm(b: ByteArray): Int {
        if (b.size != 2) throw ProtocolException("bad arm body")
        val port = (b[0].toInt() and 0xFF) or ((b[1].toInt() and 0xFF) shl 8)
        if (!isValidArmedPort(port)) throw ProtocolException("armed port out of range")
        return port
    }

    private fun strictBool(b: Byte): Boolean = when (b.toInt()) {
        0 -> false
        1 -> true
        else -> throw ProtocolException("invalid bool")
    }
}

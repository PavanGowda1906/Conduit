package com.conduit.companion

import java.net.Inet4Address
import java.nio.ByteBuffer
import java.nio.ByteOrder

/**
 * `sys.lan`: Wireless Mode and the private IPv4 addresses the encrypted listener answers on, asked
 * by the Mac over the authenticated session (normally USB). The Mac uses the addresses as extra
 * dial candidates when mDNS finds nothing (Mobile Hotspot, routers that drop multicast) and tells
 * the user when Wireless Mode is off. Each address still has to pass the paired handshake.
 *
 * Matches Rust `conduit_protocol::lan::LanStatus`:
 * `flags u8 (bit0 wireless_enabled, bit1 listening) | port u16 | n u8 | IPv4[4] * n`.
 */
object LanStatusCodec {
    const val METHOD = "sys.lan"
    const val MAX_HOSTS = 4

    private const val FLAG_WIRELESS_ENABLED = 1
    private const val FLAG_LISTENING = 1 shl 1

    data class LanStatus(
        val wirelessEnabled: Boolean,
        val listening: Boolean,
        val port: Int,
        val hosts: List<Inet4Address>,
    )

    /**
     * Keeps only reportable hosts (RFC 1918 or `169.254/16`, never loopback or broadcast), at most
     * [MAX_HOSTS], and none at all unless [LanStatus.listening].
     */
    fun encode(status: LanStatus): ByteArray {
        require(status.port in 0..0xFFFF) { "port" }
        val hosts = if (status.listening) status.hosts.filter(::isReportable).distinct().take(MAX_HOSTS) else emptyList()
        var flags = 0
        if (status.wirelessEnabled) flags = flags or FLAG_WIRELESS_ENABLED
        if (status.listening) flags = flags or FLAG_LISTENING
        val buf = ByteBuffer.allocate(4 + 4 * hosts.size).order(ByteOrder.LITTLE_ENDIAN)
        buf.put(flags.toByte())
        buf.putShort(status.port.toShort())
        buf.put(hosts.size.toByte())
        hosts.forEach { buf.put(it.address) }
        return buf.array()
    }

    fun isReportable(address: Inet4Address): Boolean {
        if (address.isLoopbackAddress || address.isAnyLocalAddress) return false
        val b = address.address
        if (b.all { it == 0xFF.toByte() }) return false
        val b0 = b[0].toInt() and 0xFF
        val b1 = b[1].toInt() and 0xFF
        return LanAccessGuard.isPrivateRfc1918Ipv4(address) || (b0 == 169 && b1 == 254)
    }
}

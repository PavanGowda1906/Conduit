package com.conduit.companion

import java.net.Inet4Address
import java.net.InetAddress
import java.net.NetworkInterface
import java.util.Collections
import java.util.Locale

/**
 * Enumerates local non-loopback private/link-local IPv4 interface addresses for Wi-Fi and Mobile
 * Hotspot (SoftAP) peer-to-peer connectivity without relying on `ConnectivityManager` `TRANSPORT_WIFI`.
 */
object NetworkAddressHelper {
    data class InterfaceSnapshot(
        val name: String,
        val isUp: Boolean,
        val isLoopback: Boolean,
        val addresses: List<InetAddress>,
        /** `(address, prefixLength)` pairs from `NetworkInterface.getInterfaceAddresses()`. */
        val prefixes: List<Pair<InetAddress, Int>> = emptyList(),
    )

    /** A local IPv4 address whose subnet contains a given peer, plus the interface that owns it. */
    data class LocalMatch(
        val interfaceName: String,
        val address: Inet4Address,
        val prefixLength: Int,
    )

    private val EXCLUDED_PREFIXES = listOf(
        "rmnet", "ccmni", "tun", "tap", "ppp", "dummy", "v4-", "clat", "ipsec", "lo",
    )

    private val PREFERRED_LAN_PREFIXES = listOf(
        "ap", "swlan", "softap", "wlan",
    )

    /** USB tethering only exists while the cable is in, so it is useless for Wi-Fi failover. */
    private val USB_TETHER_PREFIXES = listOf("rndis", "usb", "ncm")

    fun localCandidateIps(): List<String> = selectCandidateIps(snapshotInterfaces())

    /**
     * Addresses to report in `sys.lan`: [selectCandidateIps] (hotspot / Wi-Fi first; cellular,
     * CLAT and tunnels never) without USB tethering interfaces.
     */
    fun lanReportIps(): List<Inet4Address> = selectLanReportIps(snapshotInterfaces())

    internal fun selectLanReportIps(interfaces: List<InterfaceSnapshot>): List<Inet4Address> =
        selectCandidateIps(interfaces.filterNot { iface ->
            val lower = iface.name.lowercase(Locale.US)
            USB_TETHER_PREFIXES.any { lower.startsWith(it) }
        }).mapNotNull { ip -> runCatching { InetAddress.getByName(ip) as? Inet4Address }.getOrNull() }

    /**
     * Returns the local Wi-Fi / hotspot IPv4 address on the same subnet as [target], so pairing
     * sockets can be bound to it instead of following the default (often cellular) route.
     */
    fun findMatchingLocalAddress(target: InetAddress): LocalMatch? =
        findMatchingLocalAddress(target, snapshotInterfaces())

    private fun snapshotInterfaces(): List<InterfaceSnapshot> = runCatching {
        val raw = NetworkInterface.getNetworkInterfaces() ?: return emptyList()
        Collections.list(raw).map { iface ->
            InterfaceSnapshot(
                name = iface.name.orEmpty(),
                isUp = runCatching { iface.isUp }.getOrDefault(false),
                isLoopback = runCatching { iface.isLoopback }.getOrDefault(false),
                addresses = Collections.list(iface.inetAddresses),
                prefixes = runCatching {
                    iface.interfaceAddresses.mapNotNull { ia ->
                        ia.address?.let { it to ia.networkPrefixLength.toInt() }
                    }
                }.getOrDefault(emptyList()),
            )
        }
    }.getOrDefault(emptyList())

    /**
     * CIDR subnet match: picks the private / link-local IPv4 on an up, non-cellular, non-VPN
     * interface whose `address/prefixLength` network contains [target]. Longest prefix wins, then
     * SoftAP / Wi-Fi interface names. Cellular (`rmnet*`, `ccmni*`), CLAT (`v4-*`, e.g. `192.0.0.4`),
     * and tunnels are always excluded.
     */
    internal fun findMatchingLocalAddress(target: InetAddress, interfaces: List<InterfaceSnapshot>): LocalMatch? {
        if (target !is Inet4Address || target.isLoopbackAddress) return null
        if (!LanAccessGuard.isAllowedSource(target)) return null
        val targetBits = ipv4ToInt(target)

        data class Ranked(val match: LocalMatch, val preferred: Boolean)

        val matches = ArrayList<Ranked>()
        for (iface in interfaces) {
            if (!iface.isUp || iface.isLoopback) continue
            val lower = iface.name.lowercase(Locale.US)
            if (lower.isEmpty() || EXCLUDED_PREFIXES.any { lower.startsWith(it) }) continue
            val preferred = PREFERRED_LAN_PREFIXES.any { lower.startsWith(it) }
            for ((addr, prefix) in iface.prefixes) {
                if (addr !is Inet4Address || addr.isLoopbackAddress) continue
                if (!LanAccessGuard.isAllowedSource(addr)) continue
                if (prefix !in 1..32) continue
                if (!sameSubnet(ipv4ToInt(addr), targetBits, prefix)) continue
                if (addr == target) continue
                matches.add(Ranked(LocalMatch(iface.name, addr, prefix), preferred))
            }
        }
        return matches
            .sortedWith(
                compareByDescending<Ranked> { it.match.prefixLength }
                    .thenByDescending { it.preferred }
                    .thenBy { it.match.interfaceName },
            )
            .firstOrNull()
            ?.match
    }

    internal fun sameSubnet(a: Int, b: Int, prefixLength: Int): Boolean {
        if (prefixLength <= 0) return true
        val mask = if (prefixLength >= 32) -1 else (-1 shl (32 - prefixLength))
        return (a and mask) == (b and mask)
    }

    private fun ipv4ToInt(addr: Inet4Address): Int {
        val b = addr.address
        return ((b[0].toInt() and 0xFF) shl 24) or
            ((b[1].toInt() and 0xFF) shl 16) or
            ((b[2].toInt() and 0xFF) shl 8) or
            (b[3].toInt() and 0xFF)
    }

    internal fun selectCandidateIps(interfaces: List<InterfaceSnapshot>): List<String> {
        data class RankedIp(val priority: Int, val name: String, val ip: String)

        val candidates = ArrayList<RankedIp>()
        for (iface in interfaces) {
            if (!iface.isUp || iface.isLoopback) continue
            val lower = iface.name.lowercase(Locale.US)
            if (lower.isEmpty() || EXCLUDED_PREFIXES.any { lower.startsWith(it) }) continue

            val preferredIface = PREFERRED_LAN_PREFIXES.any { lower.startsWith(it) }
            for (addr in iface.addresses) {
                if (addr !is Inet4Address || addr.isLoopbackAddress) continue
                if (!LanAccessGuard.isAllowedSource(addr)) continue
                val priority = when {
                    preferredIface && LanAccessGuard.isPrivateRfc1918Ipv4(addr) -> 0
                    LanAccessGuard.isPrivateRfc1918Ipv4(addr) -> 1
                    preferredIface -> 2
                    else -> 3
                }
                val ip = addr.hostAddress ?: continue
                candidates.add(RankedIp(priority, lower, ip))
            }
        }
        return candidates
            .sortedWith(compareBy<RankedIp>({ it.priority }, { it.name }, { it.ip }))
            .map { it.ip }
            .distinct()
    }
}

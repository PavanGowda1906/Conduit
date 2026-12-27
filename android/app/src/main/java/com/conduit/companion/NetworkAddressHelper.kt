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

    /** Cellular (`rmnet`, `ccmni`, `seth_lte`, `wwan`, `pdp`), CLAT, tunnels and VPNs. */
    private val EXCLUDED_PREFIXES = listOf(
        "rmnet", "r_rmnet", "rev_rmnet", "ccmni", "seth", "wwan", "pdp", "tun", "tap", "ppp", "dummy", "v4-", "clat",
        "ipsec", "lo",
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
     * F-08: whether a socket accepted on the wildcard listener arrived from a LAN peer: its
     * [local] address must belong to an up Wi-Fi, hotspot or Ethernet interface (never cellular,
     * CLAT, a tunnel / VPN or USB tethering) and [remote] must be on that interface's subnet.
     */
    fun isLanPeer(local: InetAddress?, remote: InetAddress?): Boolean = isLanPeer(local, remote, snapshotInterfaces())

    internal fun isLanPeer(local: InetAddress?, remote: InetAddress?, interfaces: List<InterfaceSnapshot>): Boolean {
        val l = local?.address?.let(::unmapIpv4) ?: return false
        val r = remote?.address?.let(::unmapIpv4) ?: return false
        if (l.size != r.size) return false
        for (iface in interfaces) {
            if (!iface.isUp || iface.isLoopback || !isLanInterfaceName(iface.name)) continue
            for ((addr, prefix) in iface.prefixes) {
                if (!unmapIpv4(addr.address).contentEquals(l)) continue
                return prefixMatches(l, r, prefix)
            }
        }
        return false
    }

    /** Whether [local], the phone's end of a connection, is an address of its Ethernet adapter. */
    fun isEthernet(local: InetAddress?): Boolean = isEthernet(local, snapshotInterfaces())

    internal fun isEthernet(local: InetAddress?, interfaces: List<InterfaceSnapshot>): Boolean {
        val l = local?.address?.let(::unmapIpv4) ?: return false
        return interfaces.any { iface ->
            iface.isUp && iface.name.startsWith("eth", ignoreCase = true) &&
                iface.addresses.any { unmapIpv4(it.address).contentEquals(l) }
        }
    }

    /**
     * `interface|IPv4 address` for each Wi-Fi, hotspot and Ethernet interface that is up (see
     * [LanChangeTracker]). IPv6 addresses come seconds after the IPv4 one and rotate, so an
     * interface that has only those counts once.
     */
    fun lanAddressKeys(): Set<String> = lanAddressKeys(snapshotInterfaces())

    internal fun lanAddressKeys(interfaces: List<InterfaceSnapshot>): Set<String> = interfaces
        .filter { it.isUp && !it.isLoopback && isLanInterfaceName(it.name) }
        .flatMap { iface ->
            val v4 = iface.addresses.filterIsInstance<Inet4Address>()
            if (v4.isEmpty() && iface.addresses.isNotEmpty()) listOf("${iface.name}|v6") else v4.map { "${iface.name}|${it.hostAddress}" }
        }
        .toSet()

    /** Wi-Fi, hotspot and Ethernet; not cellular, CLAT, tunnels or USB tethering. */
    internal fun isLanInterfaceName(name: String): Boolean {
        val lower = name.lowercase(Locale.US)
        if (lower.isEmpty()) return false
        return EXCLUDED_PREFIXES.none { lower.startsWith(it) } && USB_TETHER_PREFIXES.none { lower.startsWith(it) }
    }

    private fun unmapIpv4(raw: ByteArray): ByteArray {
        if (raw.size != 16) return raw
        for (i in 0 until 10) if (raw[i].toInt() != 0) return raw
        if ((raw[10].toInt() and 0xFF) != 0xFF || (raw[11].toInt() and 0xFF) != 0xFF) return raw
        return raw.copyOfRange(12, 16)
    }

    private fun prefixMatches(a: ByteArray, b: ByteArray, prefixLength: Int): Boolean {
        if (prefixLength <= 0 || prefixLength > a.size * 8) return false
        var bits = prefixLength
        var i = 0
        while (bits >= 8) {
            if (a[i] != b[i]) return false
            bits -= 8
            i++
        }
        if (bits == 0) return true
        val mask = (0xFF shl (8 - bits)) and 0xFF
        return (a[i].toInt() and mask) == (b[i].toInt() and mask)
    }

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

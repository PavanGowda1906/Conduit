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
    )

    private val EXCLUDED_PREFIXES = listOf(
        "rmnet", "ccmni", "tun", "tap", "ppp", "dummy", "v4-", "clat", "ipsec", "lo",
    )

    private val PREFERRED_LAN_PREFIXES = listOf(
        "ap", "swlan", "softap", "wlan",
    )

    fun localCandidateIps(): List<String> {
        val interfaces = runCatching {
            val raw = NetworkInterface.getNetworkInterfaces() ?: return emptyList()
            Collections.list(raw).map { iface ->
                InterfaceSnapshot(
                    name = iface.name.orEmpty(),
                    isUp = runCatching { iface.isUp }.getOrDefault(false),
                    isLoopback = runCatching { iface.isLoopback }.getOrDefault(false),
                    addresses = Collections.list(iface.inetAddresses),
                )
            }
        }.getOrDefault(emptyList())
        return selectCandidateIps(interfaces)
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

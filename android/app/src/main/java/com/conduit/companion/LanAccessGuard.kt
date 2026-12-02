package com.conduit.companion

import java.net.Inet4Address
import java.net.Inet6Address
import java.net.InetAddress
import java.util.Locale

/**
 * Pure-JVM LAN access controller protecting the phone's TCP listener (`CompanionService`):
 * - Accepts only loopback (`127.0.0.0/8`, `::1`), RFC 1918 private IPv4 (`10/8`, `172.16/12`,
 *   `192.168/16`), IPv4 link-local (`169.254/16`), and IPv6 ULA (`fc00::/7`) / link-local (`fe80::/10`).
 * - Caps concurrent unauthenticated non-loopback handshakes at [maxConcurrentUnauth] (default 2);
 *   loopback USB sockets are never throttled.
 * - Enforces bounded LRU per-IP exponential lockout on pre-auth auth/protocol failures
 *   (5 failures -> 30s, doubling up to 15 minutes; cleared on successful auth or service reset).
 */
class LanAccessGuard(
    private val maxConcurrentUnauth: Int = DEFAULT_MAX_CONCURRENT_UNAUTH,
    private val failureThreshold: Int = DEFAULT_FAILURE_THRESHOLD,
    private val baseLockoutMs: Long = DEFAULT_BASE_LOCKOUT_MS,
    private val maxLockoutMs: Long = DEFAULT_MAX_LOCKOUT_MS,
    private val maxTrackedIps: Int = DEFAULT_MAX_TRACKED_IPS,
    private val clockMs: () -> Long = System::currentTimeMillis,
) {
    enum class AdmitResult {
        LOOPBACK,
        LAN_PERMIT,
        REJECT_DISALLOWED_IP,
        REJECT_LOCKED_OUT,
        REJECT_TOO_MANY_CONCURRENT,
    }

    private data class FailureRecord(
        var failures: Int = 0,
        var lockedUntilMs: Long = 0L,
    )

    private val lock = Any()
    private var inFlightUnauth = 0
    private val ipFailures = object : LinkedHashMap<String, FailureRecord>(16, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, FailureRecord>?): Boolean =
            size > maxTrackedIps
    }

    fun tryAdmit(address: InetAddress?): AdmitResult {
        if (!isAllowedSource(address)) return AdmitResult.REJECT_DISALLOWED_IP
        val addr = address ?: return AdmitResult.REJECT_DISALLOWED_IP
        if (addr.isLoopbackAddress) return AdmitResult.LOOPBACK

        val key = canonicalIpKey(addr)
        val now = clockMs()
        synchronized(lock) {
            val rec = ipFailures[key]
            if (rec != null && rec.lockedUntilMs > now) {
                return AdmitResult.REJECT_LOCKED_OUT
            }
            if (inFlightUnauth >= maxConcurrentUnauth) {
                return AdmitResult.REJECT_TOO_MANY_CONCURRENT
            }
            inFlightUnauth += 1
            return AdmitResult.LAN_PERMIT
        }
    }

    fun releaseUnauthSlot(admit: AdmitResult) {
        if (admit != AdmitResult.LAN_PERMIT) return
        synchronized(lock) {
            if (inFlightUnauth > 0) {
                inFlightUnauth -= 1
            }
        }
    }

    fun recordFailure(address: InetAddress?) {
        val addr = address ?: return
        if (!isAllowedSource(addr) || addr.isLoopbackAddress) return
        val key = canonicalIpKey(addr)
        val now = clockMs()
        synchronized(lock) {
            val rec = ipFailures.getOrPut(key) { FailureRecord() }
            rec.failures += 1
            if (rec.failures >= failureThreshold) {
                val shift = (rec.failures - failureThreshold).coerceAtMost(10)
                val lockoutMs = (baseLockoutMs * (1L shl shift)).coerceAtMost(maxLockoutMs)
                rec.lockedUntilMs = now + lockoutMs
            }
        }
    }

    fun recordSuccess(address: InetAddress?) {
        val addr = address ?: return
        if (addr.isLoopbackAddress) return
        val key = canonicalIpKey(addr)
        synchronized(lock) {
            ipFailures.remove(key)
        }
    }

    fun clear() {
        synchronized(lock) {
            ipFailures.clear()
            inFlightUnauth = 0
        }
    }

    internal fun inFlightCountForTest(): Int = synchronized(lock) { inFlightUnauth }

    internal fun trackedIpCountForTest(): Int = synchronized(lock) { ipFailures.size }

    companion object {
        const val DEFAULT_MAX_CONCURRENT_UNAUTH = 2
        const val DEFAULT_FAILURE_THRESHOLD = 5
        const val DEFAULT_BASE_LOCKOUT_MS = 30_000L
        const val DEFAULT_MAX_LOCKOUT_MS = 15 * 60_000L
        const val DEFAULT_MAX_TRACKED_IPS = 256

        fun isAllowedSource(address: InetAddress?): Boolean {
            if (address == null) return false
            val raw = address.address
            return when {
                raw.size == 4 -> isAllowedIpv4Bytes(raw)
                raw.size == 16 -> {
                    val v4 = extractIpv4Mapped(raw)
                    if (v4 != null) {
                        isAllowedIpv4Bytes(v4)
                    } else {
                        isAllowedIpv6Bytes(raw)
                    }
                }
                else -> false
            }
        }

        fun isPrivateRfc1918Ipv4(address: InetAddress?): Boolean {
            if (address == null) return false
            val raw = when (address) {
                is Inet4Address -> address.address
                is Inet6Address -> extractIpv4Mapped(address.address) ?: return false
                else -> return false
            }
            if (raw.size != 4) return false
            val b0 = raw[0].toInt() and 0xFF
            val b1 = raw[1].toInt() and 0xFF
            return b0 == 10 ||
                (b0 == 172 && b1 in 16..31) ||
                (b0 == 192 && b1 == 168)
        }

        private fun isAllowedIpv4Bytes(raw: ByteArray): Boolean {
            val b0 = raw[0].toInt() and 0xFF
            val b1 = raw[1].toInt() and 0xFF
            // Loopback 127.0.0.0/8
            if (b0 == 127) return true
            // RFC 1918: 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16
            if (b0 == 10) return true
            if (b0 == 172 && b1 in 16..31) return true
            if (b0 == 192 && b1 == 168) return true
            // Link-local 169.254.0.0/16
            if (b0 == 169 && b1 == 254) return true
            return false
        }

        private fun isAllowedIpv6Bytes(raw: ByteArray): Boolean {
            // ::1 loopback
            var isLoopback = true
            for (i in 0 until 15) {
                if (raw[i].toInt() != 0) {
                    isLoopback = false
                    break
                }
            }
            if (isLoopback && raw[15].toInt() == 1) return true

            val b0 = raw[0].toInt() and 0xFF
            val b1 = raw[1].toInt() and 0xFF
            // fc00::/7 ULA
            if ((b0 and 0xFE) == 0xFC) return true
            // fe80::/10 link-local unicast
            if (b0 == 0xFE && (b1 and 0xC0) == 0x80) return true
            return false
        }

        private fun extractIpv4Mapped(raw: ByteArray): ByteArray? {
            if (raw.size != 16) return null
            for (i in 0 until 10) {
                if (raw[i].toInt() != 0) return null
            }
            if ((raw[10].toInt() and 0xFF) != 0xFF || (raw[11].toInt() and 0xFF) != 0xFF) {
                return null
            }
            return raw.copyOfRange(12, 16)
        }

        private fun canonicalIpKey(address: InetAddress): String {
            val raw = address.address
            val keyBytes = if (raw.size == 16) extractIpv4Mapped(raw) ?: raw else raw
            return keyBytes.joinToString("") { "%02x".format(Locale.US, it) }
        }
    }
}

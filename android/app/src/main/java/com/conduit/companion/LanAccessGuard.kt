package com.conduit.companion

import java.net.Inet4Address
import java.net.Inet6Address
import java.net.InetAddress
import java.util.Locale

/**
 * Pure-JVM LAN access controller protecting the phone's TCP listener (`CompanionService`):
 * - Accepts only loopback (`127.0.0.0/8`, `::1`), RFC 1918 private IPv4 (`10/8`, `172.16/12`,
 *   `192.168/16`), IPv4 link-local (`169.254/16`), and IPv6 ULA (`fc00::/7`) / link-local (`fe80::/10`).
 * - F-09: caps concurrent unauthenticated non-loopback handshakes per source address at
 *   [maxUnauthPerSource] (default 2: the Mac's control and bridge sessions can reconnect at once)
 *   and overall at [maxConcurrentUnauth] (default 8), so one LAN peer cannot take every slot;
 *   loopback USB sockets are never throttled here.
 * - Keeps [maxUnauthPerSource] of those slots for the address that last authenticated
 *   ([recordSuccess]), so silent peers with many addresses cannot keep the paired computer out.
 *   Only admission is reserved: that address proves the key like any other and its wrong proofs
 *   lock it out like any other.
 * - Handshakes that merely end early ([recordIncomplete]: sleep, a lost network, a lost dial race)
 *   never lead to a lockout. Each source may have [INCOMPLETE_BURST] at once and then one every
 *   [INCOMPLETE_REFILL_MS]; all sources but the last authenticated one also share a larger
 *   allowance, so changing addresses does not buy unlimited key exchanges.
 * - Enforces a bounded per-IP exponential lockout on pre-auth auth/protocol failures
 *   (5 failures -> 30s, doubling up to 15 minutes; cleared on successful auth or service reset).
 *   A record that is locked out is never evicted: when the table is full of them, new sources
 *   are refused instead, so a peer with many addresses cannot evict its own lockouts.
 */
class LanAccessGuard(
    private val maxConcurrentUnauth: Int = DEFAULT_MAX_CONCURRENT_UNAUTH,
    private val maxUnauthPerSource: Int = DEFAULT_MAX_UNAUTH_PER_SOURCE,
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
        /** Too many handshakes ended early lately; a new one is accepted within seconds. */
        REJECT_TOO_MANY_INCOMPLETE,
    }

    private data class FailureRecord(
        var failures: Int = 0,
        var lockedUntilMs: Long = 0L,
    )

    /** Unfinished handshakes: [burst] at once, then one per [refillMs]. Never blocks for longer than that. */
    private class Allowance(private val burst: Int, private val refillMs: Long) {
        private var used = 0
        private var since = 0L

        private fun refill(now: Long) {
            val earned = (now - since) / refillMs
            if (earned >= used) {
                used = 0
                since = now
            } else if (earned > 0) {
                used -= earned.toInt()
                since += earned * refillMs
            }
        }

        fun isSpent(now: Long): Boolean {
            refill(now)
            return used >= burst
        }

        fun spend(now: Long) {
            refill(now)
            if (used < burst) used += 1
        }
    }

    /** The address that last authenticated, with its own failure record outside the shared table. */
    private class Trusted(val key: String) {
        val record = FailureRecord()
    }

    private val lock = Any()
    private var trusted: Trusted? = null

    /** Per source, access-ordered; dropping the eldest is safe because [strangers] still counts. */
    private val incomplete = object : LinkedHashMap<String, Allowance>(16, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, Allowance>): Boolean = size > maxTrackedIps
    }

    /** Shared by every source except [trusted]. */
    private var strangers = strangerAllowance()

    private fun strangerAllowance() = Allowance(STRANGER_BURST, STRANGER_REFILL_MS)

    private var inFlightUnauth = 0

    /** Unauthenticated sockets in flight per source key (F-09). */
    private val inFlightBySource = HashMap<String, Int>()

    /** Bumped by [clear]: a slot taken before it is not given back twice. */
    private var generation = 0

    /** Access-ordered: the eldest entry is the least recently seen source. */
    private val ipFailures = LinkedHashMap<String, FailureRecord>(16, 0.75f, true)

    /** One admitted LAN socket; hand it back to [releaseUnauthSlot] exactly once. */
    class Permit internal constructor(internal val key: String, internal val generation: Int) {
        /** Guarded by the guard's lock. */
        internal var released = false
    }

    fun tryAdmit(address: InetAddress?): AdmitResult = admit(address).first

    /**
     * Like [tryAdmit], plus the [Permit] a [AdmitResult.LAN_PERMIT] holds until the handshake
     * ends ([releaseUnauthSlot]).
     */
    fun admit(address: InetAddress?): Pair<AdmitResult, Permit?> {
        if (!isAllowedSource(address)) return AdmitResult.REJECT_DISALLOWED_IP to null
        val addr = address ?: return AdmitResult.REJECT_DISALLOWED_IP to null
        if (addr.isLoopbackAddress) return AdmitResult.LOOPBACK to null

        val key = canonicalIpKey(addr)
        val now = clockMs()
        synchronized(lock) {
            val known = trusted?.takeIf { it.key == key }
            val rec = known?.record ?: ipFailures[key]
            if (rec != null && rec.lockedUntilMs > now) {
                return AdmitResult.REJECT_LOCKED_OUT to null
            }
            // A source that could not be tracked if it failed: refused while the table is full
            // of live lockouts (never evict one to make room).
            if (rec == null && ipFailures.size >= maxTrackedIps && !hasEvictableLocked(now)) {
                return AdmitResult.REJECT_LOCKED_OUT to null
            }
            if (incomplete[key]?.isSpent(now) == true || (known == null && strangers.isSpent(now))) {
                return AdmitResult.REJECT_TOO_MANY_INCOMPLETE to null
            }
            val mine = inFlightBySource[key] ?: 0
            if (mine >= maxUnauthPerSource || (known == null && !strangerSlotFreeLocked())) {
                return AdmitResult.REJECT_TOO_MANY_CONCURRENT to null
            }
            inFlightUnauth += 1
            inFlightBySource[key] = mine + 1
            return AdmitResult.LAN_PERMIT to Permit(key, generation)
        }
    }

    /** The last authenticated address needs no free slot here: at most [maxUnauthPerSource] are kept for it. */
    private fun strangerSlotFreeLocked(): Boolean {
        val known = trusted ?: return inFlightUnauth < maxConcurrentUnauth
        val others = inFlightUnauth - (inFlightBySource[known.key] ?: 0)
        return others < maxConcurrentUnauth - maxUnauthPerSource
    }

    /** Gives back the slot [permit] holds; a permit from before [clear] is ignored. */
    fun releaseUnauthSlot(permit: Permit?) {
        val p = permit ?: return
        synchronized(lock) {
            if (p.generation != generation || p.released) return
            p.released = true
            val mine = inFlightBySource[p.key] ?: return
            if (mine <= 1) inFlightBySource.remove(p.key) else inFlightBySource[p.key] = mine - 1
            if (inFlightUnauth > 0) inFlightUnauth -= 1
        }
    }

    /** A handshake from [address] ended before it proved anything, right or wrong. */
    fun recordIncomplete(address: InetAddress?) {
        val addr = address ?: return
        if (!isAllowedSource(addr) || addr.isLoopbackAddress) return
        val key = canonicalIpKey(addr)
        val now = clockMs()
        synchronized(lock) {
            incomplete.getOrPut(key) { Allowance(INCOMPLETE_BURST, INCOMPLETE_REFILL_MS) }.spend(now)
            if (trusted?.key != key) strangers.spend(now)
        }
    }

    /** A handshake from [address] was wrong: a bad proof or garbage. */
    fun recordFailure(address: InetAddress?) {
        val addr = address ?: return
        if (!isAllowedSource(addr) || addr.isLoopbackAddress) return
        val key = canonicalIpKey(addr)
        val now = clockMs()
        synchronized(lock) {
            val rec = trusted?.takeIf { it.key == key }?.record ?: ipFailures[key] ?: run {
                if (ipFailures.size >= maxTrackedIps && !evictOneLocked(now)) return
                FailureRecord().also { ipFailures[key] = it }
            }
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
        val now = clockMs()
        synchronized(lock) {
            ipFailures.remove(key)
            incomplete.remove(key)
            val before = trusted
            trusted = Trusted(key)
            // Another address takes the place: the old one's failures still count.
            if (before != null && before.key != key && before.record.failures > 0 &&
                (ipFailures.size < maxTrackedIps || evictOneLocked(now))
            ) {
                ipFailures[before.key] = before.record
            }
        }
    }

    fun clear() {
        synchronized(lock) {
            ipFailures.clear()
            incomplete.clear()
            strangers = strangerAllowance()
            trusted = null
            inFlightUnauth = 0
            inFlightBySource.clear()
            generation += 1
        }
    }

    private fun hasEvictableLocked(now: Long): Boolean = ipFailures.values.any { it.lockedUntilMs <= now }

    /** Drops the least recently seen record that is not locked out; false when all are. */
    private fun evictOneLocked(now: Long): Boolean {
        val it = ipFailures.entries.iterator()
        while (it.hasNext()) {
            if (it.next().value.lockedUntilMs <= now) {
                it.remove()
                return true
            }
        }
        return false
    }

    internal fun inFlightCountForTest(): Int = synchronized(lock) { inFlightUnauth }

    internal fun trackedIpCountForTest(): Int = synchronized(lock) { ipFailures.size }

    internal fun trackedIncompleteCountForTest(): Int = synchronized(lock) { incomplete.size }

    companion object {
        const val DEFAULT_MAX_CONCURRENT_UNAUTH = 8
        const val DEFAULT_MAX_UNAUTH_PER_SOURCE = 2
        const val DEFAULT_FAILURE_THRESHOLD = 5
        const val DEFAULT_BASE_LOCKOUT_MS = 30_000L
        const val DEFAULT_MAX_LOCKOUT_MS = 15 * 60_000L
        const val DEFAULT_MAX_TRACKED_IPS = 256

        /** 20 unfinished handshakes a minute per source: a computer that keeps losing its network makes far fewer. */
        const val INCOMPLETE_BURST = 20
        const val INCOMPLETE_REFILL_MS = 3_000L

        /** 120 a minute for all unknown addresses together. */
        const val STRANGER_BURST = 120
        const val STRANGER_REFILL_MS = 500L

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

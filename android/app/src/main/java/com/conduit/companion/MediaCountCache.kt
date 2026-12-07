package com.conduit.companion

/**
 * Audit F-55: a media page used to run a full count query (a second MediaStore scan) on every
 * page. The total is now taken, in order, from: the provider's own `EXTRA_TOTAL_COUNT`; the page
 * itself when it is the last one (`offset + rows`); the count remembered from an earlier page of
 * the same query within [ttlMs]; and only then a count query. The first page (offset 0) that is
 * not also the last always counts, so a fresh listing never shows a stale total.
 */
class MediaCountCache(
    private val ttlMs: Long = TTL_MS,
    private val now: () -> Long = System::currentTimeMillis,
) {
    private class Entry(val key: String, val total: Int, val atMs: Long)

    private var last: Entry? = null

    @Synchronized
    fun total(key: String, offset: Long, rows: Int, limit: Long, providerTotal: Int?, count: () -> Int): Int {
        val t = now()
        val value = when {
            providerTotal != null && providerTotal >= 0 -> providerTotal
            rows < limit && (rows > 0 || offset == 0L) -> clampTotal(offset + rows)
            offset > 0 -> last?.takeIf { it.key == key && t - it.atMs <= ttlMs && it.total >= offset + rows }?.total
                ?: count()
            else -> count()
        }
        last = Entry(key, value, t)
        return value
    }

    private fun clampTotal(v: Long): Int = v.coerceAtMost(Int.MAX_VALUE.toLong()).toInt()

    companion object {
        const val TTL_MS = 30_000L

        fun key(category: MediaCategory, search: String): String = "${category.name}\u0000${search.trim()}"
    }
}

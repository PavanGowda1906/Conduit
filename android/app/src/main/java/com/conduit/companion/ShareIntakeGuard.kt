package com.conduit.companion

import java.io.File
import java.io.InputStream
import java.util.Locale

/**
 * Pure checks for files arriving through the share sheet or the "Send files" picker (F-17).
 * Another app can start the exported share target, and Conduit opens the stream with its own
 * identity, so URIs that point back into Conduit's own providers are refused, and every copy
 * is bounded by a per-file limit, a total for the copies an intent has on disk at one time and the free space left.
 */
object ShareIntakeGuard {
    /** Only `content://` URIs from another app's provider are copied. */
    fun isAcceptedSource(scheme: String?, authority: String?, ownAuthorities: Set<String>, packageName: String): Boolean {
        if (scheme != "content") return false
        val host = normalizeAuthority(authority) ?: return false
        return !isOwnAuthority(host, ownAuthorities, packageName)
    }

    /** True when [authority] (already normalized) belongs to Conduit's own package. */
    fun isOwnAuthority(authority: String, ownAuthorities: Set<String>, packageName: String): Boolean {
        val a = authority.lowercase(Locale.ROOT)
        val pkg = packageName.lowercase(Locale.ROOT)
        if (ownAuthorities.any { it.trim().lowercase(Locale.ROOT) == a }) return true
        // Belt and braces for providers merged from libraries (`<pkg>.androidx-startup`, ...).
        return pkg.isNotEmpty() && (a == pkg || a.startsWith("$pkg."))
    }

    /** Drops a cross-user `userId@` prefix; null for a missing or blank authority. */
    fun normalizeAuthority(authority: String?): String? {
        val host = authority?.substringAfterLast('@')?.trim().orEmpty()
        return host.ifEmpty { null }
    }

    /** Splits `ProviderInfo.authority` values (which may hold several `;`-separated names). */
    fun splitAuthorities(raw: Iterable<String?>): Set<String> =
        raw.flatMap { it.orEmpty().split(';') }.map { it.trim() }.filter { it.isNotEmpty() }.toSet()
}

/** Holds one thing for several users: the same file can be in two sends at once, and only the last may let go of it. */
class SharedHold<T> {
    private val users = HashMap<T, Int>()

    /** [take] may fail: reading then fails too, and that is reported. */
    fun keep(what: T, take: () -> Unit) = synchronized(users) {
        users[what] = (users[what] ?: 0) + 1
        runCatching(take)
        Unit
    }

    fun drop(what: T, letGo: () -> Unit) = synchronized(users) {
        val left = (users.remove(what) ?: 1) - 1
        if (left > 0) users[what] = left else runCatching(letGo)
        Unit
    }
}

/** Why a copy stopped; [Ok] keeps going. */
enum class CopyVerdict {
    Ok,

    /** This file is over the per-file limit: skip it, later files may still fit. */
    FileTooLarge,

    /** The copies of this intent use up their total: go on once some are deleted. */
    IntentLimit,

    /** Writing more would leave less than the safety margin free: go on once some copies are deleted. */
    LowSpace,
}

/**
 * One budget per share intent, shared by every file in it. [freeSpace] is the usable space of
 * the staging volume; it is re-read at least every [checkIntervalBytes] so a provider that
 * declares no size (or lies) still cannot fill the phone.
 */
class ShareCopyBudget(
    private val freeSpace: () -> Long,
    private val maxFileBytes: Long = ShareCodec.MAX_FILE_BYTES,
    private val maxTotalBytes: Long = MAX_INTENT_BYTES,
    private val marginBytes: Long = FREE_SPACE_MARGIN,
    private val checkIntervalBytes: Long = SPACE_CHECK_INTERVAL,
) {
    var totalBytes = 0L
        private set
    private var fileBytes = 0L
    private var sinceCheck = 0L
    private var knownFree = 0L

    /** Called before opening a file; [declared] is the provider's size or -1. */
    fun beginFile(declared: Long): CopyVerdict {
        fileBytes = 0L
        if (totalBytes >= maxTotalBytes) return CopyVerdict.IntentLimit
        if (declared > maxFileBytes) return CopyVerdict.FileTooLarge
        if (declared > 0 && totalBytes + declared > maxTotalBytes) return CopyVerdict.IntentLimit
        knownFree = freeSpace()
        sinceCheck = 0L
        if (knownFree - maxOf(declared, 0L) < marginBytes) return CopyVerdict.LowSpace
        return CopyVerdict.Ok
    }

    /** Called before writing [n] more bytes of the current file. */
    fun accept(n: Int): CopyVerdict {
        if (fileBytes + n > maxFileBytes) return CopyVerdict.FileTooLarge
        if (totalBytes + n > maxTotalBytes) return CopyVerdict.IntentLimit
        if (sinceCheck + n > checkIntervalBytes) {
            knownFree = freeSpace()
            sinceCheck = 0L
        }
        // Space still free after this write, counting what was written since the last read.
        if (knownFree - sinceCheck - n < marginBytes) return CopyVerdict.LowSpace
        fileBytes += n
        totalBytes += n
        sinceCheck += n
        return CopyVerdict.Ok
    }

    /** Hands back the bytes of a file that was abandoned and deleted. */
    fun abandonFile() {
        totalBytes -= fileBytes
        fileBytes = 0L
    }

    /** Hands back the [bytes] of a finished copy that was deleted again. */
    fun giveBack(bytes: Long) {
        totalBytes -= bytes
    }

    companion object {
        /** Per-intent cap on the copies kept at one time: four maximum-size files. */
        const val MAX_INTENT_BYTES = 4 * ShareCodec.MAX_FILE_BYTES
        const val FREE_SPACE_MARGIN = 64L * 1024 * 1024
        const val SPACE_CHECK_INTERVAL = 16L * 1024 * 1024
    }
}

/** Copies one stream into a staging slot under [budget]; deletes the slot on any refusal. */
object ShareCopier {
    class Result(val verdict: CopyVerdict, val bytes: Long)

    fun copy(src: InputStream, dest: File, budget: ShareCopyBudget, bufferSize: Int = 256 * 1024): Result {
        var written = 0L
        var verdict = CopyVerdict.Ok
        try {
            dest.outputStream().use { out ->
                val buf = ByteArray(bufferSize)
                while (true) {
                    val n = src.read(buf)
                    if (n < 0) break
                    verdict = budget.accept(n)
                    if (verdict != CopyVerdict.Ok) break
                    out.write(buf, 0, n)
                    written += n
                }
            }
        } catch (e: Throwable) {
            // IOException, or a SecurityException from a revoked grant: never keep a partial copy.
            budget.abandonFile()
            dest.delete()
            throw e
        }
        if (verdict != CopyVerdict.Ok) {
            budget.abandonFile()
            dest.delete()
            return Result(verdict, 0L)
        }
        return Result(CopyVerdict.Ok, written)
    }
}

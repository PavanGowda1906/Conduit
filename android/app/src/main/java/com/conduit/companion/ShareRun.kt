package com.conduit.companion

import java.io.IOException
import java.io.InputStream

/** One chosen file when its turn comes; [size] is what its app says, -1 when it doesn't. */
class ShareSource(val name: String, val mime: String, val size: Long, val open: () -> InputStream?)

/** The computer, as far as a [ShareRun] needs it. */
interface ShareLink {
    /** False once the user unpaired, paused or turned Conduit off: what is left must not reach a later computer. */
    val wanted: Boolean
    val connected: Boolean

    /** Tells the computer about a share; false when that didn't work. */
    fun announce(event: ShareEvent): Boolean
}

/** How far a send is: [sent] files are on the computer; [waiting] while the link to it is down. */
data class ShareProgress(val sent: Int, val waiting: Boolean)

/** How a send ended. The numbers after [sent] say why the others are missing; all together make [chosen]. */
data class ShareReport(
    val chosen: Int,
    /** Fetched by the computer, not only offered to it. */
    val sent: Int,
    val unreadable: Int = 0,
    val tooLarge: Int = 0,
    val noSpace: Int = 0,
    /** The connection was lost and didn't come back, or was ended on the phone. */
    val cutOff: Int = 0,
    /** Offered, but the computer didn't take them. */
    val refused: Int = 0,
)

/**
 * Sends any number of files, one share of at most [ShareCodec.MAX_FILES] after the other: copies, tells the
 * computer, waits until it has fetched them, deletes the copies. So only one share takes up space at a time, and
 * the computer never saves two shares of one send at once (two files of the same name would collide there).
 * Files the computer didn't fetch, because the link broke or it stopped at one of them, are offered again.
 * Pure JVM; [send] blocks.
 */
class ShareRun(
    private val staging: ShareStaging,
    private val link: ShareLink,
    private val budget: ShareCopyBudget = ShareCopyBudget(freeSpace = staging::usableSpace),
    private val clock: () -> Long = { System.nanoTime() / 1_000_000 },
    private val idleMs: Long = IDLE_MS,
    private val offlineMs: Long = OFFLINE_MS,
    private val pollMs: Long = POLL_MS,
    private val onProgress: (ShareProgress) -> Unit = {},
) {
    private var sent = 0
    private var unreadable = 0
    private var tooLarge = 0
    private var noSpace = 0

    /** Sends the files 0 until [count]; [source] opens one of them, null when it can't be read. */
    fun send(count: Int, source: (Int) -> ShareSource?): ShareReport {
        // Reserved so the periodic sweep leaves the copies alone. Not a share itself: those come and go meanwhile.
        val dir = staging.beginShare()
        val chosen = ArrayDeque((0 until count).toList())
        val copied = ArrayDeque<StagedFile>()
        // The computer stopped at these. Each comes once more after all others, alone: so it holds nobody up, and
        // what becomes of it can't be mistaken for what became of its neighbour.
        val aside = ArrayDeque<StagedFile>()
        val hadSecondChance = HashSet<StagedFile>()
        var inVain = 0
        var lost = false
        try {
            while (inVain < MAX_IN_VAIN) {
                copyUpToOneShare(dir, chosen, copied, nothingElseHere = aside.isEmpty(), source)
                if (copied.isEmpty()) copied += aside.removeFirstOrNull() ?: break
                val share = copied.take(ShareCodec.MAX_FILES)
                val offer = announce(share)
                val end = if (offer == null) End.LinkLost else awaitEnd(offer)
                val arrived = share.filterIndexed { i, _ -> offer != null && offer.hasArrived(i) }.toSet()
                offer?.let { staging.release(it.id) }
                arrived.forEach(::delete)
                copied -= arrived
                sent += arrived.size
                lost = end == End.LinkLost
                if (lost) break
                inVain = if (arrived.isEmpty()) inVain + 1 else 0
                if (end == End.Released && arrived.size < share.size) {
                    val stoppedAt = share.first { it !in arrived }
                    copied -= stoppedAt
                    if (hadSecondChance.add(stoppedAt)) aside += stoppedAt else delete(stoppedAt)
                }
            }
        } finally {
            staging.release(dir)
        }
        val rest = count - sent - unreadable - tooLarge - noSpace
        val cutOff = if (lost || !link.wanted) rest else 0
        return ShareReport(count, sent, unreadable, tooLarge, noSpace, cutOff, refused = rest - cutOff)
    }

    private fun delete(f: StagedFile) {
        f.file.delete()
        budget.giveBack(f.meta.sizeBytes)
    }

    private fun copyUpToOneShare(
        dir: Long,
        chosen: ArrayDeque<Int>,
        copied: ArrayDeque<StagedFile>,
        nothingElseHere: Boolean,
        source: (Int) -> ShareSource?,
    ) {
        while (copied.size < ShareCodec.MAX_FILES && chosen.isNotEmpty() && link.wanted) {
            val i = chosen.first()
            val verdict = try {
                copy(dir, i, source, copied)
            } catch (_: IOException) {
                null
            } catch (_: RuntimeException) {
                null // a taken-back right (SecurityException), or another app's provider at fault
            }
            when (verdict) {
                CopyVerdict.Ok -> Unit
                CopyVerdict.FileTooLarge -> tooLarge++
                CopyVerdict.LowSpace, CopyVerdict.IntentLimit -> {
                    // Its turn comes again once the copies made so far are fetched and deleted.
                    if (copied.isNotEmpty() || !nothingElseHere) return
                    noSpace++
                }
                null -> unreadable++
            }
            chosen.removeFirst()
        }
    }

    /** Null when the file can't be read. */
    private fun copy(dir: Long, i: Int, source: (Int) -> ShareSource?, copied: ArrayDeque<StagedFile>): CopyVerdict? {
        val from = source(i) ?: return null
        val start = budget.beginFile(from.size)
        if (start != CopyVerdict.Ok) return start
        val dest = staging.slotFile(dir, i)
        val result = (from.open() ?: return null).use { ShareCopier.copy(it, dest, budget) }
        if (result.verdict == CopyVerdict.Ok) copied += StagedFile(SharedFileMeta(from.name, from.mime, result.bytes), dest)
        return result.verdict
    }

    /** Tells the computer about [files], once it is connected; null when it doesn't come back. */
    private fun announce(files: List<StagedFile>): ShareOffer? {
        val start = clock()
        while (link.wanted && clock() - start <= offlineMs) {
            onProgress(ShareProgress(sent, waiting = !link.connected))
            if (link.connected) {
                val offer = staging.register(staging.newShareId(), files)
                if (link.announce(ShareEvent(offer.id, ShareContent.Files(files.map { it.meta })))) return offer
                staging.release(offer.id)
            }
            Thread.sleep(pollMs)
        }
        return null
    }

    private enum class End { Released, LeftAlone, LinkLost }

    private fun awaitEnd(offer: ShareOffer): End {
        var reads = 0
        var lastUp = clock()
        var quietSince = lastUp
        while (link.wanted) {
            offer.awaitRelease(pollMs)
            if (offer.released) return End.Released
            onProgress(ShareProgress(sent + offer.files.indices.count(offer::hasArrived), waiting = !link.connected))
            val now = clock()
            if (link.connected) lastUp = now
            if (now - lastUp > offlineMs) return End.LinkLost
            // After a gap the computer gets the full time again to come back to this share.
            if (offer.reads != reads || !link.connected) quietSince = now
            reads = offer.reads
            if (now - quietSince > idleMs) return End.LeftAlone
        }
        return End.LinkLost
    }

    companion object {
        /** Longer than the slowest single read takes; a computer that is still busy with the share keeps reading. */
        const val IDLE_MS = 60_000L

        /** How long a lost link may take to come back. */
        const val OFFLINE_MS = 3 * 60_000L
        private const val POLL_MS = 500L

        /** Shares in a row of which nothing arrived (a full disk, say) before the rest is given up. */
        private const val MAX_IN_VAIN = 2
    }
}

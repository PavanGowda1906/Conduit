package com.conduit.companion

import android.content.Context
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.OpenableColumns
import java.io.File
import java.io.IOException

/**
 * Copies picked or shared files into the app's private staging area, announces them to the Mac
 * with `handoff.share`, and leaves the Mac to pull them over the encrypted tunnel. Shared by the
 * Share Sheet target and the in-app "Send files" picker. Blocking: call off the main thread,
 * while the caller still holds the read grants. Nothing about the content is logged.
 */
object ShareSender {
    fun sendFiles(context: Context, uris: List<Uri>): Boolean {
        val staging = ShareHandoff.staging(context)
        // Reserved so the periodic sweep leaves this half-copied share alone.
        val id = staging.beginShare()
        val staged = ArrayList<StagedFile>()
        val own = ownAuthorities(context)
        val budget = ShareCopyBudget(freeSpace = staging::usableSpace)
        try {
            for ((i, uri) in uris.withIndex()) {
                if (staged.size >= ShareCodec.MAX_FILES) break
                val outcome = copyOne(context, own, staging, budget, id, staged.size, uri, i)
                outcome.file?.let(staged::add)
                // Out of space or over the intent total: the remaining files would fail too.
                if (outcome.verdict == CopyVerdict.IntentLimit || outcome.verdict == CopyVerdict.LowSpace) break
            }
            if (staged.isEmpty()) {
                staging.release(id)
                return false
            }
            staging.register(id, staged)
            val sent = CompanionService.pushShare(ShareEvent(id, ShareContent.Files(staged.map { it.meta })))
            if (!sent) staging.release(id)
            return sent
        } catch (e: Throwable) {
            staging.release(id)
            throw e
        }
    }

    private class Outcome(val file: StagedFile?, val verdict: CopyVerdict)

    /** Every authority Conduit's own package declares, so its providers are never a share source. */
    private fun ownAuthorities(context: Context): Set<String> = runCatching {
        val pm = context.packageManager
        val info = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            pm.getPackageInfo(context.packageName, PackageManager.PackageInfoFlags.of(PackageManager.GET_PROVIDERS.toLong()))
        } else {
            @Suppress("DEPRECATION")
            pm.getPackageInfo(context.packageName, PackageManager.GET_PROVIDERS)
        }
        ShareIntakeGuard.splitAuthorities(info.providers.orEmpty().map { it.authority })
    }.getOrDefault(emptySet())

    private fun copyOne(
        context: Context,
        own: Set<String>,
        staging: ShareStaging,
        budget: ShareCopyBudget,
        shareId: Long,
        slot: Int,
        uri: Uri,
        ordinal: Int,
    ): Outcome {
        val skip = Outcome(null, CopyVerdict.Ok)
        // Only content:// grants from another app's provider are honored: file:// would let a
        // sender name our private files, and our own authorities would make Conduit a confused
        // deputy for its own providers (F-17). Checked before the first query touches the URI.
        if (!ShareIntakeGuard.isAcceptedSource(uri.scheme, uri.authority, own, context.packageName)) return skip
        val contentResolver = context.contentResolver
        var name: String? = null
        var declared = -1L
        runCatching {
            contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use { c ->
                if (c.moveToFirst()) {
                    name = c.getString(0)
                    if (!c.isNull(1)) declared = c.getLong(1)
                }
            }
        }
        val start = budget.beginFile(declared)
        if (start != CopyVerdict.Ok) return Outcome(null, start)
        val dest = staging.slotFile(shareId, slot)
        val result = try {
            val input = contentResolver.openInputStream(uri) ?: return skip
            input.use { src -> ShareCopier.copy(src, dest, budget, COPY_BUFFER) }
        } catch (_: IOException) {
            dest.delete()
            return skip
        } catch (_: SecurityException) {
            dest.delete()
            return skip
        }
        if (result.verdict != CopyVerdict.Ok) return Outcome(null, result.verdict)
        val rawMime = runCatching { contentResolver.getType(uri) }.getOrNull().orEmpty()
        val mime = if (rawMime.isNotEmpty() && rawMime.length <= ShareCodec.MAX_MIME_LEN && rawMime.none { Character.isISOControl(it) }) {
            rawMime
        } else {
            "application/octet-stream"
        }
        val meta = SharedFileMeta(ShareIntentClassifier.sanitizeName(name, ordinal), mime, result.bytes)
        return Outcome(StagedFile(meta, File(dest.path)), CopyVerdict.Ok)
    }

    private const val COPY_BUFFER = 256 * 1024
}

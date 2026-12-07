package com.conduit.companion

import android.content.ContentResolver
import android.content.Context
import android.net.Uri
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
        val id = staging.newShareId()
        val staged = ArrayList<StagedFile>()
        try {
            for ((i, uri) in uris.withIndex()) {
                if (staged.size >= ShareCodec.MAX_FILES) break
                copyOne(context.contentResolver, staging, id, staged.size, uri, i)?.let(staged::add)
            }
            if (staged.isEmpty()) return false
            staging.register(id, staged)
            val sent = CompanionService.pushShare(ShareEvent(id, ShareContent.Files(staged.map { it.meta })))
            if (!sent) staging.release(id)
            return sent
        } catch (e: Throwable) {
            staging.release(id)
            throw e
        }
    }

    private fun copyOne(contentResolver: ContentResolver, staging: ShareStaging, shareId: Long, slot: Int, uri: Uri, ordinal: Int): StagedFile? {
        // Only content:// grants are honored; file:// would let another app name our private files.
        if (uri.scheme != "content") return null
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
        if (declared > ShareCodec.MAX_FILE_BYTES) return null
        val dest = staging.slotFile(shareId, slot)
        if (declared > 0 && dest.parentFile!!.usableSpace < declared + FREE_SPACE_MARGIN) return null
        var total = 0L
        try {
            val input = contentResolver.openInputStream(uri) ?: return null
            input.use { src ->
                dest.outputStream().use { out ->
                    val buf = ByteArray(COPY_BUFFER)
                    while (true) {
                        val n = src.read(buf)
                        if (n < 0) break
                        total += n
                        if (total > ShareCodec.MAX_FILE_BYTES) throw IOException("too large")
                        out.write(buf, 0, n)
                    }
                }
            }
        } catch (_: IOException) {
            dest.delete()
            return null
        } catch (_: SecurityException) {
            dest.delete()
            return null
        }
        val rawMime = contentResolver.getType(uri).orEmpty()
        val mime = if (rawMime.isNotEmpty() && rawMime.length <= ShareCodec.MAX_MIME_LEN && rawMime.none { Character.isISOControl(it) }) {
            rawMime
        } else {
            "application/octet-stream"
        }
        return StagedFile(SharedFileMeta(ShareIntentClassifier.sanitizeName(name, ordinal), mime, total), File(dest.path))
    }

    private const val COPY_BUFFER = 256 * 1024
    private const val FREE_SPACE_MARGIN = 64L * 1024 * 1024
}

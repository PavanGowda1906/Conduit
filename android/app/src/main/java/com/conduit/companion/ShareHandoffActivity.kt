package com.conduit.companion

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.provider.OpenableColumns
import android.widget.Toast
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.IntentCompat
import java.io.File
import java.io.IOException

/**
 * Android Share Sheet target. Links and text go straight to the Mac. Files are copied into the
 * app's private staging area (so the share grant is not needed later), announced to the Mac with
 * `handoff.share`, and then pulled by the Mac over the encrypted tunnel. Nothing is sent when the
 * Mac is not connected, and nothing about the content is logged.
 */
class ShareHandoffActivity : AppCompatActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val action = intent?.action
        if (action != Intent.ACTION_SEND && action != Intent.ACTION_SEND_MULTIPLE) {
            finish()
            return
        }
        if (!CompanionService.hasActiveSession()) {
            toast(R.string.share_not_connected)
            finish()
            return
        }
        val uris = streamUris(intent)
        val textContent = if (uris.isEmpty()) {
            ShareIntentClassifier.classifyText(intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString())
                ?: run {
                    toast(R.string.share_nothing)
                    finish()
                    return
                }
        } else {
            null
        }
        // Keep the activity alive until copying finishes: it holds the temporary read grants.
        Thread({
            val ok = try {
                if (textContent != null) {
                    sendText(textContent)
                } else {
                    stageAndSend(uris)
                }
            } catch (_: IOException) {
                false
            } catch (_: RuntimeException) {
                false
            }
            runOnUiThread {
                toast(if (ok) R.string.share_sent else R.string.share_failed)
                finish()
            }
        }, "conduit-share").apply {
            isDaemon = true
            start()
        }
    }

    private fun sendText(content: ShareContent): Boolean {
        val id = ShareHandoff.staging(this).newShareId()
        return CompanionService.pushShare(ShareEvent(id, content))
    }

    private fun stageAndSend(uris: List<Uri>): Boolean {
        val staging = ShareHandoff.staging(this)
        val id = staging.newShareId()
        val staged = ArrayList<StagedFile>()
        try {
            for ((i, uri) in uris.withIndex()) {
                if (staged.size >= ShareCodec.MAX_FILES) break
                copyOne(staging, id, staged.size, uri, i)?.let(staged::add)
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

    private fun copyOne(staging: ShareStaging, shareId: Long, slot: Int, uri: Uri, ordinal: Int): StagedFile? {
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

    private fun streamUris(intent: Intent): List<Uri> {
        val out = ArrayList<Uri>()
        IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java)?.let(out::add)
        IntentCompat.getParcelableArrayListExtra(intent, Intent.EXTRA_STREAM, Uri::class.java)?.let(out::addAll)
        return out.distinct()
    }

    private fun toast(res: Int) {
        Toast.makeText(applicationContext, res, Toast.LENGTH_SHORT).show()
    }

    private companion object {
        const val COPY_BUFFER = 256 * 1024
        const val FREE_SPACE_MARGIN = 64L * 1024 * 1024
    }
}

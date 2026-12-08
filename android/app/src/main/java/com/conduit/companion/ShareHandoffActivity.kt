package com.conduit.companion

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.widget.Toast
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.IntentCompat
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
            // A sender controls the extras: a bad Parcelable must not crash the activity (F-17).
            val raw = runCatching { intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString() }.getOrNull()
            ShareIntentClassifier.classifyText(raw)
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
                    ShareSender.sendFiles(this, uris)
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

    /** Unparcels guarded: a malformed or hostile `EXTRA_STREAM` yields no URIs instead of a crash. */
    private fun streamUris(intent: Intent): List<Uri> {
        val out = ArrayList<Uri>()
        runCatching { IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java) }.getOrNull()?.let(out::add)
        runCatching { IntentCompat.getParcelableArrayListExtra(intent, Intent.EXTRA_STREAM, Uri::class.java) }
            .getOrNull()?.filterNotNull()?.let(out::addAll)
        return out.distinct()
    }

    private fun toast(res: Int) {
        Toast.makeText(applicationContext, res, Toast.LENGTH_SHORT).show()
    }
}

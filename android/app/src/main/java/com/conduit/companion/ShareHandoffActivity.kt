package com.conduit.companion

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.widget.Toast
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.IntentCompat
import java.io.IOException

/**
 * Android Share Sheet target. Links and text go straight to the Mac. Files are sent
 * by [ShareSender], which goes on after this screen is closed. Nothing is sent when the Mac is not
 * connected, and nothing about the content is logged.
 */
class ShareHandoffActivity : AppCompatActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val action = intent?.action
        if (action != Intent.ACTION_SEND && action != Intent.ACTION_SEND_MULTIPLE) {
            finish()
            return
        }
        if (!CompanionService.isClientConnected) {
            Toast.makeText(applicationContext, NotConnected.text(this), Toast.LENGTH_LONG).show()
            finish()
            return
        }
        val uris = streamUris(intent)
        if (uris.isNotEmpty()) {
            ShareSender.sendAndClose(this, uris, R.string.share_sent)
            return
        }
        // A sender controls the extras: a bad Parcelable must not crash the activity (F-17).
        val raw = runCatching { intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString() }.getOrNull()
        val textContent = ShareIntentClassifier.classifyText(raw)
            ?: run {
                toast(R.string.share_nothing)
                finish()
                return
            }
        Thread({
            val ok = try {
                sendText(textContent)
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

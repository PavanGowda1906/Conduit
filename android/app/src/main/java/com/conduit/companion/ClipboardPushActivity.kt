package com.conduit.companion

import android.os.Bundle
import android.widget.Toast
import androidx.appcompat.app.AppCompatActivity

/**
 * Transparent trampoline for the Quick Settings tile and the "Send Clipboard to Mac" notification
 * action. Android 10+ lets only the focused app read the clipboard, so this activity takes focus
 * for a moment, reads the clip once, pushes it over the encrypted tunnel and finishes. The text is
 * never logged or stored.
 */
class ClipboardPushActivity : AppCompatActivity() {
    private var handled = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (!CompanionService.isClientConnected) {
            finishWith(NotConnected.text(this), Toast.LENGTH_LONG)
        }
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (!hasFocus || handled || isFinishing) return
        handled = true
        val text = AndroidClipboardPlatform(this).readText()
        when {
            text.isNullOrEmpty() -> finishWith(R.string.clipboard_push_empty)
            Utf8.length(text) > ShareCodec.MAX_TEXT_BYTES -> finishWith(R.string.clipboard_push_too_large)
            else -> {
                val id = ShareHandoff.staging(this).newShareId()
                // The clip had to be read here (focus), but the push writes to the tunnel socket,
                // which Android forbids on the main thread (NetworkOnMainThreadException).
                Thread({
                    val sent = runCatching { CompanionService.pushShare(ShareEvent(id, ShareContent.Clipboard(text))) }
                        .getOrDefault(false)
                    runOnUiThread {
                        finishWith(if (sent) R.string.clipboard_push_sent else R.string.share_failed)
                    }
                }, "conduit-clip-push").apply {
                    isDaemon = true
                    start()
                }
            }
        }
    }

    private fun finishWith(message: Int) = finishWith(getString(message), Toast.LENGTH_SHORT)

    private fun finishWith(message: String, length: Int) {
        Toast.makeText(applicationContext, message, length).show()
        finish()
    }
}

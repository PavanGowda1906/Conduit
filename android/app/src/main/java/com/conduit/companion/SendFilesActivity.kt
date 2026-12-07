package com.conduit.companion

import android.net.Uri
import android.os.Bundle
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import java.io.IOException

/**
 * One tap to the Mac: opens the system file picker (no storage permission needed), then stages the
 * picked files and announces them to the Mac exactly like the Share Sheet does. The Mac pulls them
 * into Downloads/Conduit and shows their progress. Used by the Home screen's "Send files" button
 * and the "Files to Mac" Quick Settings tile. Unlike [ShareHandoffActivity] this one is not
 * `noHistory`: it has to survive while the picker is in front of it.
 */
class SendFilesActivity : AppCompatActivity() {
    private val pick = registerForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
        onPicked(uris.orEmpty())
    }
    private var working = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (!CompanionService.hasActiveSession()) {
            toast(getString(R.string.share_not_connected))
            finish()
            return
        }
        // After a configuration change the picker is already showing or its result is on the way.
        if (savedInstanceState == null) {
            runCatching { pick.launch(arrayOf("*/*")) }.onFailure {
                toast(getString(R.string.send_files_no_picker))
                finish()
            }
        }
    }

    private fun onPicked(uris: List<Uri>) {
        if (uris.isEmpty() || working) {
            if (!working) finish()
            return
        }
        working = true
        val count = minOf(uris.size, ShareCodec.MAX_FILES)
        toast(resources.getQuantityString(R.plurals.send_files_sending, count, count))
        // Copying keeps the activity alive: it holds the picker's temporary read grants.
        Thread({
            val ok = try {
                ShareSender.sendFiles(this, uris)
            } catch (_: IOException) {
                false
            } catch (_: RuntimeException) {
                false
            }
            runOnUiThread {
                toast(getString(if (ok) R.string.send_files_sent else R.string.share_failed))
                finish()
            }
        }, "conduit-send-files").apply {
            isDaemon = true
            start()
        }
    }

    private fun toast(text: String) {
        Toast.makeText(applicationContext, text, Toast.LENGTH_SHORT).show()
    }
}

package com.conduit.companion

import android.net.Uri
import android.os.Bundle
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity

/**
 * One tap to the Mac: opens the system file picker (no storage permission needed), then stages the
 * picked files and announces them to the Mac exactly like the Share Sheet does. The Mac pulls them
 * into its Downloads folder and shows their progress. Used by the Home screen's "Send files" button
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
        if (!CompanionService.isClientConnected) {
            Toast.makeText(applicationContext, NotConnected.text(this), Toast.LENGTH_LONG).show()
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
        ShareSender.sendAndClose(this, uris, R.string.send_files_sent)
    }

    private fun toast(text: String) {
        Toast.makeText(applicationContext, text, Toast.LENGTH_SHORT).show()
    }
}

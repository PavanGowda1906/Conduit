package com.conduit.companion

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.os.Environment
import androidx.core.content.FileProvider

/**
 * Has the app that is open show its own "send to" page with what the computer dropped or pasted on it. Started
 * by the computer over adb on the display of that app: the manifest guards it with DUMP, which other apps don't
 * have. It is an activity because Android lets only visible apps open another one. Shows nothing, logs nothing,
 * finishes at once; what became of it is in [HandOver].
 */
class GiveActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val request = GiveRequest.parse(
            intent.getStringExtra(GiveRequest.EXTRA_ID),
            intent.getStringExtra(GiveRequest.EXTRA_TO),
            intent.getStringArrayExtra(GiveRequest.EXTRA_PATHS),
        )
        if (request != null && savedInstanceState == null) {
            // An uncaught exception would take the whole phone app with it.
            HandOver.finished(request.id, runCatching { give(request) }.getOrDefault(HandOver.FAILED))
        }
        finish()
    }

    private fun give(request: GiveRequest): String {
        val items: List<Pair<Uri, String>> = if (request.paths.isEmpty()) {
            listOf(ClipImageProvider.currentUri(this) ?: return HandOver.FAILED)
        } else {
            val jail = PathJail(Environment.getExternalStorageDirectory())
            request.paths.map { path ->
                val file = jail.resolve(path).canonicalFile
                if (!file.isFile) return HandOver.FAILED
                // The provider serves Download/Conduit only, and refuses everything else.
                FileProvider.getUriForFile(this, "$packageName.share", file) to GiveRequest.mimeOf(file.name)
            }
        }
        val uris = items.map { it.first }
        val send = Intent(if (uris.size == 1) Intent.ACTION_SEND else Intent.ACTION_SEND_MULTIPLE)
            .setPackage(request.to)
            .setType(GiveRequest.commonMime(items.map { it.second }))
            // Into the window the app already has.
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
        if (uris.size == 1) send.putExtra(Intent.EXTRA_STREAM, uris[0]) else send.putParcelableArrayListExtra(Intent.EXTRA_STREAM, ArrayList(uris))
        send.clipData = ClipData.newRawUri("", uris[0]).apply { uris.drop(1).forEach { addItem(ClipData.Item(it)) } }
        // Not asked for beforehand: from Android 11 on an app does not see every other one, but may open it.
        return try {
            startActivity(send)
            HandOver.OPENED
        } catch (_: ActivityNotFoundException) {
            HandOver.NONE
        }
    }
}

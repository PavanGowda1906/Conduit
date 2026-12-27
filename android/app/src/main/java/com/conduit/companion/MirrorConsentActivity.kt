package com.conduit.companion

import android.media.projection.MediaProjectionConfig
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Bundle
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity

/**
 * Shows Android's screen-capture consent for one mirror session and hands the result straight to
 * [CompanionService]. A new consent (and token) is requested every time; nothing is cached.
 */
class MirrorConsentActivity : AppCompatActivity() {
    private var streamId = 0
    private var delivered = false

    private val consent = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
        deliver(result.resultCode, result.data)
        finish()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        streamId = intent?.getIntExtra(EXTRA_STREAM_ID, 0) ?: 0
        if (streamId == 0) {
            finish()
            return
        }
        if (savedInstanceState != null) return
        CompanionService.onMirrorConsentOpened(streamId)
        val mpm = getSystemService(MediaProjectionManager::class.java)
        if (mpm == null) {
            deliver(RESULT_CANCELED, null)
            finish()
            return
        }
        consent.launch(captureIntent(mpm))
    }

    /**
     * Whole screen by default (Android 14+ offers single-app sharing first). With `PROJECT_MEDIA`
     * granted the system skips the dialog and always grants the whole display anyway.
     */
    private fun captureIntent(mpm: MediaProjectionManager): android.content.Intent {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            runCatching { mpm.createScreenCaptureIntent(MediaProjectionConfig.createConfigForDefaultDisplay()) }
                .getOrNull()?.let { return it }
        }
        return mpm.createScreenCaptureIntent()
    }

    private fun deliver(code: Int, data: android.content.Intent?) {
        if (delivered) return
        delivered = true
        CompanionService.onMirrorConsent(streamId, code, data)
    }

    override fun onDestroy() {
        // Dismissed without an answer (back, task removed): treat as declined.
        if (isFinishing && !isChangingConfigurations) deliver(RESULT_CANCELED, null)
        super.onDestroy()
    }

    companion object {
        const val EXTRA_STREAM_ID = "com.conduit.companion.extra.MIRROR_STREAM_ID"
    }
}

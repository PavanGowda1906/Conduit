package com.conduit.companion

import androidx.appcompat.app.AppCompatActivity

/**
 * Transparent trampoline for "Tap to start camera streaming". Android 14+ only lets an app add the
 * `camera` foreground-service type while it is in the foreground, so the pending stream resumes
 * from [onResume] and the activity finishes straight away.
 */
class CameraStreamActivity : AppCompatActivity() {
    override fun onResume() {
        super.onResume()
        CompanionService.resumePendingCamera()
        finish()
    }
}

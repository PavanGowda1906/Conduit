package com.conduit.companion

import android.content.ContentProvider
import android.content.ContentValues
import android.database.Cursor
import android.database.MatrixCursor
import android.net.Uri
import android.os.Binder

/**
 * Lets the Mac ask, over adb, whether the phone's user turned Conduit off or paused the Mac
 * before it tries `am start-foreground-service`:
 * `adb shell content query --uri content://com.conduit.companion.state/state` → `state=on|paused|off`.
 *
 * Read access requires `android.permission.DUMP`, which only the adb shell (and the system)
 * holds, so other apps cannot read it. It exposes nothing but this one word, and (path
 * `usb_pair`, shell or root callers only) the zero-click USB pairing window ([UsbPairing]), with
 * `usb_pair_held`, `usb_pair_confirm/<id>` and `usb_pair_discard/<id>` for a computer that asks first.
 *
 * What became of a picture or file the computer handed over ([HandOver]): `pasted?by=<app>&since=<ms>` answers
 * `pasted=yes|no`, and `given?id=<id>` answers `given=opened|none|failed|late`. Both wait a moment for it.
 */
class CompanionStateProvider : ContentProvider() {
    override fun onCreate(): Boolean = true

    override fun query(
        uri: Uri,
        projection: Array<out String>?,
        selection: String?,
        selectionArgs: Array<out String>?,
        sortOrder: String?,
    ): Cursor {
        val ctx = context ?: return MatrixCursor(arrayOf(COLUMN))
        // `usb_pair_confirm/<peer id>`, `usb_pair_discard/<peer id>`: the peer id is the last segment there.
        val segments = uri.pathSegments
        when (segments.firstOrNull()) {
            UsbPairing.PATH_CONFIRM -> return confirmHeld(ctx, segments.getOrNull(1))
            UsbPairing.PATH_DISCARD -> return discardHeld(segments.getOrNull(1))
        }
        when (uri.lastPathSegment) {
            UsbPairing.PATH -> return usbPair(ctx, hold = false)
            UsbPairing.PATH_HELD -> return usbPair(ctx, hold = true)
            "pasted" -> {
                val since = uri.getQueryParameter("since")?.toLongOrNull() ?: 0
                val read = HandOver.awaitRead(uri.getQueryParameter("by").orEmpty(), since, PASTE_WAIT_MS)
                return row("pasted", if (read) "yes" else "no")
            }
            "given" -> return row("given", HandOver.awaitOutcome(uri.getQueryParameter("id").orEmpty(), GIVE_WAIT_MS) ?: "late")
        }
        val state = when {
            CompanionPrefs.isUserDisabled(ctx) -> "off"
            CompanionPrefs.isPaused(ctx) -> "paused"
            else -> "on"
        }
        return MatrixCursor(arrayOf(COLUMN)).apply { addRow(arrayOf(state)) }
    }

    /** `Row: 0 uri=conduit://pair?...` or `Row: 0 error=off|paused|denied|busy` ([UsbPairing]). */
    private fun usbPair(ctx: android.content.Context, hold: Boolean): Cursor {
        val decision = UsbPairing.decide(
            callingUid = Binder.getCallingUid(),
            userDisabled = CompanionPrefs.isUserDisabled(ctx),
            paused = CompanionPrefs.isPaused(ctx),
        )
        if (decision is UsbPairing.Decision.Refuse) return errorRow(decision.reason)
        // The window binds a socket and starts its thread: no Keystore work, safe on this thread.
        val identity = Binder.clearCallingIdentity()
        val pairUri = try {
            PairingSessionManager.startUsbPairing(ctx, hold)
        } finally {
            Binder.restoreCallingIdentity(identity)
        }
        return if (pairUri == null) errorRow("busy") else MatrixCursor(arrayOf("uri")).apply { addRow(arrayOf(pairUri)) }
    }

    /** `Row: 0 held=saved|gone`, or `error=off|paused|denied`: the computer's user clicked "Codes match". */
    private fun confirmHeld(ctx: android.content.Context, peerId: String?): Cursor {
        val decision = UsbPairing.decide(
            callingUid = Binder.getCallingUid(),
            userDisabled = CompanionPrefs.isUserDisabled(ctx),
            paused = CompanionPrefs.isPaused(ctx),
        )
        if (decision is UsbPairing.Decision.Refuse) return errorRow(decision.reason)
        if (peerId == null || !UsbPairing.validPeerId(peerId)) return row("held", "gone")
        val identity = Binder.clearCallingIdentity()
        val saved = try {
            PairingSessionManager.confirmHeld(ctx, peerId)
        } finally {
            Binder.restoreCallingIdentity(identity)
        }
        return row("held", if (saved) "saved" else "gone")
    }

    /** `Row: 0 held=dropped|gone`. Refusing is always allowed to the caller that may pair. */
    private fun discardHeld(peerId: String?): Cursor {
        val decision = UsbPairing.decide(Binder.getCallingUid(), userDisabled = false, paused = false)
        if (decision is UsbPairing.Decision.Refuse) return errorRow(decision.reason)
        val dropped = UsbPairing.validPeerId(peerId) && PairingSessionManager.dropHeld(peerId)
        return row("held", if (dropped) "dropped" else "gone")
    }

    private fun errorRow(reason: String): Cursor = row("error", reason)

    private fun row(column: String, value: String): Cursor = MatrixCursor(arrayOf(column)).apply { addRow(arrayOf(value)) }

    override fun getType(uri: Uri): String? = null
    override fun insert(uri: Uri, values: ContentValues?): Uri? = null
    override fun delete(uri: Uri, selection: String?, selectionArgs: Array<out String>?): Int = 0
    override fun update(uri: Uri, values: ContentValues?, selection: String?, selectionArgs: Array<out String>?): Int = 0

    private companion object {
        const val COLUMN = "state"
        const val PASTE_WAIT_MS = 1_500L
        const val GIVE_WAIT_MS = 3_000L
    }
}

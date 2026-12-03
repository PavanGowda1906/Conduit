package com.conduit.companion

import android.content.ContentProvider
import android.content.ContentValues
import android.database.Cursor
import android.database.MatrixCursor
import android.net.Uri

/**
 * Lets the Mac ask, over adb, whether the phone's user turned Conduit off or paused the Mac
 * before it tries `am start-foreground-service`:
 * `adb shell content query --uri content://com.conduit.companion.state/state` → `state=on|paused|off`.
 *
 * Read access requires `android.permission.DUMP`, which only the adb shell (and the system)
 * holds, so other apps cannot read it. It exposes nothing but this one word.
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
        val state = when {
            CompanionService.isUserDisabled(ctx) -> "off"
            CompanionService.loadPaused(ctx) -> "paused"
            else -> "on"
        }
        return MatrixCursor(arrayOf(COLUMN)).apply { addRow(arrayOf(state)) }
    }

    override fun getType(uri: Uri): String? = null
    override fun insert(uri: Uri, values: ContentValues?): Uri? = null
    override fun delete(uri: Uri, selection: String?, selectionArgs: Array<out String>?): Int = 0
    override fun update(uri: Uri, values: ContentValues?, selection: String?, selectionArgs: Array<out String>?): Int = 0

    private companion object {
        const val COLUMN = "state"
    }
}

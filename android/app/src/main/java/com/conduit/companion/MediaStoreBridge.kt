package com.conduit.companion

import android.content.ContentResolver
import android.content.Context
import android.database.Cursor
import android.graphics.Bitmap
import android.media.ThumbnailUtils
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.MediaStore
import android.util.Size
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException

/**
 * Category queries over MediaStore (parameterized selections only) and bounded JPEG thumbnails.
 */
class MediaStoreBridge(private val context: Context) : MediaSource {
    private val resolver: ContentResolver get() = context.contentResolver

    private class Query(val uri: Uri, val selection: String, val args: Array<String>)

    private fun query(category: MediaCategory, search: String): Query {
        val files = MediaStore.Files.getContentUri("external")
        val parts = ArrayList<String>()
        val args = ArrayList<String>()
        val uri = when (category) {
            MediaCategory.Images -> MediaStore.Images.Media.EXTERNAL_CONTENT_URI
            MediaCategory.Videos -> MediaStore.Video.Media.EXTERNAL_CONTENT_URI
            MediaCategory.Audio -> MediaStore.Audio.Media.EXTERNAL_CONTENT_URI
            else -> files
        }
        parts += "${MediaStore.MediaColumns.MIME_TYPE} IS NOT NULL"
        when (category) {
            MediaCategory.Documents -> {
                parts += "(${MediaStore.MediaColumns.MIME_TYPE} IN (${DOCUMENT_MIMES.joinToString(",") { "?" }}) " +
                    "OR ${MediaStore.MediaColumns.MIME_TYPE} LIKE 'text/%')"
                args += DOCUMENT_MIMES
            }
            MediaCategory.WhatsApp -> {
                parts += "(${MediaStore.MediaColumns.RELATIVE_PATH} LIKE ? ESCAPE '\\' OR ${MediaStore.MediaColumns.RELATIVE_PATH} LIKE ? ESCAPE '\\')"
                args += "Android/media/com.whatsapp/WhatsApp/Media/%"
                args += "WhatsApp/Media/%"
            }
            MediaCategory.Downloads -> {
                parts += "${MediaStore.MediaColumns.RELATIVE_PATH} LIKE ? ESCAPE '\\'"
                args += "Download/%"
            }
            else -> Unit
        }
        if (search.isNotBlank()) {
            parts += "${MediaStore.MediaColumns.DISPLAY_NAME} LIKE ? ESCAPE '\\'"
            args += "%" + escapeLike(search.trim()) + "%"
        }
        return Query(uri, parts.joinToString(" AND "), args.toTypedArray())
    }

    private fun open(q: Query, projection: Array<String>, offset: Long?, limit: Long?): Cursor? {
        val sort = "${MediaStore.MediaColumns.DATE_MODIFIED} DESC, ${MediaStore.MediaColumns._ID} DESC"
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val extras = Bundle().apply {
                putString(ContentResolver.QUERY_ARG_SQL_SELECTION, q.selection)
                putStringArray(ContentResolver.QUERY_ARG_SQL_SELECTION_ARGS, q.args)
                putString(ContentResolver.QUERY_ARG_SQL_SORT_ORDER, sort)
                if (limit != null) putInt(ContentResolver.QUERY_ARG_LIMIT, limit.toInt())
                if (offset != null) putInt(ContentResolver.QUERY_ARG_OFFSET, offset.coerceAtMost(Int.MAX_VALUE.toLong()).toInt())
            }
            resolver.query(q.uri, projection, extras, null)
        } else {
            // Android 10 honors LIMIT/OFFSET appended to the sort order.
            val paged = if (limit != null) "$sort LIMIT ${limit.toInt()} OFFSET ${offset ?: 0}" else sort
            resolver.query(q.uri, projection, q.selection, q.args, paged)
        }
    }

    private val counts = MediaCountCache()

    override fun query(category: MediaCategory, search: String, offset: Long, limit: Long): MediaRows {
        val q = query(category, search)
        @Suppress("DEPRECATION") // DATA is the only column carrying the absolute path
        val projection = arrayOf(
            MediaStore.MediaColumns.DATA,
            MediaStore.MediaColumns.DISPLAY_NAME,
            MediaStore.MediaColumns.SIZE,
            MediaStore.MediaColumns.DATE_MODIFIED,
            MediaStore.MediaColumns.MIME_TYPE,
        )
        val rows = ArrayList<MediaRow>()
        var providerTotal: Int? = null
        var scanned = 0 // cursor rows, including any skipped below (the old count included them)
        try {
            open(q, projection, offset, limit)?.use { c ->
                providerTotal = c.extras?.takeIf { it.containsKey(ContentResolver.EXTRA_TOTAL_COUNT) }
                    ?.getInt(ContentResolver.EXTRA_TOTAL_COUNT, -1)
                while (c.moveToNext()) {
                    scanned++
                    val path = c.getString(0) ?: continue
                    rows += MediaRow(
                        absolutePath = path,
                        name = c.getString(1) ?: File(path).name,
                        size = c.getLong(2),
                        mtimeMs = c.getLong(3) * 1000,
                        mime = c.getString(4) ?: "application/octet-stream",
                    )
                }
            }
        } catch (_: SecurityException) {
            throw VfsException(Rpc.STATUS_FORBIDDEN, "media access denied")
        }
        // F-55: no full count query per page unless nothing cheaper knows the total.
        val total = counts.total(MediaCountCache.key(category, search), offset, scanned, limit, providerTotal) {
            try {
                open(q, arrayOf(MediaStore.MediaColumns._ID), null, null)?.use { it.count } ?: 0
            } catch (_: SecurityException) {
                throw VfsException(Rpc.STATUS_FORBIDDEN, "media access denied")
            }
        }
        return MediaRows(rows, total)
    }

    override fun thumbnail(file: File, mime: String, maxPx: Int): ByteArray? {
        val size = Size(maxPx, maxPx)
        val bmp = try {
            when {
                mime.startsWith("image/") -> ThumbnailUtils.createImageThumbnail(file, size, null)
                mime.startsWith("video/") -> ThumbnailUtils.createVideoThumbnail(file, size, null)
                mime.startsWith("audio/") -> ThumbnailUtils.createAudioThumbnail(file, size, null)
                else -> return null
            }
        } catch (_: IOException) {
            return null
        } catch (_: RuntimeException) {
            return null // corrupt media can make decoders throw
        }
        return try {
            encodeBounded(bmp, maxPx)
        } finally {
            bmp.recycle()
        }
    }

    /** Scales to fit [maxPx] and lowers quality (then size) until the JPEG fits the byte cap. */
    private fun encodeBounded(src: Bitmap, maxPx: Int): ByteArray? {
        var edge = maxPx
        while (edge >= 32) {
            val scale = edge.toFloat() / maxOf(src.width, src.height)
            val scaled = if (scale < 1f) {
                Bitmap.createScaledBitmap(src, maxOf(1, (src.width * scale).toInt()), maxOf(1, (src.height * scale).toInt()), true)
            } else {
                src
            }
            try {
                for (quality in intArrayOf(85, 70, 55, 40)) {
                    val out = ByteArrayOutputStream(16 * 1024)
                    scaled.compress(Bitmap.CompressFormat.JPEG, quality, out)
                    if (out.size() <= VfsCodec.MAX_THUMB_BYTES) return out.toByteArray()
                }
            } finally {
                if (scaled !== src) scaled.recycle()
            }
            edge /= 2
        }
        return null
    }

    private companion object {
        val DOCUMENT_MIMES = listOf(
            "application/pdf",
            "application/msword",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "application/vnd.ms-excel",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            "application/vnd.ms-powerpoint",
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            "application/vnd.oasis.opendocument.text",
            "application/vnd.oasis.opendocument.spreadsheet",
            "application/rtf",
            "application/epub+zip",
        )

        fun escapeLike(s: String): String = s.replace("\\", "\\\\").replace("%", "\\%").replace("_", "\\_")
    }
}

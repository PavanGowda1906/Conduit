package com.conduit.companion

import android.content.ContentResolver
import android.content.Context
import android.database.Cursor
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.media.MediaMetadataRetriever
import android.media.ThumbnailUtils
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.provider.MediaStore
import android.util.Size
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
                parts += "($FOLDER LIKE ? ESCAPE '\\' OR $FOLDER LIKE ? ESCAPE '\\')"
                args += inFolder("Android/media/com.whatsapp/WhatsApp/Media/")
                args += inFolder("WhatsApp/Media/")
            }
            MediaCategory.Downloads -> {
                parts += "$FOLDER LIKE ? ESCAPE '\\'"
                args += inFolder("Download/")
            }
            else -> Unit
        }
        if (search.isNotBlank()) {
            parts += "${MediaStore.MediaColumns.DISPLAY_NAME} LIKE ? ESCAPE '\\'"
            args += "%" + escapeLike(search.trim()) + "%"
        }
        return Query(uri, parts.joinToString(" AND "), args.toTypedArray())
    }

    /** Everything below `folder`, for [FOLDER]. */
    @Suppress("DEPRECATION")
    private fun inFolder(folder: String): String =
        if (HAS_RELATIVE_PATH) "$folder%" else escapeLike("${Environment.getExternalStorageDirectory().path}/$folder") + "%"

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
            // Android 9 and 10 honor LIMIT/OFFSET appended to the sort order.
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
                Build.VERSION.SDK_INT < Build.VERSION_CODES.Q -> OldThumbnails.of(file, mime, maxPx) ?: return null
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
            JpegFit.encode(bmp, maxPx, VfsCodec.MAX_THUMB_BYTES)
        } finally {
            bmp.recycle()
        }
    }

    /** Android 9, which cannot make one from a file and a size. */
    private object OldThumbnails {
        fun of(file: File, mime: String, maxPx: Int): Bitmap? = when {
            mime.startsWith("image/") -> image(file, maxPx)
            mime.startsWith("video/") -> withRetriever(file) { it.getFrameAtTime(-1) }
            mime.startsWith("audio/") ->
                withRetriever(file) { r -> r.embeddedPicture?.let { BitmapFactory.decodeByteArray(it, 0, it.size) } }
            else -> null
        }

        /** Decoded small from the start, and turned the way the camera held it. */
        private fun image(file: File, maxPx: Int): Bitmap =
            ImageDecoder.decodeBitmap(ImageDecoder.createSource(file)) { decoder, info, _ ->
                val longest = maxOf(info.size.width, info.size.height)
                if (longest > maxPx) decoder.setTargetSampleSize(maxOf(1, longest / maxPx))
                decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            }

        private fun withRetriever(file: File, picture: (MediaMetadataRetriever) -> Bitmap?): Bitmap? {
            val r = MediaMetadataRetriever()
            return try {
                r.setDataSource(file.path)
                picture(r)
            } finally {
                r.release()
            }
        }
    }

    private companion object {
        /** Android 9 knows a file's folder only from its whole path. */
        val HAS_RELATIVE_PATH = Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q

        @Suppress("DEPRECATION")
        val FOLDER = if (HAS_RELATIVE_PATH) MediaStore.MediaColumns.RELATIVE_PATH else MediaStore.MediaColumns.DATA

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

package com.conduit.companion

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.media.MediaMetadata
import java.io.ByteArrayOutputStream

/** Pictures of the playing app: only bitmaps it handed to Android and its own icons, never a URI. */
object PlayerPictures {
    private const val ICON_PX = 72
    private const val ID_PX = 64
    private const val MIN_JPEG_QUALITY = 30
    private const val JPEG_QUALITY_STEP = 15

    /** The track's picture as the app handed it over, or null. */
    fun of(md: MediaMetadata): Bitmap? =
        sequenceOf(MediaMetadata.METADATA_KEY_ALBUM_ART, MediaMetadata.METADATA_KEY_ART, MediaMetadata.METADATA_KEY_DISPLAY_ICON)
            .mapNotNull { md.getBitmap(it) }
            .firstOrNull { !it.isRecycled && it.width > 0 && it.height > 0 }

    /** A canvas and `getPixels` cannot read a hardware bitmap. */
    private fun readable(src: Bitmap): Bitmap? =
        if (src.config == Bitmap.Config.HARDWARE) src.copy(Bitmap.Config.ARGB_8888, false) else src

    /** JPEG of at most [maxEdgePx] and [maxBytes], starting at [quality] and going down; null when it does not fit. */
    fun jpeg(picture: Bitmap, maxEdgePx: Int, maxBytes: Int, quality: Int): ByteArray? {
        val src = readable(picture) ?: return null
        val scale = minOf(1f, maxEdgePx.toFloat() / maxOf(src.width, src.height))
        val w = maxOf(1, (src.width * scale).toInt())
        val h = maxOf(1, (src.height * scale).toInt())
        val flat = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
        try {
            val canvas = Canvas(flat)
            canvas.drawColor(Color.WHITE) // JPEG has no alpha
            canvas.drawBitmap(Bitmap.createScaledBitmap(src, w, h, true), 0f, 0f, null)
            for (q in quality downTo MIN_JPEG_QUALITY step JPEG_QUALITY_STEP) {
                val out = ByteArrayOutputStream()
                flat.compress(Bitmap.CompressFormat.JPEG, q, out)
                if (out.size() <= maxBytes) return out.toByteArray()
            }
            return null
        } finally {
            flat.recycle()
        }
    }

    /**
     * The same picture gives the same id in every metadata update; 0 when it cannot be read. Takes
     * milliseconds for a large picture: not for the main thread.
     */
    fun id(picture: Bitmap): Int = runCatching {
        var small = readable(picture) ?: return 0
        // Halving averages every pixel in. One jump would look at a few of them and miss a detail.
        while (maxOf(small.width, small.height) > ID_PX) {
            small = Bitmap.createScaledBitmap(small, maxOf(1, small.width / 2), maxOf(1, small.height / 2), true)
        }
        val pixels = IntArray(small.width * small.height)
        small.getPixels(pixels, 0, small.width, 0, 0, small.width, small.height)
        PlayerPixels.pictureId(picture.width, picture.height, pixels)
    }.getOrDefault(0)

    /**
     * An icon from [packageName]'s resources as a white PNG with its alpha, or null. Not through
     * `Icon.loadDrawable`, which logs the package name when it fails.
     */
    fun icon(context: Context, packageName: String, icon: Int): ByteArray? = runCatching {
        val info = context.packageManager.getApplicationInfo(packageName, 0)
        val res = context.packageManager.getResourcesForApplication(info)
        // Icons may take their colours from the app's theme; without it they come out transparent.
        val theme = res.newTheme().apply { if (info.theme != 0) applyStyle(info.theme, true) }
        val drawable = res.getDrawable(icon, theme).mutate()
        val (w, h) = PlayerPixels.fit(drawable.intrinsicWidth, drawable.intrinsicHeight, ICON_PX)
        val left = (ICON_PX - w) / 2
        val top = (ICON_PX - h) / 2
        val bmp = Bitmap.createBitmap(ICON_PX, ICON_PX, Bitmap.Config.ARGB_8888)
        try {
            drawable.setBounds(left, top, left + w, top + h)
            drawable.draw(Canvas(bmp))
            val pixels = IntArray(ICON_PX * ICON_PX)
            bmp.getPixels(pixels, 0, ICON_PX, 0, 0, ICON_PX, ICON_PX)
            val mask = PlayerPixels.iconMask(pixels, drawn = w * h) ?: return null
            bmp.setPixels(mask, 0, ICON_PX, 0, 0, ICON_PX, ICON_PX)
            val out = ByteArrayOutputStream()
            if (!bmp.compress(Bitmap.CompressFormat.PNG, 100, out)) return null
            out.toByteArray().takeIf { it.size <= PlayerCodec.MAX_ICON_BYTES }
        } finally {
            bmp.recycle()
        }
    }.getOrNull() // whatever another app's resources do wrong, the Mac shows the label
}

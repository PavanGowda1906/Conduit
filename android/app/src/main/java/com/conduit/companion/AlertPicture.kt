package com.conduit.companion

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.drawable.Drawable
import java.io.ByteArrayOutputStream

/** The picture of an alert as the computer shows it: a small square. */
internal object AlertPicture {
    /** 42 points on a screen with twice the pixels, and some to spare. */
    const val PX = 112

    /** Where a [width] x [height] picture is drawn so that it fills the square: left, top, right, bottom. */
    fun filling(width: Int, height: Int, side: Int = PX): IntArray {
        if (width <= 0 || height <= 0) return intArrayOf(0, 0, side, side)
        val scale = maxOf(side.toDouble() / width, side.toDouble() / height)
        val w = Math.round(width * scale).toInt()
        val h = Math.round(height * scale).toInt()
        val left = (side - w) / 2
        val top = (side - h) / 2
        return intArrayOf(left, top, left + w, top + h)
    }

    fun png(drawable: Drawable): ByteArray? {
        val bitmap = Bitmap.createBitmap(PX, PX, Bitmap.Config.ARGB_8888)
        return try {
            val (left, top, right, bottom) = filling(drawable.intrinsicWidth, drawable.intrinsicHeight)
            drawable.setBounds(left, top, right, bottom)
            drawable.draw(Canvas(bitmap))
            val out = ByteArrayOutputStream(32 * 1024)
            if (bitmap.compress(Bitmap.CompressFormat.PNG, 100, out)) out.toByteArray() else null
        } catch (_: RuntimeException) {
            null // Another app's broken picture must not end the relay.
        } finally {
            bitmap.recycle()
        }
    }
}

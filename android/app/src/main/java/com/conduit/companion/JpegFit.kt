package com.conduit.companion

import android.graphics.Bitmap
import java.io.ByteArrayOutputStream

/** The one JPEG shrink loop (thumbnails and screenshot previews; audit 4.3). */
internal object JpegFit {
    /**
     * Scales [src] to fit [maxEdge] and lowers the quality (then the size, halving down to 32 px)
     * until the JPEG is at most [maxBytes] and [accept] agrees. Null when nothing fits. [src] is
     * never recycled here; scaled copies are.
     */
    fun encode(src: Bitmap, maxEdge: Int, maxBytes: Int, accept: (ByteArray) -> Boolean = { true }): ByteArray? {
        val out = ByteArrayOutputStream(16 * 1024)
        var edge = maxEdge
        while (edge >= 32) {
            val scale = edge.toFloat() / maxOf(src.width, src.height)
            val scaled = if (scale < 1f) {
                Bitmap.createScaledBitmap(src, maxOf(1, (src.width * scale).toInt()), maxOf(1, (src.height * scale).toInt()), true)
            } else {
                src
            }
            try {
                for (quality in intArrayOf(85, 70, 55, 40)) {
                    out.reset()
                    scaled.compress(Bitmap.CompressFormat.JPEG, quality, out)
                    if (out.size() <= maxBytes) {
                        val bytes = out.toByteArray()
                        if (accept(bytes)) return bytes
                    }
                }
            } finally {
                if (scaled !== src) scaled.recycle()
            }
            edge /= 2
        }
        return null
    }
}

/** The one bounded stream read (clipboard images in the app and in the shell agent; audit 4.3). */
internal object BoundedRead {
    /** Reads at most [max] bytes; null when the stream holds more (oversize input is dropped). */
    fun readAtMost(input: java.io.InputStream, max: Int): ByteArray? {
        val buf = ByteArrayOutputStream()
        val chunk = ByteArray(16 * 1024)
        while (true) {
            val n = input.read(chunk)
            if (n < 0) break
            if (buf.size() + n > max) return null
            buf.write(chunk, 0, n)
        }
        return buf.toByteArray()
    }
}

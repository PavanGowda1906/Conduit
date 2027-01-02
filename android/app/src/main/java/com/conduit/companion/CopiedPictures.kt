package com.conduit.companion

import android.graphics.ImageFormat
import android.media.Image
import android.media.ImageReader
import android.media.MediaCodec
import android.os.Handler
import android.view.Surface
import java.nio.ByteBuffer

/**
 * The camera's pictures, copied into the encoder one by one: for encoders that can't take them from a `Surface` of
 * their own. Android 9's and 10's software encoder tells the camera no size, gets pictures of 1 x 1 and breaks.
 * Everything but [close] runs on the encoder's thread. A picture that comes while the encoder is busy is left out.
 */
internal class CopiedPictures(private val size: EncoderSettings.Size, handler: Handler) {
    private val reader = ImageReader.newInstance(size.width, size.height, ImageFormat.YUV_420_888, 2)
    private val free = ArrayDeque<Int>()
    private var codec: MediaCodec? = null
    private var closed = false

    val surface: Surface = reader.surface

    init {
        reader.setOnImageAvailableListener({ next() }, handler)
    }

    /** The encoder has room for a picture. */
    fun room(codec: MediaCodec, index: Int) {
        this.codec = codec
        free.addLast(index)
    }

    // Locked: neither the picture nor the encoder's buffer may go away during the copy.
    @Synchronized
    private fun next() {
        if (closed) return
        try {
            reader.acquireLatestImage()?.use { picture ->
                val codec = codec ?: return
                val index = free.firstOrNull() ?: return
                val into = codec.getInputImage(index) ?: return
                for (i in 0..2) copyPlane(picture, into, i)
                codec.queueInputBuffer(index, 0, size.width * size.height * 3 / 2, picture.timestamp / 1000, 0)
                // Only now: one that could not be filled yet is tried again with the next picture.
                free.removeFirst()
            }
        } catch (_: IllegalStateException) {
            // The encoder broke or stopped: its own callback tells.
        }
    }

    private fun copyPlane(from: Image, into: Image, i: Int) {
        val (a, b) = from.planes[i] to into.planes[i]
        val part = if (i == 0) 1 else 2
        copyPlane(
            a.buffer, a.rowStride, a.pixelStride, b.buffer, b.rowStride, b.pixelStride,
            size.width / part, size.height / part,
        )
    }

    /** Any thread. Afterwards the encoder may be stopped. */
    @Synchronized
    fun close() {
        closed = true
        codec = null
        runCatching { reader.close() }
    }

    companion object {
        /** Copies [width] x [height] samples. Between them may lie another plane's, which stay as they are. */
        fun copyPlane(
            from: ByteBuffer, fromRow: Int, fromStep: Int,
            into: ByteBuffer, intoRow: Int, intoStep: Int,
            width: Int, height: Int,
        ) {
            val a = ByteArray((width - 1) * fromStep + 1)
            val b = if (fromStep == 1 && intoStep == 1) a else ByteArray((width - 1) * intoStep + 1)
            val (start, target) = from.position() to into.position()
            for (y in 0 until height) {
                from.position(start + y * fromRow)
                from.get(a)
                if (b !== a) {
                    into.position(target + y * intoRow)
                    if (intoStep > 1) into.get(b)
                    for (x in 0 until width) b[x * intoStep] = a[x * fromStep]
                }
                into.position(target + y * intoRow)
                into.put(b)
            }
        }
    }
}

package com.conduit.companion

import java.nio.ByteBuffer
import kotlin.math.abs

/**
 * Pure-JVM geometry and YUV luminance helpers for [QrPairActivity] camera preview and ZXing
 * decoding. Kept free of `android.graphics.Matrix` calls so JVM unit tests verify exact
 * aspect-preserving center-crop math and MediaTek/Dimensity `rowStride` unpacking directly.
 */
object CameraPreviewTransform {
    data class PreviewSize(val width: Int, val height: Int)

    data class ChosenSizes(
        val previewSize: PreviewSize,
        val decodeSize: PreviewSize,
    )

    data class Spec(
        val matrixScaleX: Float,
        val matrixScaleY: Float,
        val rotationDegrees: Float,
        val pivotX: Float,
        val pivotY: Float,
        val mappedWidth: Float,
        val mappedHeight: Float,
        val effectiveScaleX: Float,
        val effectiveScaleY: Float,
    )

    /**
     * Computes center-crop transform scales for `TextureView.setTransform(Matrix)` so circles and
     * QR squares render strictly 1:1 without stretching while filling the entire view bounds.
     *
     * @param surfaceRotation `Surface.ROTATION_0` (0), `ROTATION_90` (1), `ROTATION_180` (2), `ROTATION_270` (3).
     */
    fun computeCenterCropSpec(
        viewWidth: Float,
        viewHeight: Float,
        bufferWidth: Float,
        bufferHeight: Float,
        sensorOrientation: Int,
        surfaceRotation: Int,
    ): Spec? {
        if (viewWidth <= 0f || viewHeight <= 0f || bufferWidth <= 0f || bufferHeight <= 0f) {
            return null
        }

        val cx = viewWidth / 2f
        val cy = viewHeight / 2f

        return if (surfaceRotation == 1 || surfaceRotation == 3) {
            // Landscape display (ROTATION_90 / ROTATION_270): compensate TextureView's implicit
            // portrait orientation assumption (`bufferHeight x bufferWidth`), then rotate upright.
            val postScale = maxOf(viewHeight / bufferHeight, viewWidth / bufferWidth)
            val preScaleX = bufferHeight / viewWidth
            val preScaleY = bufferWidth / viewHeight
            val mappedW = bufferWidth * postScale
            val mappedH = bufferHeight * postScale
            Spec(
                matrixScaleX = preScaleX * postScale,
                matrixScaleY = preScaleY * postScale,
                rotationDegrees = 90f * (surfaceRotation - 2),
                pivotX = cx,
                pivotY = cy,
                mappedWidth = mappedW,
                mappedHeight = mappedH,
                effectiveScaleX = mappedW / bufferWidth,
                effectiveScaleY = mappedH / bufferHeight,
            )
        } else {
            val uprightW = if (sensorOrientation % 180 != 0) bufferHeight else bufferWidth
            val uprightH = if (sensorOrientation % 180 != 0) bufferWidth else bufferHeight
            val fillScale = maxOf(viewWidth / uprightW, viewHeight / uprightH)
            val scaleX = fillScale * (uprightW / viewWidth)
            val scaleY = fillScale * (uprightH / viewHeight)
            val mappedW = viewWidth * scaleX
            val mappedH = viewHeight * scaleY
            Spec(
                matrixScaleX = scaleX,
                matrixScaleY = scaleY,
                rotationDegrees = if (surfaceRotation == 2) 180f else 0f,
                pivotX = cx,
                pivotY = cy,
                mappedWidth = mappedW,
                mappedHeight = mappedH,
                effectiveScaleX = mappedW / uprightW,
                effectiveScaleY = mappedH / uprightH,
            )
        }
    }

    /**
     * Picks an optimal preview size (~1280x960 or 1280x720) and matching-aspect YUV decode size
     * capped at <= 1280px wide for fast, sharp ZXing detection.
     */
    fun chooseOptimalSizes(
        surfaceChoices: List<PreviewSize>,
        yuvChoices: List<PreviewSize>,
    ): ChosenSizes {
        val targetPixels = 1280 * 960
        val preview = surfaceChoices
            .filter { it.width in 640..1920 && it.height in 480..1440 }
            .minByOrNull { s ->
                val aspectPenalty = if (abs((s.width.toDouble() / s.height) - (4.0 / 3.0)) < 0.05 ||
                    abs((s.width.toDouble() / s.height) - (16.0 / 9.0)) < 0.05
                ) {
                    0
                } else {
                    1_000_000
                }
                aspectPenalty + abs(s.width * s.height - targetPixels)
            }
            ?: surfaceChoices.minByOrNull { abs(it.width * it.height - targetPixels) }
            ?: PreviewSize(1280, 960)

        val previewAspect = preview.width.toDouble() / preview.height.toDouble()
        val yuvCandidates = yuvChoices.filter { it.width in 640..1280 && it.height in 480..960 }
        val decode = yuvCandidates
            .minByOrNull { s ->
                val aspectDiff = abs((s.width.toDouble() / s.height) - previewAspect)
                val aspectWeight = if (aspectDiff <= 0.02) 0 else (aspectDiff * 10_000_000).toInt()
                aspectWeight + abs(s.width * s.height - targetPixels)
            }
            ?: yuvChoices
                .filter { it.width <= 1280 }
                .minByOrNull { abs(it.width * it.height - targetPixels) }
            ?: PreviewSize(minOf(preview.width, 1280), minOf(preview.height, 960))

        return ChosenSizes(previewSize = preview, decodeSize = decode)
    }

    /**
     * Unpacks the `YUV_420_888` Y luminance plane accounting for hardware `rowStride` padding and
     * `pixelStride` so Dimensity/MediaTek padded buffers never shear ZXing's luminance matrix.
     */
    fun unpackYPlane(
        buffer: ByteBuffer,
        width: Int,
        height: Int,
        rowStride: Int,
        pixelStride: Int,
    ): ByteArray {
        require(width > 0 && height > 0 && rowStride >= width && pixelStride >= 1) {
            "invalid Y plane geometry ($width x $height, rowStride=$rowStride, pixelStride=$pixelStride)"
        }
        val dup = buffer.duplicate()
        val limit = dup.limit()
        val out = ByteArray(width * height)

        if (pixelStride == 1 && rowStride == width && dup.remaining() >= out.size) {
            dup.get(out, 0, out.size)
            return out
        }

        if (pixelStride == 1) {
            for (row in 0 until height) {
                val rowOffset = row * rowStride
                if (rowOffset >= limit) break
                dup.position(rowOffset)
                val copyLen = minOf(width, limit - rowOffset)
                dup.get(out, row * width, copyLen)
            }
            return out
        }

        val rowBuf = ByteArray(rowStride)
        for (row in 0 until height) {
            val rowOffset = row * rowStride
            if (rowOffset >= limit) break
            dup.position(rowOffset)
            val available = minOf(rowStride, limit - rowOffset)
            dup.get(rowBuf, 0, available)
            val destOffset = row * width
            for (col in 0 until width) {
                val srcIdx = col * pixelStride
                if (srcIdx < available) {
                    out[destOffset + col] = rowBuf[srcIdx]
                }
            }
        }
        return out
    }
}

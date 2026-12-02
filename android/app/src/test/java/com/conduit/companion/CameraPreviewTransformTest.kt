package com.conduit.companion

import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.MultiFormatReader
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeWriter
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.nio.ByteBuffer

class CameraPreviewTransformTest {
    @Test
    fun portraitCenterCropMaintainsOneToOneAspectAndFullCoverage() {
        val viewports = listOf(
            800f to 800f,   // square
            600f to 1200f,  // portrait
            1200f to 600f,  // landscape view in portrait surface
        )
        for ((viewW, viewH) in viewports) {
            val spec = CameraPreviewTransform.computeCenterCropSpec(
                viewWidth = viewW,
                viewHeight = viewH,
                bufferWidth = 1280f,
                bufferHeight = 960f,
                sensorOrientation = 90,
                surfaceRotation = 0, // Surface.ROTATION_0
            )
            assertNotNull("spec missing for $viewW x $viewH", spec)
            spec!!

            // Equal X and Y pixel scales guarantees zero stretching of circles / QR squares.
            assertEquals(spec.effectiveScaleX, spec.effectiveScaleY, 1e-4f)
            // Mapped preview covers 100% of view bounds with symmetric overflow cropped.
            assertTrue(spec.mappedWidth + 1e-3f >= viewW)
            assertTrue(spec.mappedHeight + 1e-3f >= viewH)
            assertTrue(spec.matrixScaleX + 1e-4f >= 1.0f)
            assertTrue(spec.matrixScaleY + 1e-4f >= 1.0f)
        }
    }

    @Test
    fun landscapeSurfaceRotationMaintainsOneToOneAspectAndFullCoverage() {
        val spec90 = CameraPreviewTransform.computeCenterCropSpec(
            viewWidth = 1200f,
            viewHeight = 600f,
            bufferWidth = 1280f,
            bufferHeight = 960f,
            sensorOrientation = 90,
            surfaceRotation = 1, // Surface.ROTATION_90
        )!!
        assertEquals(-90f, spec90.rotationDegrees, 1e-4f)
        assertEquals(spec90.effectiveScaleX, spec90.effectiveScaleY, 1e-4f)
        assertTrue(spec90.mappedWidth + 1e-3f >= 1200f)
        assertTrue(spec90.mappedHeight + 1e-3f >= 600f)

        val spec270 = CameraPreviewTransform.computeCenterCropSpec(
            viewWidth = 1200f,
            viewHeight = 600f,
            bufferWidth = 1280f,
            bufferHeight = 960f,
            sensorOrientation = 90,
            surfaceRotation = 3, // Surface.ROTATION_270
        )!!
        assertEquals(90f, spec270.rotationDegrees, 1e-4f)
        assertEquals(spec270.effectiveScaleX, spec270.effectiveScaleY, 1e-4f)
    }

    @Test
    fun optimalSizeSelectionMatchesAspectAndCapsYuvWidth() {
        val chosen = CameraPreviewTransform.chooseOptimalSizes(
            surfaceChoices = listOf(
                CameraPreviewTransform.PreviewSize(320, 240),
                CameraPreviewTransform.PreviewSize(1920, 1080),
                CameraPreviewTransform.PreviewSize(1280, 960),
                CameraPreviewTransform.PreviewSize(1280, 720),
            ),
            yuvChoices = listOf(
                CameraPreviewTransform.PreviewSize(4000, 3000),
                CameraPreviewTransform.PreviewSize(1920, 1440),
                CameraPreviewTransform.PreviewSize(1280, 720),
                CameraPreviewTransform.PreviewSize(1280, 960),
            ),
        )
        assertEquals(CameraPreviewTransform.PreviewSize(1280, 960), chosen.previewSize)
        assertEquals(CameraPreviewTransform.PreviewSize(1280, 960), chosen.decodeSize)
        assertTrue(chosen.decodeSize.width <= 1280)
    }

    @Test
    fun unpackYPlaneHandlesHardwareRowStridePaddingAndTruncatedLastRow() {
        val width = 5
        val height = 3
        val rowStride = 8 // 3 padding bytes per row (typical MediaTek/Dimensity alignment)
        // Last row only provides `width` bytes (rowStride * (height - 1) + width = 21 bytes), matching Camera2 contract.
        val raw = ByteArray(rowStride * (height - 1) + width) { 0x7F.toByte() }
        val expected = ByteArray(width * height)
        for (r in 0 until height) {
            for (c in 0 until width) {
                val value = ((r + 1) * 10 + c).toByte()
                raw[r * rowStride + c] = value
                expected[r * width + c] = value
            }
        }

        val packed = CameraPreviewTransform.unpackYPlane(
            buffer = ByteBuffer.wrap(raw),
            width = width,
            height = height,
            rowStride = rowStride,
            pixelStride = 1,
        )
        assertArrayEquals(expected, packed)
    }

    @Test
    fun decodesZxingQrFromHardwarePaddedRowStrideYuvBuffer() {
        val payload = "conduit://pair?v=1&host=192.168.1.15&port=54321&tok=" +
            "a".repeat(64) + "&fp=" + "b".repeat(64) + "&name=MacBook"
        val size = 320
        val rowStride = 384 // +64 trailing stride bytes like MediaTek Dimensity hardware buffers
        val matrix = QRCodeWriter().encode(payload, BarcodeFormat.QR_CODE, size, size)
        val padded = ByteArray(rowStride * size) { 0xEE.toByte() }
        for (y in 0 until size) {
            for (x in 0 until size) {
                padded[y * rowStride + x] = if (matrix.get(x, y)) 0x10.toByte() else 0xF0.toByte()
            }
        }

        val unpacked = CameraPreviewTransform.unpackYPlane(
            buffer = ByteBuffer.wrap(padded),
            width = size,
            height = size,
            rowStride = rowStride,
            pixelStride = 1,
        )
        val reader = MultiFormatReader().apply {
            setHints(
                mapOf(
                    DecodeHintType.POSSIBLE_FORMATS to listOf(BarcodeFormat.QR_CODE),
                    DecodeHintType.TRY_HARDER to true,
                ),
            )
        }
        val decoded = reader.decodeWithState(
            BinaryBitmap(
                HybridBinarizer(
                    PlanarYUVLuminanceSource(unpacked, size, size, 0, 0, size, size, false),
                ),
            ),
        )
        assertEquals(payload, decoded.text)
    }
}

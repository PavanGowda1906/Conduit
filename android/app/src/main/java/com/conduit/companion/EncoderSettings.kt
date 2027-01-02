package com.conduit.companion

/** Pure sizing / orientation math shared by the camera and mirror streamers (JVM-testable). */
object EncoderSettings {
    /** Encoders on MediaTek / Qualcomm / Tensor accept 16-aligned sizes everywhere. */
    const val ALIGN = 16

    data class Size(val width: Int, val height: Int) {
        val longEdge: Int get() = maxOf(width, height)
    }

    private fun align(v: Int): Int = maxOf(ALIGN, (v / ALIGN) * ALIGN)

    /** Scales [src] down (never up) so its long edge is at most [maxEdge], 16-aligned, aspect kept. */
    fun fit(src: Size, maxEdge: Int): Size {
        require(src.width > 0 && src.height > 0) { "empty source" }
        val scale = minOf(1.0, maxEdge.toDouble() / src.longEdge)
        return Size(align((src.width * scale).toInt()), align((src.height * scale).toInt()))
    }

    /** Shrinks by 25% (for encoder configure retries), still 16-aligned. */
    fun shrink(size: Size): Size = Size(align(size.width * 3 / 4), align(size.height * 3 / 4))

    /**
     * Picks a camera output size: the largest whose long edge fits [maxEdge], preferring 16:9,
     * then 4:3, then anything. Falls back to the smallest available size.
     */
    fun chooseCaptureSize(available: List<Size>, maxEdge: Int): Size? {
        if (available.isEmpty()) return null
        // Encoders crop 1080 -> 1088 internally, so only even sizes are required here.
        val fitting = available.filter { it.longEdge <= maxEdge && it.width % 2 == 0 && it.height % 2 == 0 }
        if (fitting.isEmpty()) return available.minByOrNull { it.width.toLong() * it.height }
        fun ratio(s: Size, w: Int, h: Int) = maxOf(s.width, s.height) * h == minOf(s.width, s.height) * w
        val wide = fitting.filter { ratio(it, 16, 9) }
        val classic = fitting.filter { ratio(it, 4, 3) }
        return (wide.ifEmpty { classic.ifEmpty { fitting } }).maxByOrNull { it.width.toLong() * it.height }
    }

    /**
     * Clockwise degrees the viewer rotates a camera frame to show it upright, from the sensor
     * mounting and the physical device orientation (`OrientationEventListener` quadrant). Same
     * formula as `CaptureRequest.JPEG_ORIENTATION`.
     */
    fun cameraRotation(sensorOrientation: Int, deviceDeg: Int, front: Boolean, lock: Int): Int {
        if (lock != MediaWire.ROTATION_FOLLOW_GRAVITY) return lock
        val device = ((deviceDeg + 45) / 90 * 90) % 360
        return if (front) (sensorOrientation - device + 360) % 360 else (sensorOrientation + device) % 360
    }

    fun clampBitrate(bps: Int): Int = bps.coerceIn(MediaWire.MIN_BITRATE, MediaWire.MAX_BITRATE)

    /** The encoders to try after [skip], none twice. */
    fun encodersLeft(all: List<String>, skip: Set<String>): List<String> = all.distinct().filter { it !in skip }

    fun clampFps(fps: Int): Int = fps.coerceIn(1, MediaWire.MAX_FPS)

    /** Maps a normalized 0..65535 coordinate onto `0 until extent` pixels. */
    fun denormalize(v: Int, extent: Int): Float {
        if (extent <= 0) return 0f
        return (v.coerceIn(0, 0xFFFF).toFloat() / 0xFFFF) * (extent - 1)
    }
}

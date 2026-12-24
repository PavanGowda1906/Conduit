package com.conduit.companion

import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.HandlerThread
import android.os.Process
import android.os.SystemClock
import android.view.Surface
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Shared hardware H.264 encoder fed by a `Surface` (Camera2 or a MediaProjection
 * `VirtualDisplay`). Low-latency settings: Baseline profile where offered, no B-frames, one IDR
 * per second, SPS/PPS prepended to every IDR, `KEY_LATENCY = 1` and realtime priority where the
 * platform supports them. Output is copied once out of the codec buffer and handed to [sink] on
 * the encoder's own thread; the sink must not block (it feeds a drop-oldest queue).
 */
class H264SurfaceEncoder private constructor(
    private val codec: MediaCodec,
    val size: EncoderSettings.Size,
    private val thread: HandlerThread,
    val inputSurface: Surface,
) {
    fun interface Sink {
        /** [flags] uses [MediaWire] bits; [size] is the size of the encoder that made this frame. */
        fun onEncoded(flags: Int, ptsUs: Long, size: EncoderSettings.Size, data: ByteArray)
    }

    fun interface ErrorListener {
        fun onEncoderError()
    }

    private val released = AtomicBoolean(false)
    private val handler = Handler(thread.looper)
    private val keyframes = KeyframeThrottle(SystemClock::elapsedRealtime)

    /** Asks for an IDR frame; requests close together are merged ([KeyframeThrottle]). Any thread. */
    fun requestKeyframe() {
        if (released.get()) return
        when (val wait = keyframes.request()) {
            null -> Unit
            0L -> syncFrame()
            else -> handler.postDelayed({
                keyframes.served()
                syncFrame()
            }, wait)
        }
    }

    private fun syncFrame() {
        if (released.get()) return
        runCatching {
            codec.setParameters(Bundle().apply { putInt(MediaCodec.PARAMETER_KEY_REQUEST_SYNC_FRAME, 0) })
        }
    }

    fun setBitrate(bps: Int) {
        if (released.get()) return
        runCatching {
            codec.setParameters(Bundle().apply {
                putInt(MediaCodec.PARAMETER_KEY_VIDEO_BITRATE, EncoderSettings.clampBitrate(bps))
            })
        }
    }

    /** Stops and frees the codec, its input surface and the callback thread. Idempotent. */
    fun release() {
        if (!released.compareAndSet(false, true)) return
        runCatching { codec.signalEndOfInputStream() }
        runCatching { codec.stop() }
        runCatching { codec.release() }
        runCatching { inputSurface.release() }
        handler.removeCallbacksAndMessages(null)
        thread.quitSafely()
    }

    companion object {
        private const val MIME = MediaFormat.MIMETYPE_VIDEO_AVC
        private const val REPEAT_FRAME_US = 100_000L

        /**
         * Configures and starts an encoder for [requested] (16-aligned). If the codec refuses the
         * size it retries smaller, and if it refuses the low-latency keys it retries without them.
         */
        fun create(
            requested: EncoderSettings.Size,
            fps: Int,
            bitrateBps: Int,
            sink: Sink,
            onError: ErrorListener,
        ): H264SurfaceEncoder {
            var size = requested
            var lastError: Exception? = null
            repeat(3) {
                for (lowLatency in listOf(true, false)) {
                    val codec = try {
                        MediaCodec.createEncoderByType(MIME)
                    } catch (e: Exception) {
                        throw IllegalStateException("no H.264 encoder", e)
                    }
                    val thread = HandlerThread("conduit-h264", Process.THREAD_PRIORITY_DISPLAY).apply { start() }
                    // F-55: a surface made before a failed start() must be released with the codec.
                    var surface: android.view.Surface? = null
                    try {
                        val format = buildFormat(codec, size, EncoderSettings.clampFps(fps), EncoderSettings.clampBitrate(bitrateBps), lowLatency)
                        val encoder = arrayOfNulls<H264SurfaceEncoder>(1)
                        codec.setCallback(callback(sink, onError) { encoder[0] }, Handler(thread.looper))
                        codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
                        val input = codec.createInputSurface().also { surface = it }
                        val e = H264SurfaceEncoder(codec, size, thread, input)
                        encoder[0] = e
                        codec.start()
                        return e
                    } catch (e: Exception) {
                        lastError = e
                        surface?.let { runCatching { it.release() } }
                        runCatching { codec.release() }
                        thread.quitSafely()
                    }
                }
                size = EncoderSettings.shrink(size)
            }
            throw IllegalStateException("H.264 encoder configure failed", lastError)
        }

        private fun buildFormat(
            codec: MediaCodec,
            size: EncoderSettings.Size,
            fps: Int,
            bitrate: Int,
            lowLatency: Boolean,
        ): MediaFormat {
            val format = MediaFormat.createVideoFormat(MIME, size.width, size.height)
            format.setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface)
            format.setInteger(MediaFormat.KEY_BIT_RATE, bitrate)
            format.setInteger(MediaFormat.KEY_FRAME_RATE, fps)
            format.setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 1)
            // A still screen produces no new frames; repeating keeps the Mac decoder fed.
            format.setLong(MediaFormat.KEY_REPEAT_PREVIOUS_FRAME_AFTER, REPEAT_FRAME_US)
            format.setInteger(MediaFormat.KEY_PREPEND_HEADER_TO_SYNC_FRAMES, 1)
            format.setInteger(MediaFormat.KEY_MAX_B_FRAMES, 0)
            val caps = runCatching { codec.codecInfo.getCapabilitiesForType(MIME) }.getOrNull()
            val encoderCaps = caps?.encoderCapabilities
            val mode = when {
                encoderCaps?.isBitrateModeSupported(MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_CBR) == true ->
                    MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_CBR
                else -> MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_VBR
            }
            format.setInteger(MediaFormat.KEY_BITRATE_MODE, mode)
            if (lowLatency) {
                val baseline = caps?.profileLevels?.firstOrNull {
                    it.profile == MediaCodecInfo.CodecProfileLevel.AVCProfileBaseline
                }
                if (baseline != null) {
                    format.setInteger(MediaFormat.KEY_PROFILE, baseline.profile)
                    format.setInteger(MediaFormat.KEY_LEVEL, baseline.level)
                }
                format.setInteger(MediaFormat.KEY_PRIORITY, 0)
                format.setInteger(MediaFormat.KEY_OPERATING_RATE, fps)
                // KEY_FRAME_RATE is only a hint: a 120 Hz screen would feed the encoder twice the
                // frames the computer asked for, and the bit rate and the link with them.
                format.setFloat(MediaFormat.KEY_MAX_FPS_TO_ENCODER, fps.toFloat())
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    format.setInteger(MediaFormat.KEY_LATENCY, 1)
                }
            }
            return format
        }

        private fun callback(
            sink: Sink,
            onError: ErrorListener,
            self: () -> H264SurfaceEncoder?,
        ) = object : MediaCodec.Callback() {
            override fun onInputBufferAvailable(codec: MediaCodec, index: Int) = Unit

            override fun onOutputBufferAvailable(codec: MediaCodec, index: Int, info: MediaCodec.BufferInfo) {
                val enc = self()
                if (enc == null || enc.released.get()) return
                try {
                    if (info.size > 0 && info.size <= MediaWire.MAX_AU_BYTES) {
                        val buf = codec.getOutputBuffer(index)
                        if (buf != null) {
                            buf.position(info.offset)
                            buf.limit(info.offset + info.size)
                            val data = ByteArray(info.size)
                            buf.get(data)
                            var flags = 0
                            if (info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0 || MediaWire.leadsWithSps(data)) {
                                flags = flags or MediaWire.FLAG_CONFIG
                            }
                            if (info.flags and MediaCodec.BUFFER_FLAG_KEY_FRAME != 0) flags = flags or MediaWire.FLAG_KEY
                            sink.onEncoded(flags, info.presentationTimeUs, enc.size, data)
                        }
                    }
                    codec.releaseOutputBuffer(index, false)
                } catch (_: IllegalStateException) {
                    // Released concurrently while stopping.
                }
            }

            override fun onError(codec: MediaCodec, e: MediaCodec.CodecException) {
                if (self()?.released?.get() == false) onError.onEncoderError()
            }

            override fun onOutputFormatChanged(codec: MediaCodec, format: MediaFormat) = Unit
        }
    }
}

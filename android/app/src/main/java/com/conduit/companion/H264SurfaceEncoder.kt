package com.conduit.companion

import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaCodecList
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
 * `VirtualDisplay`). Settings follow scrcpy's `SurfaceEncoder`: the encoder's own profile, VBR,
 * no B-frames, an IDR every [I_FRAME_INTERVAL_S] seconds (plus one on demand whenever a frame
 * was lost: [requestKeyframe]), SPS/PPS before every IDR ([StreamHeader]), a still screen repeated every
 * 100 ms, `KEY_LATENCY = 1` and realtime priority. A forced Baseline profile, CBR and an IDR
 * every second made the picture pulse once a second and spiked the bitrate on Wi-Fi. Output is
 * copied once out of the codec buffer and handed to [sink] on the encoder's own thread; the
 * sink must not block (it feeds a drop-oldest queue).
 */
class H264SurfaceEncoder private constructor(
    private val codec: MediaCodec,
    val size: EncoderSettings.Size,
    private val thread: HandlerThread,
    val inputSurface: Surface,
    private val copied: CopiedPictures? = null,
) {
    fun interface Sink {
        /** [flags] uses [MediaWire] bits; [size] is the size of the encoder that made this frame. */
        fun onEncoded(flags: Int, ptsUs: Long, size: EncoderSettings.Size, data: ByteArray)
    }

    fun interface ErrorListener {
        fun onEncoderError()
    }

    /** Of the codec, for [create]'s `skip`. */
    val name: String = runCatching { codec.name }.getOrDefault("")

    /** One that breaks before its first picture can't be used with this phone's camera or screen: another may. */
    @Volatile
    var gavePicture = false
        private set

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
        copied?.close()
        runCatching { codec.signalEndOfInputStream() }
        runCatching { codec.stop() }
        runCatching { codec.release() }
        runCatching { inputSurface.release() }
        handler.removeCallbacksAndMessages(null)
        thread.quitSafely()
    }

    companion object {
        private const val MIME = MediaFormat.MIMETYPE_VIDEO_AVC
        /** `MediaFormat` key (API 29+, hidden constant) scrcpy uses for `--max-fps`. */
        private const val KEY_MAX_FPS_TO_ENCODER = "max-fps-to-encoder"
        private const val REPEAT_FRAME_US = 100_000L
        /** scrcpy's default; losses are repaired by an IDR on request, not by waiting for one. */
        private const val I_FRAME_INTERVAL_S = 10

        /**
         * Configures and starts an encoder for [requested] (16-aligned). If the codec refuses the
         * size it retries smaller, and if it refuses the low-latency keys it retries without them
         * (and then with Baseline, the most widely accepted profile). Both ways once more without
         * asking it for the header ([StreamHeader]). Then the phone's other encoders, in Android's order: on some
         * phones the video chip can't be used. [skip] names those that already broke. [copies]: the camera's pictures
         * are copied into the encoder ([CopiedPictures]).
         */
        fun create(
            requested: EncoderSettings.Size,
            fps: Int,
            bitrateBps: Int,
            sink: Sink,
            onError: ErrorListener,
            skip: Set<String> = emptySet(),
            copies: Boolean = false,
        ): H264SurfaceEncoder {
            var lastError: Exception? = null
            // Null: the one Android itself picks.
            val names = (if (skip.isEmpty()) listOf(null) else emptyList()) + EncoderSettings.encodersLeft(encoders(), skip)
            for (name in names) {
                try {
                    return create(name, requested, fps, bitrateBps, sink, onError, copies)
                } catch (e: IllegalStateException) {
                    lastError = e
                }
            }
            throw IllegalStateException("no H.264 encoder", lastError)
        }

        /** Whether [create] has an encoder left without those in [skip]. */
        fun hasAnother(skip: Set<String>): Boolean = EncoderSettings.encodersLeft(encoders(), skip).isNotEmpty()

        /** The phone's H.264 encoders that take a `Surface`, in Android's order. */
        private fun encoders(): List<String> = runCatching {
            MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos.filter { info ->
                info.isEncoder && (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q || !info.isAlias) &&
                    info.supportedTypes.any { it.equals(MIME, ignoreCase = true) } &&
                    MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface in info.getCapabilitiesForType(MIME).colorFormats
            }.map { it.name }
        }.getOrDefault(emptyList())

        private fun create(
            name: String?,
            requested: EncoderSettings.Size,
            fps: Int,
            bitrateBps: Int,
            sink: Sink,
            onError: ErrorListener,
            copies: Boolean,
        ): H264SurfaceEncoder {
            var size = requested
            var lastError: Exception? = null
            // The camera gives copies in its own sizes only.
            repeat(if (copies) 1 else 3) {
                for ((asksForHeader, lowLatency) in listOf(true to true, true to false, false to true, false to false)) {
                    val codec = try {
                        if (name == null) MediaCodec.createEncoderByType(MIME) else MediaCodec.createByCodecName(name)
                    } catch (e: Exception) {
                        throw IllegalStateException("no H.264 encoder", e)
                    }
                    val thread = HandlerThread("conduit-h264", Process.THREAD_PRIORITY_DISPLAY).apply { start() }
                    // F-55: a surface made before a failed start() must be released with the codec.
                    var surface: android.view.Surface? = null
                    var copied: CopiedPictures? = null
                    try {
                        val format = buildFormat(codec, size, EncoderSettings.clampFps(fps), EncoderSettings.clampBitrate(bitrateBps), lowLatency, asksForHeader, copies)
                        val encoder = arrayOfNulls<H264SurfaceEncoder>(1)
                        codec.setCallback(callback(sink, onError) { encoder[0] }, Handler(thread.looper))
                        codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
                        if (copies) copied = CopiedPictures(size, Handler(thread.looper))
                        val input = (copied?.surface ?: codec.createInputSurface()).also { surface = it }
                        val e = H264SurfaceEncoder(codec, size, thread, input, copied)
                        encoder[0] = e
                        codec.start()
                        return e
                    } catch (e: Exception) {
                        lastError = e
                        copied?.close()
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
            asksForHeader: Boolean,
            copies: Boolean,
        ): MediaFormat {
            val format = MediaFormat.createVideoFormat(MIME, size.width, size.height)
            format.setInteger(
                MediaFormat.KEY_COLOR_FORMAT,
                if (copies) MediaCodecInfo.CodecCapabilities.COLOR_FormatYUV420Flexible else MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface,
            )
            format.setInteger(MediaFormat.KEY_BIT_RATE, bitrate)
            format.setInteger(MediaFormat.KEY_FRAME_RATE, fps)
            format.setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, I_FRAME_INTERVAL_S)
            // A still screen produces no new frames; repeating keeps the Mac decoder fed.
            if (!copies) format.setLong(MediaFormat.KEY_REPEAT_PREVIOUS_FRAME_AFTER, REPEAT_FRAME_US)
            if (asksForHeader) format.setInteger(MediaFormat.KEY_PREPEND_HEADER_TO_SYNC_FRAMES, 1)
            format.setInteger(MediaFormat.KEY_MAX_B_FRAMES, 0)
            val caps = runCatching { codec.codecInfo.getCapabilitiesForType(MIME) }.getOrNull()
            val encoderCaps = caps?.encoderCapabilities
            if (encoderCaps?.isBitrateModeSupported(MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_VBR) == true) {
                format.setInteger(MediaFormat.KEY_BITRATE_MODE, MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_VBR)
            }
            if (lowLatency) {
                // Encoder's own profile (usually High with no B-frames): sharper than Baseline at
                // the same bitrate.
                format.setInteger(MediaFormat.KEY_PRIORITY, 0)
                // Never more frames than asked for, even when the screen redraws faster.
                format.setFloat(KEY_MAX_FPS_TO_ENCODER, fps.toFloat())
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    format.setInteger(MediaFormat.KEY_LATENCY, 1)
                }
            } else {
                val baseline = caps?.profileLevels?.firstOrNull {
                    it.profile == MediaCodecInfo.CodecProfileLevel.AVCProfileBaseline
                }
                if (baseline != null) {
                    format.setInteger(MediaFormat.KEY_PROFILE, baseline.profile)
                    format.setInteger(MediaFormat.KEY_LEVEL, baseline.level)
                }
            }
            return format
        }

        private fun callback(
            sink: Sink,
            onError: ErrorListener,
            self: () -> H264SurfaceEncoder?,
        ) = object : MediaCodec.Callback() {
            private val header = StreamHeader()

            override fun onInputBufferAvailable(codec: MediaCodec, index: Int) {
                self()?.copied?.room(codec, index)
            }

            override fun onOutputBufferAvailable(codec: MediaCodec, index: Int, info: MediaCodec.BufferInfo) {
                val enc = self()
                if (enc == null || enc.released.get()) return
                try {
                    if (info.size > 0 && info.size <= MediaWire.MAX_AU_BYTES) {
                        val buf = codec.getOutputBuffer(index)
                        if (buf != null) {
                            buf.position(info.offset)
                            buf.limit(info.offset + info.size)
                            val isConfig = info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0
                            val isKey = info.flags and MediaCodec.BUFFER_FLAG_KEY_FRAME != 0
                            val data = header.before(ByteArray(info.size).also { buf.get(it) }, isConfig, isKey)
                            var flags = 0
                            if (isConfig || MediaWire.leadsWithSps(data)) flags = flags or MediaWire.FLAG_CONFIG
                            if (isKey) flags = flags or MediaWire.FLAG_KEY
                            if (!isConfig) enc.gavePicture = true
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

/**
 * Puts the encoder's SPS/PPS before every key picture, so that the computer can start with any of them. Encoders have a
 * setting for it, but some refuse to start with it (Android's own `c2.android.avc.encoder`).
 */
internal class StreamHeader {
    private var header: ByteArray? = null

    fun before(data: ByteArray, isConfig: Boolean, isKey: Boolean): ByteArray {
        if (isConfig) {
            if (!isKey) header = data
            return data
        }
        val h = header
        return if (!isKey || h == null || MediaWire.leadsWithSps(data) || h.size + data.size > MediaWire.MAX_AU_BYTES) data else h + data
    }
}

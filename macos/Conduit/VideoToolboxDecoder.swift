import ConduitHelpers
import CoreMedia
import CoreVideo
import Foundation
import VideoToolbox

/// A decoded picture ready for `AVSampleBufferDisplayLayer`, plus the pixel buffer for snapshots.
struct DecodedPicture: @unchecked Sendable {
    // CoreMedia / CoreVideo buffers are immutable once decoded and safe to hand across threads.
    let sample: CMSampleBuffer
    let pixels: CVPixelBuffer
    let width: Int
    let height: Int
    let rotation: Int
}

/// Hardware H.264 decoding with `VTDecompressionSession` (`RealTime = true`, NV12 IOSurface
/// output). All state lives on one serial queue; frames come in from the Rust pump thread in order.
///
/// Recovery rules: a new SPS/PPS (size, profile, rotation of the phone's encoder) rebuilds the
/// format description and session; after a decode error or any gap the decoder waits for the
/// next IDR and asks the phone for one, so a broken picture is never shown.
final class VideoToolboxDecoder: @unchecked Sendable {
    /// Called on an arbitrary VideoToolbox thread.
    var onPicture: (@Sendable (DecodedPicture) -> Void)?
    /// Called on the decoder queue when an IDR is needed to resume.
    var onNeedKeyframe: (@Sendable (_ streamId: UInt32) -> Void)?

    private let queue = DispatchQueue(label: "com.conduit.mac.h264", qos: .userInteractive)
    // Queue-confined state.
    private var format: CMVideoFormatDescription?
    private var session: VTDecompressionSession?
    private var sps = Data()
    private var pps = Data()
    private var needKey = true
    private var streamId: UInt32 = 0
    private var decodedCount: UInt64 = 0
    private var droppedCount: UInt64 = 0

    func enqueue(_ frame: VideoFrame) {
        queue.async { [self] in decode(frame) }
    }

    /// Drops all state (new stream, tunnel lost). The next frame must carry SPS/PPS + IDR.
    func reset() {
        queue.async { [self] in
            invalidate()
            format = nil
            sps = Data()
            pps = Data()
            needKey = true
            streamId = 0
        }
    }

    func stats(_ done: @escaping @Sendable (_ decoded: UInt64, _ dropped: UInt64) -> Void) {
        queue.async { [self] in done(decodedCount, droppedCount) }
    }

    deinit {
        if let session { VTDecompressionSessionInvalidate(session) }
    }

    // MARK: Queue

    private func decode(_ frame: VideoFrame) {
        if frame.streamId != streamId {
            invalidate()
            format = nil
            sps = Data()
            pps = Data()
            needKey = true
            streamId = frame.streamId
        }
        if frame.isEndOfStream { return }
        let nals = AnnexB.split(frame.data)
        if let ps = AnnexB.parameterSets(in: nals), ps.sps != sps || ps.pps != pps {
            sps = ps.sps
            pps = ps.pps
            rebuildFormat()
        }
        let isKey = frame.isKeyframe || AnnexB.containsIDR(nals)
        if needKey && !isKey {
            droppedCount += 1
            return
        }
        guard let format else {
            requestKeyframe()
            return
        }
        if session == nil, !makeSession(format) {
            requestKeyframe()
            return
        }
        let sample = AnnexB.avccSample(from: nals)
        guard !sample.isEmpty, let buffer = makeSampleBuffer(sample, format: format, ptsUs: frame.ptsUs) else { return }
        needKey = false
        submit(buffer, rotation: Int(frame.rotation))
    }

    private func rebuildFormat() {
        var desc: CMVideoFormatDescription?
        let status: OSStatus = sps.withUnsafeBytes { spsRaw in
            pps.withUnsafeBytes { ppsRaw in
                guard let s = spsRaw.bindMemory(to: UInt8.self).baseAddress,
                      let p = ppsRaw.bindMemory(to: UInt8.self).baseAddress
                else { return OSStatus(kCMFormatDescriptionError_InvalidParameter) }
                let pointers: [UnsafePointer<UInt8>] = [s, p]
                let sizes: [Int] = [sps.count, pps.count]
                return CMVideoFormatDescriptionCreateFromH264ParameterSets(
                    allocator: kCFAllocatorDefault,
                    parameterSetCount: 2,
                    parameterSetPointers: pointers,
                    parameterSetSizes: sizes,
                    nalUnitHeaderLength: 4,
                    formatDescriptionOut: &desc
                )
            }
        }
        guard status == noErr, let desc else {
            format = nil
            invalidate()
            needKey = true
            return
        }
        if let session, VTDecompressionSessionCanAcceptFormatDescription(session, formatDescription: desc) {
            format = desc
            return
        }
        invalidate()
        format = desc
        needKey = true
    }

    private func makeSession(_ format: CMVideoFormatDescription) -> Bool {
        let spec: [CFString: Any] = [kVTVideoDecoderSpecification_EnableHardwareAcceleratedVideoDecoder: true]
        let attrs: [CFString: Any] = [
            kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
            kCVPixelBufferIOSurfacePropertiesKey: [String: Any](),
            kCVPixelBufferMetalCompatibilityKey: true,
        ]
        var out: VTDecompressionSession?
        let status = VTDecompressionSessionCreate(
            allocator: kCFAllocatorDefault,
            formatDescription: format,
            decoderSpecification: spec as CFDictionary,
            imageBufferAttributes: attrs as CFDictionary,
            outputCallback: nil,
            decompressionSessionOut: &out
        )
        guard status == noErr, let out else { return false }
        VTSessionSetProperty(out, key: kVTDecompressionPropertyKey_RealTime, value: kCFBooleanTrue)
        session = out
        return true
    }

    private func makeSampleBuffer(_ avcc: Data, format: CMVideoFormatDescription, ptsUs: UInt64) -> CMSampleBuffer? {
        var block: CMBlockBuffer?
        guard CMBlockBufferCreateWithMemoryBlock(
            allocator: kCFAllocatorDefault, memoryBlock: nil, blockLength: avcc.count,
            blockAllocator: kCFAllocatorDefault, customBlockSource: nil, offsetToData: 0,
            dataLength: avcc.count, flags: kCMBlockBufferAssureMemoryNowFlag, blockBufferOut: &block
        ) == kCMBlockBufferNoErr, let block else { return nil }
        let copied = avcc.withUnsafeBytes { raw -> OSStatus in
            guard let base = raw.baseAddress else { return OSStatus(kCMBlockBufferBadPointerParameterErr) }
            return CMBlockBufferReplaceDataBytes(with: base, blockBuffer: block, offsetIntoDestination: 0, dataLength: avcc.count)
        }
        guard copied == kCMBlockBufferNoErr else { return nil }
        var timing = CMSampleTimingInfo(
            duration: .invalid,
            presentationTimeStamp: CMTime(value: CMTimeValue(clamping: ptsUs), timescale: 1_000_000),
            decodeTimeStamp: .invalid
        )
        var size = avcc.count
        var sample: CMSampleBuffer?
        guard CMSampleBufferCreateReady(
            allocator: kCFAllocatorDefault, dataBuffer: block, formatDescription: format,
            sampleCount: 1, sampleTimingEntryCount: 1, sampleTimingArray: &timing,
            sampleSizeEntryCount: 1, sampleSizeArray: &size, sampleBufferOut: &sample
        ) == noErr else { return nil }
        return sample
    }

    private func submit(_ buffer: CMSampleBuffer, rotation: Int) {
        guard let session else { return }
        let deliver = onPicture
        let status = VTDecompressionSessionDecodeFrame(
            session, sampleBuffer: buffer, flags: [._1xRealTimePlayback], infoFlagsOut: nil
        ) { status, _, imageBuffer, pts, _ in
            guard status == noErr, let imageBuffer, let deliver else { return }
            guard let picture = Self.displayable(imageBuffer, pts: pts, rotation: rotation) else { return }
            deliver(picture)
        }
        if status == noErr {
            decodedCount += 1
        } else {
            // kVTInvalidSessionErr after sleep / GPU reset, or a corrupt frame: rebuild on the next IDR.
            droppedCount += 1
            invalidate()
            requestKeyframe()
        }
    }

    /// Wraps a decoded pixel buffer in a sample buffer marked "display immediately".
    private static func displayable(_ pixels: CVImageBuffer, pts: CMTime, rotation: Int) -> DecodedPicture? {
        var desc: CMVideoFormatDescription?
        guard CMVideoFormatDescriptionCreateForImageBuffer(
            allocator: kCFAllocatorDefault, imageBuffer: pixels, formatDescriptionOut: &desc
        ) == noErr, let desc else { return nil }
        var timing = CMSampleTimingInfo(duration: .invalid, presentationTimeStamp: pts, decodeTimeStamp: .invalid)
        var sample: CMSampleBuffer?
        guard CMSampleBufferCreateReadyWithImageBuffer(
            allocator: kCFAllocatorDefault, imageBuffer: pixels, formatDescription: desc,
            sampleTiming: &timing, sampleBufferOut: &sample
        ) == noErr, let sample else { return nil }
        if let attachments = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: true),
           CFArrayGetCount(attachments) > 0 {
            let dict = unsafeBitCast(CFArrayGetValueAtIndex(attachments, 0), to: CFMutableDictionary.self)
            CFDictionarySetValue(
                dict,
                Unmanaged.passUnretained(kCMSampleAttachmentKey_DisplayImmediately).toOpaque(),
                Unmanaged.passUnretained(kCFBooleanTrue).toOpaque()
            )
        }
        return DecodedPicture(
            sample: sample, pixels: pixels,
            width: CVPixelBufferGetWidth(pixels), height: CVPixelBufferGetHeight(pixels),
            rotation: rotation
        )
    }

    private func requestKeyframe() {
        needKey = true
        if streamId != 0 { onNeedKeyframe?(streamId) }
    }

    private func invalidate() {
        if let session {
            VTDecompressionSessionWaitForAsynchronousFrames(session)
            VTDecompressionSessionInvalidate(session)
        }
        session = nil
    }
}

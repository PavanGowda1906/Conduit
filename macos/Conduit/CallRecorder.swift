import AVFoundation
import ConduitHelpers

/// The file of one recorded call. Everything happens on its own queue; only the file has the sound.
///
/// Written in pieces of a few seconds: `AVAudioFile` makes a file that nothing can open until it is closed, so a crash or an empty battery in the middle
/// of a call took all of it.
final class CallRecorder: @unchecked Sendable {
    struct Take: Sendable {
        let url: URL
        /// Something was to be heard, and nothing went wrong while it was written.
        let isGood: Bool
    }

    private struct CannotWrite: Error {}

    let url: URL
    private let queue = DispatchQueue(label: "conduit.call.recording", qos: .userInitiated)
    private let format: CMAudioFormatDescription
    private let writer: AVAssetWriter
    private let input: AVAssetWriterInput
    /// Sound the writer had no room for yet.
    private var waiting: [Int16] = []
    private var written: Int64 = 0
    private var hasSound = false
    private var hasFailed = false
    private var isClosed = false

    /// What an interrupted recording may lose of its end.
    private static let piece = CMTime(seconds: 2, preferredTimescale: 600)
    /// A disk that takes nothing for this long won't any more.
    private static let mostWaiting = Int(CallVoice.rate) * 20

    /// Opens the file. Not on the main thread.
    init(_ url: URL) throws {
        self.url = url
        let settings: [String: Any] = [AVFormatIDKey: kAudioFormatMPEG4AAC, AVSampleRateKey: CallVoice.rate, AVNumberOfChannelsKey: 1,
                                       AVEncoderBitRateKey: 96000]
        guard let pcm = AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: CallVoice.rate, channels: 1, interleaved: true) else { throw CannotWrite() }
        format = pcm.formatDescription
        writer = try AVAssetWriter(url: url, fileType: .m4a)
        input = AVAssetWriterInput(mediaType: .audio, outputSettings: settings)
        input.expectsMediaDataInRealTime = true
        writer.movieFragmentInterval = Self.piece
        guard writer.canAdd(input) else { throw CannotWrite() }
        writer.add(input)
        guard writer.startWriting() else { throw writer.error ?? CannotWrite() }
        writer.startSession(atSourceTime: .zero)
    }

    func add(_ samples: [Int16]) {
        queue.async { [self] in
            guard !isClosed, !hasFailed, !samples.isEmpty else { return }
            hasSound = hasSound || samples.contains { $0 != 0 }
            waiting += samples
            write()
            hasFailed = hasFailed || waiting.count > Self.mostWaiting
        }
    }

    /// Hands over what waits, if there is room.
    private func write() {
        guard !waiting.isEmpty, input.isReadyForMoreMediaData else { return }
        guard let sound = Self.buffer(waiting, at: written, format), input.append(sound) else {
            hasFailed = true
            return
        }
        written += Int64(waiting.count)
        waiting.removeAll(keepingCapacity: true)
    }

    private static func buffer(_ samples: [Int16], at start: Int64, _ format: CMAudioFormatDescription) -> CMSampleBuffer? {
        let bytes = samples.count * MemoryLayout<Int16>.size
        var block: CMBlockBuffer?
        guard CMBlockBufferCreateWithMemoryBlock(allocator: nil, memoryBlock: nil, blockLength: bytes, blockAllocator: nil, customBlockSource: nil,
                                                 offsetToData: 0, dataLength: bytes, flags: kCMBlockBufferAssureMemoryNowFlag, blockBufferOut: &block) == noErr,
              let block,
              samples.withUnsafeBytes({ raw in
                  raw.baseAddress.map { CMBlockBufferReplaceDataBytes(with: $0, blockBuffer: block, offsetIntoDestination: 0, dataLength: bytes) }
              }) == noErr else { return nil }
        var sound: CMSampleBuffer?
        let made = CMAudioSampleBufferCreateReadyWithPacketDescriptions(allocator: nil, dataBuffer: block, formatDescription: format, sampleCount: samples.count,
                                                                        presentationTimeStamp: CMTime(value: start, timescale: CMTimeScale(CallVoice.rate)),
                                                                        packetDescriptions: nil, sampleBufferOut: &sound)
        return made == noErr ? sound : nil
    }

    /// Whether anything was to be heard so far.
    func isSilent() async -> Bool {
        await withCheckedContinuation { done in queue.async { [self] in done.resume(returning: !hasSound) } }
    }

    /// Closes it. A file without any sound is taken away again.
    func finish() async -> Take {
        await withCheckedContinuation { done in
            queue.async { [self] in
                isClosed = true
                for _ in 0..<100 where !waiting.isEmpty && !hasFailed {
                    write()
                    if !waiting.isEmpty { usleep(20_000) }
                }
                let isWhole = waiting.isEmpty && !hasFailed
                guard hasSound, writer.status == .writing else {
                    writer.cancelWriting()
                    if !hasSound { try? FileManager.default.removeItem(at: url) }
                    return done.resume(returning: Take(url: url, isGood: false))
                }
                input.markAsFinished()
                writer.finishWriting { [self] in
                    done.resume(returning: Take(url: url, isGood: isWhole && writer.status == .completed))
                }
            }
        }
    }
}

import ConduitHelpers
import CoreImage
import ImageIO
import ScreenCaptureKit

/// Shares the main screen with the phone as JPEG pictures while the phone looks at it. macOS sends a picture
/// only when something changed; the next one goes out once the phone took the last, so a slow link gets fewer
/// pictures, not older ones.
final class RemotePcScreen: NSObject, SCStreamOutput, SCStreamDelegate, @unchecked Sendable {
    struct Request: Equatable, Sendable {
        var maxEdge: Int
        var fps: Int
        var quality: Int
    }

    enum End: Sendable { case phoneClosed, failed }

    private let client: ConduitClient
    private let request: Request
    private let onEnd: @Sendable (End) -> Void
    private let queue = DispatchQueue(label: "com.conduit.mac.remote-pc-screen", qos: .userInitiated)
    private let ci = CIContext(options: [.cacheIntermediates: false])
    // On `queue` only.
    private var stream: SCStream?
    private var newest: CVPixelBuffer?
    private var sending = false
    private var failures = 0
    private var seq: UInt32 = 0
    private var ended = false

    init(client: ConduitClient, request: Request, onEnd: @escaping @Sendable (End) -> Void) {
        self.client = client
        self.request = request
        self.onEnd = onEnd
    }

    func start() {
        Task.detached(priority: .userInitiated) { [self] in
            do {
                let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
                let main = CGMainDisplayID()
                guard let display = content.displays.first(where: { $0.displayID == main }) ?? content.displays.first,
                      let mode = CGDisplayCopyDisplayMode(display.displayID),
                      let size = RemotePcPicture.size(width: mode.pixelWidth, height: mode.pixelHeight, maxEdge: request.maxEdge)
                else { return finish(.failed) }
                let c = SCStreamConfiguration()
                c.width = size.width
                c.height = size.height
                c.minimumFrameInterval = CMTime(value: 1, timescale: CMTimeScale(max(1, request.fps)))
                c.queueDepth = 4
                c.pixelFormat = kCVPixelFormatType_32BGRA
                c.colorSpaceName = CGColorSpace.sRGB
                c.showsCursor = true
                let s = SCStream(filter: SCContentFilter(display: display, excludingWindows: []), configuration: c, delegate: self)
                try s.addStreamOutput(self, type: .screen, sampleHandlerQueue: queue)
                guard queue.sync(execute: { () -> Bool in
                    if !ended { stream = s }
                    return !ended
                }) else { return }
                try await s.startCapture()
                // Stopped while it was starting.
                if queue.sync(execute: { ended }) { try? await s.stopCapture() }
            } catch {
                finish(.failed)
            }
        }
    }

    /// The owner stops it: `onEnd` is not called.
    func stop() {
        queue.async { [self] in close() }
    }

    private func finish(_ why: End) {
        queue.async { [self] in
            guard !ended else { return }
            close()
            onEnd(why)
        }
    }

    // MARK: On `queue`

    private func close() {
        ended = true
        newest = nil
        guard let s = stream else { return }
        stream = nil
        Task { try? await s.stopCapture() }
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sample: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen, !ended, let picture = sample.imageBuffer,
              let info = (CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]])?.first,
              (info[.status] as? Int).flatMap(SCFrameStatus.init(rawValue:)) == .complete else { return }
        newest = picture
        sendNewest()
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) { finish(.failed) }

    private func sendNewest() {
        guard !sending, !ended, let picture = newest else { return }
        newest = nil
        let quality = CIImageRepresentationOption(rawValue: kCGImageDestinationLossyCompressionQuality as String)
        guard let sRGB = CGColorSpace(name: CGColorSpace.sRGB),
              let jpeg = ci.jpegRepresentation(of: CIImage(cvPixelBuffer: picture), colorSpace: sRGB,
                                               options: [quality: Double(request.quality) / 100]) else { return }
        sending = true
        seq &+= 1
        let (n, w, h) = (seq, UInt16(clamping: CVPixelBufferGetWidth(picture)), UInt16(clamping: CVPixelBufferGetHeight(picture)))
        Task { [self] in
            let shown = try? await client.sendRemotePcFrame(seq: n, width: w, height: h, jpeg: jpeg)
            queue.async { [self] in
                sending = false
                switch shown {
                case true?: failures = 0
                case false?: return finish(.phoneClosed)
                case nil:
                    failures += 1
                    if failures >= 5 { return finish(.failed) }
                }
                sendNewest()
            }
        }
    }
}

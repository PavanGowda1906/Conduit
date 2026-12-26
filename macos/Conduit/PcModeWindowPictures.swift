import ConduitHelpers
import CoreImage
import ScreenCaptureKit

/// The PC Mode display's picture while the Overview or the window switcher is open, for the cards of its
/// windows. It is taken from scrcpy's window on this Mac, only if Screen Recording is already allowed
/// (never asked for here), and is kept in memory until the last of the two closes. Nothing is captured
/// on the phone.
@MainActor
final class WindowPictureModel: ObservableObject {
    /// Pictures can be had. Without them the Overview stays a list and the switcher shows app icons.
    @Published private(set) var isOn = false
    /// The whole display, a few times a second.
    @Published private(set) var picture: CGImage?

    private var display: VirtualDisplayInfo?
    private var stream: WindowPictureStream?
    /// A stream that starts or answers after `stop` is dropped.
    private var run = 0

    func start(pid: pid_t?, display: VirtualDisplayInfo?, borderless: Bool) {
        guard !isOn, let pid, let display, CGPreflightScreenCaptureAccess() else { return }
        isOn = true
        self.display = display
        run += 1
        let run = self.run
        Task { [weak self] in
            guard let window = await ScrcpyWindowLocator.locate(pid: pid), let self, self.run == run,
                  let frame = WindowCards.pictureFrame(window: window.bounds, displayWidth: display.width,
                                                       displayHeight: display.height, borderless: borderless) else { return }
            let stream = WindowPictureStream(windowID: window.windowID, frame: frame) { [weak self] image in
                Task { @MainActor [weak self] in
                    if let self, self.run == run { self.picture = image }
                }
            }
            self.stream = stream
            stream.start()
        }
    }

    func stop() {
        guard isOn else { return }
        run += 1
        isOn = false
        picture = nil
        display = nil
        stream?.stop()
        stream = nil
    }

    /// `windows[index]` cut out of the picture; nil while it is covered or minimized, or there is no picture.
    func cut(_ windows: [PhoneTask], _ index: Int) -> CGImage? {
        guard let picture, let display, WindowCards.isUncovered(windows, index),
              let r = WindowCards.cut(windows[index].bounds, displayWidth: display.width, displayHeight: display.height,
                                      pictureWidth: picture.width, pictureHeight: picture.height) else { return nil }
        return picture.cropping(to: r)
    }
}

/// One window of another app as pictures, a few a second and only when something in it changed.
private final class WindowPictureStream: NSObject, SCStreamOutput, SCStreamDelegate, @unchecked Sendable {
    private static let maxWidth: CGFloat = 1600
    private static let picturesPerSecond: CMTimeScale = 5

    private let windowID: CGWindowID
    /// The part to show, in points from the top-left of the primary screen.
    private let frame: CGRect
    private let onPicture: @Sendable (CGImage) -> Void
    private let queue = DispatchQueue(label: "com.conduit.mac.pc-window-pictures", qos: .userInitiated)
    private let ci = CIContext(options: [.cacheIntermediates: false])
    // On `queue` only.
    private var stream: SCStream?
    private var ended = false

    init(windowID: CGWindowID, frame: CGRect, onPicture: @escaping @Sendable (CGImage) -> Void) {
        self.windowID = windowID
        self.frame = frame
        self.onPicture = onPicture
    }

    func start() {
        Task.detached(priority: .userInitiated) { [self] in
            // Allowed a moment ago; without it this call would ask the user.
            guard CGPreflightScreenCaptureAccess(),
                  let content = try? await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true),
                  let window = content.windows.first(where: { $0.windowID == windowID }),
                  let display = content.displays.max(by: { area($0) < area($1) }), area(display) > 0 else { return }
            let c = SCStreamConfiguration()
            // Only this window is drawn, at its place on the display: no shadow, no title bar, nothing above it.
            c.sourceRect = frame.offsetBy(dx: -display.frame.minX, dy: -display.frame.minY)
            let width = min(frame.width * 2, Self.maxWidth)
            c.width = Int(width)
            c.height = Int((width * frame.height / frame.width).rounded())
            c.minimumFrameInterval = CMTime(value: 1, timescale: Self.picturesPerSecond)
            c.pixelFormat = kCVPixelFormatType_32BGRA
            c.colorSpaceName = CGColorSpace.sRGB
            c.showsCursor = false
            let s = SCStream(filter: SCContentFilter(display: display, including: [window]), configuration: c, delegate: self)
            guard (try? s.addStreamOutput(self, type: .screen, sampleHandlerQueue: queue)) != nil,
                  queue.sync(execute: { () -> Bool in
                      if !ended { stream = s }
                      return !ended
                  }) else { return }
            try? await s.startCapture()
            // Stopped while it was starting.
            if queue.sync(execute: { ended }) { try? await s.stopCapture() }
        }
    }

    func stop() {
        queue.async { [self] in
            ended = true
            guard let s = stream else { return }
            stream = nil
            Task { try? await s.stopCapture() }
        }
    }

    private func area(_ display: SCDisplay) -> CGFloat {
        let r = display.frame.intersection(frame)
        return r.isNull ? 0 : r.width * r.height
    }

    // MARK: On `queue`

    func stream(_ stream: SCStream, didOutputSampleBuffer sample: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen, !ended, let buffer = sample.imageBuffer,
              let info = (CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]])?.first,
              (info[.status] as? Int).flatMap(SCFrameStatus.init(rawValue:)) == .complete else { return }
        let picture = CIImage(cvPixelBuffer: buffer)
        guard let image = ci.createCGImage(picture, from: picture.extent, format: .BGRA8, colorSpace: CGColorSpace(name: CGColorSpace.sRGB),
                                           deferred: false) else { return }
        onPicture(image)
    }
}

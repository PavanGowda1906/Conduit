import ConduitHelpers
import Foundation

// R-03: every FFI listener is an `FfiStream` of its event type. The Rust callback thread only
// yields; one main-actor task per subscription (`FfiSubscription`) handles events in order.
// These replace the per-file `Bridge` classes.

extension FfiStream: SessionListener where Event == SessionSnapshot {
    public func onSession(snapshot: SessionSnapshot) { yield(snapshot) }
}

extension FfiStream: UsbPresenceListener where Event == UsbPhonePresence {
    public func onUsbPresence(presence: UsbPhonePresence) { yield(presence) }
}

extension FfiStream: NewUsbPhoneListener where Event == NewUsbPhone {
    public func onNewUsbPhone(phone: NewUsbPhone) { yield(phone) }
}

extension FfiStream: UsbCableListener where Event == UsbCableInfo {
    public func onUsbCable(cable: UsbCableInfo) { yield(cable) }
}

extension UsbCableState {
    init(_ c: UsbCableInfo) {
        switch (c.owner, c.serial) {
        case (.absent, _): self = .absent
        case (.several, _): self = .several
        case (.mine, let s?): self = .mine(s)
        case (.unproven, let s?): self = .unproven(s)
        case (.other, let s?): self = .other(s)
        case (.refused, let s?): self = .refused(s)
        default: self = .unknown
        }
    }
}

extension UsbPhonePolicy {
    init(_ r: PhoneRoster.UsbRule) {
        self.init(known: r.known, foreign: r.foreign, strict: r.strict)
    }
}

extension FfiStream: ClipboardListener where Event == ClipboardPushEvent {
    public func onClipboard(event: ClipboardPushEvent) { yield(event) }
}

extension FfiStream: CameraOrientationListener where Event == CameraOrientationUpdate {
    public func onOrientation(update: CameraOrientationUpdate) { yield(update) }
}

extension FfiStream: TelemetryListener where Event == TelemetryUpdate {
    public func onUpdate(update: TelemetryUpdate) { yield(update) }
}

extension FfiStream: ShareListener where Event == ShareUpdate {
    public func onShare(update: ShareUpdate) { yield(update) }
}

extension FfiStream: ScreenshotListener where Event == ScreenshotUpdate {
    public func onScreenshot(update: ScreenshotUpdate) { yield(update) }
}

extension FfiStream: NotificationListener where Event == NotificationEvent {
    public func onEvent(event: NotificationEvent) { yield(event) }
}

extension FfiStream: AdbBridgeListener where Event == AdbBridgeInfo {
    public func onAdbBridge(info: AdbBridgeInfo) { yield(info) }
}

/// Video is the one listener with two callbacks: encoded frames go straight to the decoder's
/// own queue (dropping one would corrupt pictures until the next keyframe), stream state goes
/// through the ordered main-actor stream.
final class VideoFrameSink: VideoFrameListener {
    private let decoder: VideoToolboxDecoder
    private let states: FfiStream<WirelessStreamState>
    private let stats: StreamStatsRecorder?

    init(decoder: VideoToolboxDecoder, states: FfiStream<WirelessStreamState>, stats: StreamStatsRecorder? = nil) {
        self.decoder = decoder
        self.states = states
        self.stats = stats
    }

    func onVideoFrame(frame: VideoFrame) {
        if !frame.isEndOfStream, !(frame.isConfig && !frame.isKeyframe) {
            stats?.record(ptsUs: frame.ptsUs, bytes: frame.data.count)
        }
        decoder.enqueue(frame)
    }
    func onStreamState(state: WirelessStreamState) { states.yield(state) }
}

/// Thread-safe `StreamStats` for the Rust video callback thread (arrival = when the frame
/// leaves the Rust queue) and the main actor (summaries). Numbers only.
final class StreamStatsRecorder: @unchecked Sendable {
    private let lock = NSLock()
    private var stats = StreamStats()

    func record(ptsUs: UInt64, bytes: Int) {
        let now = ProcessInfo.processInfo.systemUptime
        lock.lock()
        stats.record(arrival: now, ptsUs: ptsUs, bytes: bytes)
        lock.unlock()
    }

    func takeSummary() -> StreamStats.Summary? {
        let now = ProcessInfo.processInfo.systemUptime
        lock.lock()
        defer { lock.unlock() }
        return stats.takeSummary(now: now)
    }

    func reset() {
        lock.lock()
        stats.reset()
        lock.unlock()
    }

    func setPhoneClockOffset(us: Double) {
        lock.lock()
        stats.setPhoneClockOffset(us: us)
        lock.unlock()
    }
}

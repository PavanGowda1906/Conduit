import ConduitHelpers

// R-03: every FFI listener is an `FfiStream` of its event type. The Rust callback thread only
// yields; one main-actor task per subscription (`FfiSubscription`) handles events in order.
// These replace the per-file `Bridge` classes.

extension FfiStream: SessionListener where Event == SessionSnapshot {
    public func onSession(snapshot: SessionSnapshot) { yield(snapshot) }
}

extension FfiStream: UsbPresenceListener where Event == UsbPhonePresence {
    public func onUsbPresence(presence: UsbPhonePresence) { yield(presence) }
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

    init(decoder: VideoToolboxDecoder, states: FfiStream<WirelessStreamState>) {
        self.decoder = decoder
        self.states = states
    }

    func onVideoFrame(frame: VideoFrame) { decoder.enqueue(frame) }
    func onStreamState(state: WirelessStreamState) { states.yield(state) }
}

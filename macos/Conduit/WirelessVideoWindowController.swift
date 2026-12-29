import AppKit
import AVFoundation
import ConduitHelpers
import SwiftUI

/// PixelOS viewer for the wireless camera / mirror stream: an aspect-locked window hosting the
/// hardware video layer, with a compact floating toolbar. No nested blur views: the window
/// background is the palette surface and the toolbars are tonal capsules.
@MainActor
final class WirelessVideoWindowController: NSWindowController, NSWindowDelegate {
    let kind: WirelessStreamKind
    private unowned let controller: WirelessMediaController
    private let videoView = WirelessVideoView()
    private let model: WirelessViewerModel
    private var sizedToVideo = false
    private var controlsHideTask: Task<Void, Never>?
    /// Idle time before the floating control pill slides away.
    private static let controlsIdleNanos: UInt64 = 2_500_000_000

    init(controller: WirelessMediaController, kind: WirelessStreamKind) {
        self.controller = controller
        self.kind = kind
        self.model = WirelessViewerModel(kind: kind)
        let initial = kind == .camera ? NSSize(width: 405, height: 720) : NSSize(width: 360, height: 780)
        let window = NSWindow(
            contentRect: NSRect(origin: .zero, size: initial),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        window.title = kind == .camera ? "Conduit — Phone Camera" : "Conduit — Phone"
        window.titlebarAppearsTransparent = true
        window.isReleasedWhenClosed = false
        window.contentMinSize = NSSize(width: 240, height: 240)
        window.collectionBehavior = [.fullScreenPrimary]
        super.init(window: window)
        window.delegate = self
        buildContent(in: window)
        applyTheme()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    private func buildContent(in window: NSWindow) {
        let container = PointerTrackingView()
        container.wantsLayer = true
        container.onPointerActivity = { [weak self] in self?.pointerActivity() }
        container.onPointerExit = { [weak self] in self?.scheduleControlsHide(afterNanos: 600_000_000) }
        videoView.translatesAutoresizingMaskIntoConstraints = false
        container.addSubview(videoView)

        let overlay = WirelessViewerOverlay(model: model, controller: controller, theme: PixelThemeStore.shared)
        let top = NSHostingView(rootView: overlay.topPill)
        let bottom = NSHostingView(rootView: overlay.toolbar)
        top.sizingOptions = [.intrinsicContentSize]
        bottom.sizingOptions = [.intrinsicContentSize]
        for host in [top, bottom] as [NSView] {
            host.translatesAutoresizingMaskIntoConstraints = false
            container.addSubview(host)
        }
        NSLayoutConstraint.activate([
            videoView.leadingAnchor.constraint(equalTo: container.leadingAnchor),
            videoView.trailingAnchor.constraint(equalTo: container.trailingAnchor),
            videoView.topAnchor.constraint(equalTo: container.topAnchor),
            videoView.bottomAnchor.constraint(equalTo: container.bottomAnchor),
            top.centerXAnchor.constraint(equalTo: container.centerXAnchor),
            top.topAnchor.constraint(equalTo: container.topAnchor, constant: 34),
            top.widthAnchor.constraint(lessThanOrEqualTo: container.widthAnchor, constant: -24),
            bottom.centerXAnchor.constraint(equalTo: container.centerXAnchor),
            bottom.bottomAnchor.constraint(equalTo: container.bottomAnchor, constant: -14),
            bottom.widthAnchor.constraint(lessThanOrEqualTo: container.widthAnchor, constant: -16),
        ])
        window.contentView = container

        videoView.onInput = { [weak self] event in self?.controller.send(event) }
        videoView.onTouch = { [weak self] action, x, y in self?.controller.touch(action, x: x, y: y) }
        videoView.onWheel = { [weak self] x, y, dx, dy in self?.controller.wheel(x: x, y: y, dx: dx, dy: dy) }
        videoView.liveInput = { [weak self] in self?.controller.liveInput == true }
        videoView.onKey = { [weak self] action in self?.controller.type(action) ?? false }
        videoView.inputEnabled = kind == .mirror
    }

    func present() {
        PixelFonts.registerIfNeeded()
        refresh()
        placeBesideConduit()
        NSApp.activate(ignoringOtherApps: true)
        showWindow(nil)
        window?.makeKeyAndOrderFront(nil)
        scheduleControlsHide(afterNanos: Self.controlsIdleNanos)
    }

    /// In the middle of the screen Conduit's own window is on, which need not be the main one.
    private func placeBesideConduit() {
        guard let window else { return }
        window.center()
        guard let area = NSApp.windows.first(where: { $0 !== window && $0.isVisible && $0.canBecomeMain })?.screen?.visibleFrame else { return }
        let size = NSSize(width: min(window.frame.width, area.width), height: min(window.frame.height, area.height))
        window.setFrame(NSRect(x: area.midX - size.width / 2, y: area.midY - size.height / 2, width: size.width, height: size.height),
                        display: false)
    }

    func refresh() {
        model.update(from: controller)
        applyTheme()
    }

    func showEnded(_ message: String) {
        model.update(from: controller)
        model.endedMessage = message
        videoView.clear()
    }

    func display(_ picture: DecodedPicture) {
        if model.endedMessage != nil { model.endedMessage = nil }
        videoView.display(picture)
    }

    func geometryChanged(_ g: VideoGeometry) {
        videoView.geometry = g
        guard let window else { return }
        window.contentAspectRatio = NSSize(width: g.displayWidth, height: g.displayHeight)
        // Resize once per orientation so the window matches the picture without black bars.
        let frame = window.frame
        let currentContent = window.contentRect(forFrameRect: frame).size
        let targetHeight = sizedToVideo ? max(currentContent.width, currentContent.height) : min(780, (window.screen?.visibleFrame.height ?? 900) * 0.8)
        let height: CGFloat
        let width: CGFloat
        if g.aspect >= 1 {
            width = targetHeight
            height = targetHeight / g.aspect
        } else {
            height = targetHeight
            width = targetHeight * g.aspect
        }
        sizedToVideo = true
        var next = window.frameRect(forContentRect: NSRect(origin: .zero, size: NSSize(width: width, height: height)))
        next.origin = NSPoint(x: frame.midX - next.width / 2, y: frame.maxY - next.height)
        window.setFrame(next, display: true, animate: false)
    }

    private func applyTheme() {
        let theme = PixelThemeStore.shared
        window?.appearance = theme.nsAppearance
        window?.backgroundColor = theme.currentAppKitPalette.nsSurface
        videoView.layer?.backgroundColor = NSColor.black.cgColor
    }

    func windowWillClose(_ notification: Notification) {
        controlsHideTask?.cancel()
        controlsHideTask = nil
        videoView.clear()
        controller.viewerClosed()
    }

    // MARK: Auto-hiding control pill

    private func pointerActivity() {
        if !model.controlsVisible {
            withAnimation(PixelMotion.defaultSpatial) { model.controlsVisible = true }
        }
        scheduleControlsHide(afterNanos: Self.controlsIdleNanos)
    }

    /// One-shot hide after the pointer rests or leaves; never hides while hovering the pill.
    private func scheduleControlsHide(afterNanos nanos: UInt64) {
        controlsHideTask?.cancel()
        controlsHideTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: nanos)
            guard !Task.isCancelled, let self, !self.model.pointerOverControls else { return }
            withAnimation(PixelMotion.defaultSpatial) { self.model.controlsVisible = false }
        }
    }
}

/// Reports pointer movement anywhere in the viewer (even over the video layer) so the floating
/// control pill can reveal itself on hover and auto-hide when the pointer rests or leaves.
@MainActor
private final class PointerTrackingView: NSView {
    var onPointerActivity: (() -> Void)?
    var onPointerExit: (() -> Void)?
    private var trackingArea: NSTrackingArea?

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let trackingArea { removeTrackingArea(trackingArea) }
        let area = NSTrackingArea(
            rect: .zero,
            options: [.mouseEnteredAndExited, .mouseMoved, .activeAlways, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        trackingArea = area
    }

    override func mouseEntered(with event: NSEvent) { onPointerActivity?() }
    override func mouseMoved(with event: NSEvent) { onPointerActivity?() }
    override func mouseExited(with event: NSEvent) { onPointerExit?() }
}

// MARK: - Video layer view

/// Hosts the `AVSampleBufferDisplayLayer`, rotates it for upright display, and turns mouse input
/// into normalized phone gestures (click = tap, hold = long press, drag / scroll = swipe,
/// right click = Back).
@MainActor
final class WirelessVideoView: NSView {
    var onInput: ((WirelessInputEvent) -> Void)?
    /// Live pointer steps (normalized 0...1), for phones with live input.
    var onTouch: ((PhoneInputQueue.Action, Double, Double) -> Void)?
    /// A mapped key press; returns false when the Mac should handle the key itself.
    var onKey: ((PhoneKeys.Action) -> Bool)?
    /// Mouse-wheel steps: point, then content movement as a fraction of the screen.
    var onWheel: ((Double, Double, Double, Double) -> Void)?
    /// Whether the phone replays live input; read per event, so a fallback applies at once.
    var liveInput: () -> Bool = { false }
    var inputEnabled = false
    /// Where the live pointer is while the mouse button is held.
    private var livePointer: (x: Double, y: Double)?
    private var trackpadDrag = ScrollDragMapper()
    var geometry: VideoGeometry? { didSet { needsLayout = true } }

    private let displayLayer = AVSampleBufferDisplayLayer()
    private var downPoint: (x: Double, y: Double)?
    private var downTime = Date()
    private var scrollAccum = CGSize.zero
    private var scrollTask: Task<Void, Never>?

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.backgroundColor = NSColor.black.cgColor
        displayLayer.videoGravity = .resizeAspect
        layer?.addSublayer(displayLayer)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    override var acceptsFirstResponder: Bool { true }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func layout() {
        super.layout()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        let b = bounds
        let quarter = geometry?.isQuarterTurn == true
        displayLayer.bounds = CGRect(x: 0, y: 0, width: quarter ? b.height : b.width, height: quarter ? b.width : b.height)
        displayLayer.position = CGPoint(x: b.midX, y: b.midY)
        let degrees = Double(geometry?.rotation ?? 0)
        // AppKit layer space has a bottom-left origin, so a clockwise turn is a negative angle.
        displayLayer.setAffineTransform(CGAffineTransform(rotationAngle: -degrees * .pi / 180))
        CATransaction.commit()
    }

    func display(_ picture: DecodedPicture) {
        if #available(macOS 14.0, *) {
            let renderer = displayLayer.sampleBufferRenderer
            if renderer.status == .failed || renderer.requiresFlushToResumeDecoding { renderer.flush() }
            renderer.enqueue(picture.sample)
        } else {
            if displayLayer.status == .failed || displayLayer.requiresFlushToResumeDecoding { displayLayer.flush() }
            displayLayer.enqueue(picture.sample)
        }
    }

    func clear() {
        if #available(macOS 14.0, *) {
            displayLayer.sampleBufferRenderer.flush(removingDisplayedImage: true, completionHandler: nil)
        } else {
            displayLayer.flushAndRemoveImage()
        }
    }

    // MARK: Input

    private func normalized(_ event: NSEvent) -> (x: Double, y: Double)? {
        guard let geometry else { return nil }
        let p = convert(event.locationInWindow, from: nil)
        // VideoGeometry uses a top-left origin.
        return geometry.normalizedPoint(x: p.x, y: bounds.height - p.y, boundsWidth: bounds.width, boundsHeight: bounds.height)
    }

    // MARK: Keyboard (phones with live input; typing needs CAP_KEYBOARD)

    private func phoneKey(_ event: NSEvent) -> PhoneKeys.Action {
        let flags = event.modifierFlags
        return PhoneKeys.map(
            keyCode: event.keyCode,
            characters: event.characters,
            charactersIgnoringModifiers: event.charactersIgnoringModifiers,
            command: flags.contains(.command),
            shift: flags.contains(.shift),
            option: flags.contains(.option),
            control: flags.contains(.control)
        )
    }

    override func keyDown(with event: NSEvent) {
        guard inputEnabled, liveInput() else { return super.keyDown(with: event) }
        // Swallowed even when the phone cannot take it, so typing never beeps.
        _ = onKey?(phoneKey(event))
    }

    /// Cmd shortcuts reach views here before the menu bar: only the ones the phone takes are
    /// kept (Cmd+A/C/X/V/Z, Cmd+arrows); Cmd+W, Cmd+Q and the rest stay the Mac's.
    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        guard inputEnabled, liveInput(), window?.firstResponder === self, event.type == .keyDown else {
            return super.performKeyEquivalent(with: event)
        }
        let action = phoneKey(event)
        if action != .ignore, onKey?(action) == true { return true }
        return super.performKeyEquivalent(with: event)
    }

    /// Like `normalized`, but pulled onto the picture's edge when the pointer left it.
    private func clampedNormalized(_ event: NSEvent) -> (x: Double, y: Double)? {
        guard let geometry else { return nil }
        let p = convert(event.locationInWindow, from: nil)
        return geometry.clampedNormalizedPoint(
            x: p.x, y: bounds.height - p.y, boundsWidth: bounds.width, boundsHeight: bounds.height
        )
    }

    override func mouseDown(with event: NSEvent) {
        guard inputEnabled else { return }
        if liveInput() {
            guard let p = normalized(event) else { return }
            liftTrackpadDrag()
            livePointer = p
            onTouch?(.down, p.x, p.y)
            return
        }
        downPoint = normalized(event)
        downTime = Date()
    }

    override func mouseDragged(with event: NSEvent) {
        guard inputEnabled, livePointer != nil, let p = clampedNormalized(event) else { return }
        livePointer = p
        onTouch?(.move, p.x, p.y)
    }

    override func mouseUp(with event: NSEvent) {
        if let held = livePointer {
            livePointer = nil
            let p = clampedNormalized(event) ?? held
            onTouch?(.up, p.x, p.y)
            return
        }
        guard inputEnabled, let start = downPoint else { return }
        downPoint = nil
        let end = normalized(event) ?? start
        let held = Date().timeIntervalSince(downTime)
        let dist = hypot(end.x - start.x, end.y - start.y)
        let ms = UInt16(clamping: Int(held * 1000))
        if dist < 0.01 {
            let kind: WirelessInputKind = held >= 0.5 ? .longPress : .tap
            emit(kind, start, start, kind == .tap ? 40 : max(ms, 600))
        } else {
            emit(.swipe, start, end, min(max(ms, 80), 1500))
        }
    }

    override func rightMouseUp(with event: NSEvent) {
        guard inputEnabled else { return }
        emit(.back, (0, 0), (0, 0), 0)
    }

    override func scrollWheel(with event: NSEvent) {
        guard inputEnabled else { return }
        if liveInput() {
            liveScroll(event)
            return
        }
        guard normalized(event) != nil else { return }
        scrollAccum.width += event.scrollingDeltaX
        scrollAccum.height += event.scrollingDeltaY
        scrollTask?.cancel()
        let origin = normalized(event)
        scrollTask = Task { [weak self] in
            // Batch a trackpad scroll into one swipe once it pauses.
            try? await Task.sleep(nanoseconds: 120_000_000)
            guard !Task.isCancelled, let self, let origin else { return }
            // Natural scrolling: content follows the fingers, like a swipe on the phone.
            let dx = Double(self.scrollAccum.width) / max(Double(self.bounds.width), 1)
            let dy = Double(self.scrollAccum.height) / max(Double(self.bounds.height), 1)
            self.scrollAccum = .zero
            let end = (min(max(origin.x + dx, 0), 1), min(max(origin.y + dy, 0), 1))
            if hypot(end.0 - origin.x, end.1 - origin.y) > 0.01 {
                self.emit(.swipe, origin, end, 250)
            }
        }
    }

    /// Trackpad scrolls become a touch drag on the phone (it flings on its own when the fingers
    /// lift, so the Mac's momentum events are ignored); a mouse wheel becomes wheel steps.
    private func liveScroll(_ event: NSEvent) {
        guard livePointer == nil, let geometry else { return }
        if !event.momentumPhase.isEmpty { return }
        let delta = geometry.normalizedDelta(
            dx: Double(event.scrollingDeltaX), dy: Double(event.scrollingDeltaY),
            boundsWidth: bounds.width, boundsHeight: bounds.height
        )
        if event.phase.isEmpty {
            // A classic wheel: line steps, about 4% of the screen per line.
            guard let p = normalized(event) else { return }
            let lines = event.hasPreciseScrollingDeltas ? nil : (Double(event.scrollingDeltaX), Double(event.scrollingDeltaY))
            let step = lines.map { (dx: $0.0 * 0.04, dy: $0.1 * 0.04) } ?? delta ?? (0, 0)
            guard step.dx != 0 || step.dy != 0 else { return }
            onWheel?(p.x, p.y, min(max(step.dx, -0.5), 0.5), min(max(step.dy, -0.5), 0.5))
            return
        }
        var outputs: [ScrollDragMapper.Output] = []
        if event.phase.contains(.began), let p = normalized(event) {
            outputs += trackpadDrag.began(x: p.x, y: p.y)
        }
        if event.phase.contains(.changed), let d = delta {
            outputs += trackpadDrag.changed(dx: d.dx, dy: d.dy)
        }
        if event.phase.contains(.ended) || event.phase.contains(.cancelled) {
            outputs += trackpadDrag.ended()
        }
        for o in outputs {
            switch o {
            case .down(let x, let y): onTouch?(.down, x, y)
            case .move(let x, let y): onTouch?(.move, x, y)
            case .up(let x, let y): onTouch?(.up, x, y)
            }
        }
    }

    private func liftTrackpadDrag() {
        for case .up(let x, let y) in trackpadDrag.ended() { onTouch?(.up, x, y) }
    }

    private func emit(_ kind: WirelessInputKind, _ a: (x: Double, y: Double), _ b: (x: Double, y: Double), _ ms: UInt16) {
        onInput?(WirelessInputEvent(kind: kind, x0: Float(a.x), y0: Float(a.y), x1: Float(b.x), y1: Float(b.y), durationMs: ms))
    }
}

// MARK: - SwiftUI overlay

@MainActor
final class WirelessViewerModel: ObservableObject {
    let kind: WirelessStreamKind
    @Published var phase: WirelessMediaController.Phase = .starting
    @Published var statusLine: String?
    @Published var endedMessage: String?
    @Published var inputAvailable = false
    @Published var torchAvailable = false
    @Published var maxZoom: Double = 1
    @Published var lens: WirelessLens = .back
    @Published var resolution: String?
    @Published var fps = 0
    /// Floating control pill visibility (auto-hides when the pointer rests or leaves).
    @Published var controlsVisible = true
    @Published var pointerOverControls = false

    init(kind: WirelessStreamKind) {
        self.kind = kind
    }

    func update(from c: WirelessMediaController) {
        // A new stream (Retry, or started again) replaces the old ending even before its first
        // picture: a locked phone sends none, and its "unlock" hint must not hide behind it.
        if c.phase != .idle { endedMessage = nil }
        phase = c.phase
        statusLine = c.statusLine
        inputAvailable = c.inputAvailable
        torchAvailable = c.torchAvailable
        maxZoom = c.maxZoom
        lens = c.lens
        fps = c.framesPerSecond
        resolution = c.videoGeometry.map { "\(Int($0.displayWidth))×\(Int($0.displayHeight))" }
    }
}

@MainActor
struct WirelessViewerOverlay {
    let model: WirelessViewerModel
    let controller: WirelessMediaController
    let theme: PixelThemeStore

    var topPill: some View { Themed(theme: theme) { WirelessStatusPill(model: model, controller: controller) } }
    var toolbar: some View { Themed(theme: theme) { WirelessToolbar(model: model, controller: controller) } }
}

private struct Themed<Content: View>: View {
    @ObservedObject var theme: PixelThemeStore
    @Environment(\.colorScheme) private var colorScheme
    @ViewBuilder var content: () -> Content

    var body: some View {
        content().environment(\.pixelPalette, theme.palette(forSystemColorScheme: colorScheme))
    }
}

private struct WirelessStatusPill: View {
    @ObservedObject var model: WirelessViewerModel
    @ObservedObject var controller: WirelessMediaController
    @Environment(\.pixelPalette) private var palette

    var body: some View {
        VStack(spacing: 8) {
            if let ended = model.endedMessage ?? (controller.phase == .idle ? controller.statusLine : nil) {
                pill(icon: "error", text: ended, error: true)
                HStack(spacing: 8) {
                    PixelPillButton("Retry", icon: "refresh", role: .primary, height: 32) {
                        if model.kind == .camera { controller.startCamera() } else { controller.startMirror() }
                    }
                }
            } else {
                switch controller.phase {
                case .starting, .awaitingConsent:
                    pill(icon: controller.phase == .awaitingConsent ? "smartphone" : "hourglass_empty",
                         text: controller.statusLine ?? "Connecting…", error: false)
                case .streaming:
                    // Stays put: the picture is black until the phone is unlocked, and Android
                    // hides the PIN pad from capture too, so it cannot be unlocked from here.
                    if model.kind == .mirror && controller.phoneLocked {
                        pill(icon: "lock", text: "Your phone is locked. Unlock it on the phone to see its screen here.",
                             error: false)
                    }
                    // Fades with the toolbar when the pointer rests, so it never sits on the phone's
                    // screen; hovering brings both back. Errors above stay put.
                    VStack(spacing: 8) {
                        pill(icon: "lock", text: streamingLine, error: false)
                        if model.kind == .mirror && !controller.inputAvailable {
                            pill(icon: "visibility",
                                 text: "You can only watch. Allow Control from the computer on the phone, then tap",
                                 error: false)
                        }
                        if let s = controller.statusLine { pill(icon: "info", text: s, error: false) }
                    }
                    .opacity(model.controlsVisible ? 1 : 0)
                    .allowsHitTesting(false)
                    .animation(PixelMotion.defaultSpatial, value: model.controlsVisible)
                case .idle:
                    EmptyView()
                }
            }
        }
        .fixedSize(horizontal: false, vertical: true)
        .padding(4)
    }

    private var streamingLine: String {
        var parts = ["Encrypted H.264"]
        if let g = controller.videoGeometry { parts.append("\(Int(g.displayWidth))×\(Int(g.displayHeight))") }
        if controller.framesPerSecond > 0 { parts.append("\(controller.framesPerSecond) fps") }
        return parts.joined(separator: " · ")
    }

    private func pill(icon: String, text: String, error: Bool) -> some View {
        HStack(spacing: 6) {
            PixelIcon(icon, size: 14, isFilled: true)
            Text(text)
                .font(PixelTypography.labelMedium)
                .lineLimit(2)
                .multilineTextAlignment(.center)
        }
        .foregroundStyle(error ? palette.onErrorContainer : palette.onSurface)
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .background((error ? palette.errorContainer : palette.surfaceContainerHigh).opacity(0.94), in: Capsule())
    }
}

private struct WirelessToolbar: View {
    @ObservedObject var model: WirelessViewerModel
    @ObservedObject var controller: WirelessMediaController
    @Environment(\.pixelPalette) private var palette

    var body: some View {
        Group {
            if controller.phase == .streaming {
                HStack(spacing: 8) {
                    if model.kind == .camera { cameraControls } else { mirrorControls }
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 8)
                .background(palette.surfaceContainerHigh.opacity(0.94), in: Capsule())
                .overlay(Capsule().strokeBorder(palette.outlineVariant.opacity(0.28), lineWidth: 1))
                .onHover { model.pointerOverControls = $0 }
            }
        }
        .padding(4)
        .opacity(model.controlsVisible ? 1 : 0)
        .offset(y: model.controlsVisible || PixelMotion.reduceMotion ? 0 : 14)
        .scaleEffect(model.controlsVisible || PixelMotion.reduceMotion ? 1 : 0.96, anchor: .bottom)
        .allowsHitTesting(model.controlsVisible)
        .animation(PixelMotion.defaultSpatial, value: model.controlsVisible)
    }

    @ViewBuilder
    private var cameraControls: some View {
        if controller.hasBothLenses() {
            iconButton(controller.lens == .back ? "camera_front" : "camera_rear",
                       help: controller.lens == .back ? "Switch to front camera" : "Switch to back camera") {
                controller.flipLens()
            }
        }
        Menu {
            ForEach(WirelessMediaController.Orientation.allCases, id: \.self) { o in
                Button(o.label) { controller.orientation = o }
            }
        } label: {
            Text(controller.orientation.label)
                .font(PixelTypography.labelMedium)
                .foregroundStyle(palette.onSurface)
        }
        .menuStyle(.borderlessButton)
        .fixedSize()
        .help("Orientation")
        if controller.maxZoom > 1.01 {
            PixelSlider("Zoom", value: Binding(get: { controller.zoom }, set: { controller.zoom = $0 }), in: 1...controller.maxZoom)
                .frame(width: 110, height: 24)
                .help("Zoom \(String(format: "%.1f×", controller.zoom))")
        }
        iconButton(controller.torch ? "flashlight_on" : "flashlight_off", help: "Torch", active: controller.torch) {
            controller.torch.toggle()
        }
        .disabled(!controller.torchAvailable || controller.lens == .front)
        iconButton("photo_camera", help: "Snapshot to clipboard and Downloads/Conduit") {
            controller.snapshot()
        }
    }

    @ViewBuilder
    private var mirrorControls: some View {
        iconButton("arrow_back", help: "Back") { controller.sendNavigation(.back) }
        iconButton("radio_button_unchecked", help: "Home") { controller.sendNavigation(.home) }
        iconButton("crop_square", help: "Recents") { controller.sendNavigation(.recents) }
    }

    private func iconButton(_ icon: String, help: String, active: Bool = false, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            PixelIcon(icon, size: 18, isFilled: active)
                .foregroundStyle(active ? palette.strong.text : palette.onSurface)
                .frame(width: 34, height: 34)
                .background(active ? palette.strong.color : palette.surfaceContainerLow, in: Circle())
        }
        .buttonStyle(PixelTactileButtonStyle())
        .help(help)
        .accessibilityLabel(help)
        // Never disabled for a view-only mirror: a press is how the Mac learns that Conduit Input
        // was turned on after the stream started (`WirelessMediaController.send`).
    }
}

import AppKit
import SwiftUI

/// Hosting view for PC Mode panels: takes the first click in a panel that is not key (the taskbar
/// never is) and reports content size changes so a popover can refit.
final class PcModeHostingView<Content: View>: NSHostingView<Content> {
    var onIntrinsicSizeChange: (() -> Void)?

    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func invalidateIntrinsicContentSize() {
        super.invalidateIntrinsicContentSize()
        onIntrinsicSizeChange?()
    }
}

/// The 48 pt PC Mode taskbar: a borderless, non-activating panel docked in the strip
/// `DesktopDisplayPlanner` keeps free under the PC Mode window. Clicking it never activates
/// Conduit or takes keyboard focus from scrcpy. Its content view is the panel's only
/// NSVisualEffectView; the SwiftUI bar inside draws flat fills.
final class TaskbarPanel: NSPanel {
    init<Content: View>(rootView: Content) {
        super.init(contentRect: NSRect(x: 0, y: 0, width: 960, height: PcModeStyle.taskbarHeight),
                   styleMask: [.nonactivatingPanel, .borderless], backing: .buffered, defer: false)
        isFloatingPanel = true
        level = .floating
        collectionBehavior = [.fullScreenAuxiliary, .ignoresCycle]
        hidesOnDeactivate = false
        isMovable = false
        isReleasedWhenClosed = false
        isOpaque = false
        backgroundColor = .clear
        hasShadow = false
        animationBehavior = .none
        appearance = NSAppearance(named: .darkAqua)

        let effect = NSVisualEffectView()
        effect.material = .hudWindow
        effect.blendingMode = .behindWindow
        effect.state = .active
        contentView = effect

        let host = PcModeHostingView(rootView: rootView)
        host.sizingOptions = []
        host.translatesAutoresizingMaskIntoConstraints = false
        effect.addSubview(host)
        NSLayoutConstraint.activate([
            host.leadingAnchor.constraint(equalTo: effect.leadingAnchor),
            host.trailingAnchor.constraint(equalTo: effect.trailingAnchor),
            host.topAnchor.constraint(equalTo: effect.topAnchor),
            host.bottomAnchor.constraint(equalTo: effect.bottomAnchor),
        ])
    }

    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }
}

/// A floating PC Mode popover (Overview, App Drawer, notifications, Quick Settings) shown above
/// the taskbar. Non-activating, but it can become key so a search field can take typing while
/// scrcpy stays the active app. Dismisses on Esc and on any click outside it. Its content view is
/// one NSVisualEffectView masked to a rounded rect; the SwiftUI content draws flat fills.
final class TaskbarPopoverPanel: NSPanel {
    /// Called after the panel has left the screen.
    var onDismiss: (() -> Void)?
    /// Make the panel key when it is shown (needed for Esc and for typing).
    var becomesKeyOnShow = true
    /// Set when a dismissal starts. A click on the taskbar button that toggles this popover
    /// dismisses it on mouse-down; the button's action then sees this and does not reopen it.
    private(set) var lastDismissStart: Date?
    private(set) var isDismissing = false

    private let host: PcModeHostingView<AnyView>
    private var monitors: [Any] = []
    private var refitScheduled = false

    init<Content: View>(rootView: Content, width: CGFloat = 320, cornerRadius: CGFloat = PcModeStyle.radiusXL) {
        host = PcModeHostingView(rootView: AnyView(rootView))
        super.init(contentRect: NSRect(x: 0, y: 0, width: width, height: 200),
                   styleMask: [.nonactivatingPanel, .borderless], backing: .buffered, defer: false)
        isFloatingPanel = true
        level = NSWindow.Level(rawValue: NSWindow.Level.floating.rawValue + 1)
        collectionBehavior = [.fullScreenAuxiliary, .ignoresCycle]
        hidesOnDeactivate = false
        becomesKeyOnlyIfNeeded = false
        isMovable = false
        isReleasedWhenClosed = false
        isOpaque = false
        backgroundColor = .clear
        hasShadow = true
        animationBehavior = .none
        appearance = NSAppearance(named: .darkAqua)

        let effect = NSVisualEffectView()
        effect.material = .hudWindow
        effect.blendingMode = .behindWindow
        effect.state = .active
        effect.maskImage = Self.roundedMask(radius: cornerRadius)
        contentView = effect

        // The panel follows the content's ideal size (see fitToContent), never the other way round.
        host.sizingOptions = [.intrinsicContentSize]
        for axis in [NSLayoutConstraint.Orientation.horizontal, .vertical] {
            host.setContentHuggingPriority(.defaultLow, for: axis)
            host.setContentCompressionResistancePriority(.defaultLow, for: axis)
        }
        host.translatesAutoresizingMaskIntoConstraints = false
        effect.addSubview(host)
        NSLayoutConstraint.activate([
            host.leadingAnchor.constraint(equalTo: effect.leadingAnchor),
            host.trailingAnchor.constraint(equalTo: effect.trailingAnchor),
            host.topAnchor.constraint(equalTo: effect.topAnchor),
            host.bottomAnchor.constraint(equalTo: effect.bottomAnchor),
        ])
        host.onIntrinsicSizeChange = { [weak self] in self?.scheduleRefit() }
    }

    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }

    /// Opening this popover again while it is closing (or right after the click that closed it)
    /// should not reopen it.
    var wasJustDismissed: Bool {
        isDismissing || (lastDismissStart.map { Date().timeIntervalSince($0) < 0.35 } ?? false)
    }

    /// Shows the panel centred over `anchorX` (screen x), `PcModeStyle.popoverGap` above `strip`,
    /// clamped to the visible frame of the strip's screen.
    func show(anchorX: CGFloat, above strip: CGRect) {
        fitToContent()
        place(x: anchorX - frame.width / 2, above: strip)
    }

    /// Shows the panel with its right edge at `trailingEdge` (screen x), `PcModeStyle.popoverGap`
    /// above `strip` (Quick Settings, 16 pt from the taskbar's right end).
    func show(trailingEdge: CGFloat, above strip: CGRect) {
        fitToContent()
        place(x: trailingEdge - frame.width, above: strip)
    }

    private func place(x proposedX: CGFloat, above strip: CGRect) {
        let size = frame.size
        let screen = NSScreen.screens.first { $0.frame.intersects(strip) } ?? NSScreen.main
        let visible = screen?.visibleFrame ?? strip
        let margin: CGFloat = 8
        let x = max(visible.minX + margin, min(proposedX, visible.maxX - size.width - margin))
        var y = strip.maxY + PcModeStyle.popoverGap
        y = max(visible.minY, min(y, visible.maxY - size.height))
        setFrameOrigin(NSPoint(x: x.rounded(), y: y.rounded()))
        presentPanel()
    }

    /// Shows the panel at `size`, centred in `area` (the App Drawer over the PC Mode window) and
    /// clamped to the visible frame of the area's screen. The content is expected to have the same
    /// ideal size, so a later refit keeps the frame.
    func show(size: CGSize, centeredIn area: CGRect) {
        let screen = NSScreen.screens.first { $0.frame.intersects(area) } ?? NSScreen.main
        let visible = screen?.visibleFrame ?? area
        let margin: CGFloat = 8
        var x = area.midX - size.width / 2
        x = max(visible.minX + margin, min(x, visible.maxX - size.width - margin))
        var y = area.midY - size.height / 2
        y = max(visible.minY, min(y, visible.maxY - size.height))
        let target = NSRect(x: x.rounded(), y: y.rounded(), width: size.width.rounded(), height: size.height.rounded())
        if target != frame {
            setFrame(target, display: true)
            invalidateShadow()
        }
        presentPanel()
    }

    private func presentPanel() {
        let appearing = !isVisible || isDismissing
        isDismissing = false
        installMonitors()
        orderFrontRegardless()
        if becomesKeyOnShow { makeKey() }
        if appearing {
            PixelPanelMotion.springIn(self, offset: CGVector(dx: 0, dy: -10), scale: 0.97)
        }
    }

    /// Springs out, orders out, then calls `onDismiss`.
    func dismiss(animated: Bool = true) {
        guard isVisible, !isDismissing else { return }
        isDismissing = true
        lastDismissStart = Date()
        removeMonitors()
        let finish = { [weak self] in
            guard let self, self.isDismissing else { return }
            self.isDismissing = false
            self.orderOut(nil)
            self.onDismiss?()
        }
        if animated {
            PixelPanelMotion.springOut(self, offset: CGVector(dx: 0, dy: -8), scale: 0.97) { finish() }
        } else {
            finish()
        }
    }

    override func cancelOperation(_ sender: Any?) {
        dismiss()
    }

    override func keyDown(with event: NSEvent) {
        if event.keyCode == 53 {
            dismiss()
        } else {
            super.keyDown(with: event)
        }
    }

    /// Resizes to the content's ideal size, keeping the bottom edge (next to the taskbar) in place.
    func fitToContent() {
        let ideal = host.intrinsicContentSize
        guard ideal.width > 0, ideal.height > 0, ideal.width != NSView.noIntrinsicMetric,
              ideal.height != NSView.noIntrinsicMetric else { return }
        let size = NSSize(width: ceil(ideal.width), height: ceil(ideal.height))
        guard size != frame.size else { return }
        var f = frame
        f.origin.x += (f.width - size.width) / 2
        f.size = size
        if let visible = screen?.visibleFrame, f.maxY > visible.maxY { f.origin.y = max(visible.minY, visible.maxY - f.height) }
        setFrame(f, display: true)
        invalidateShadow()
    }

    private func scheduleRefit() {
        guard !refitScheduled else { return }
        refitScheduled = true
        Task { @MainActor [weak self] in
            guard let self else { return }
            self.refitScheduled = false
            if self.isVisible { self.fitToContent() }
        }
    }

    // MARK: Outside clicks and Esc

    private func installMonitors() {
        guard monitors.isEmpty else { return }
        let mouse: NSEvent.EventTypeMask = [.leftMouseDown, .rightMouseDown, .otherMouseDown]
        // Clicks in other Conduit windows, including the taskbar.
        if let local = NSEvent.addLocalMonitorForEvents(matching: mouse, handler: { [weak self] event in
            let outside = event.window
            MainActor.assumeIsolated {
                if let self, outside !== self { self.dismiss() }
            }
            return event
        }) {
            monitors.append(local)
        }
        // Esc while a search field inside has focus (the field editor would swallow it).
        if let keys = NSEvent.addLocalMonitorForEvents(matching: .keyDown, handler: { [weak self] event in
            guard event.keyCode == 53 else { return event }
            let handled = MainActor.assumeIsolated { () -> Bool in
                guard let self, self.isKeyWindow else { return false }
                self.dismiss()
                return true
            }
            return handled ? nil : event
        }) {
            monitors.append(keys)
        }
        // Clicks in other apps (scrcpy, the Finder, ...). Mouse monitors need no permission.
        if let global = NSEvent.addGlobalMonitorForEvents(matching: mouse, handler: { [weak self] _ in
            MainActor.assumeIsolated { self?.dismiss() }
        }) {
            monitors.append(global)
        }
    }

    private func removeMonitors() {
        monitors.forEach { NSEvent.removeMonitor($0) }
        monitors.removeAll()
    }

    private static func roundedMask(radius: CGFloat) -> NSImage {
        let edge = 2 * radius + 1
        let image = NSImage(size: NSSize(width: edge, height: edge), flipped: false) { rect in
            NSColor.black.setFill()
            NSBezierPath(roundedRect: rect, xRadius: radius, yRadius: radius).fill()
            return true
        }
        image.capInsets = NSEdgeInsets(top: radius, left: radius, bottom: radius, right: radius)
        image.resizingMode = .stretch
        return image
    }
}

/// A short message floating just above the taskbar (a failed taskbar or window action). It never
/// takes clicks, focus or key status, so scrcpy keeps the keyboard. One NSVisualEffectView, masked
/// to a capsule; the SwiftUI content draws flat fills.
final class TaskbarToastPanel: NSPanel {
    private let host: PcModeHostingView<AnyView>
    private var hideTask: Task<Void, Never>?

    init<Content: View>(rootView: Content) {
        host = PcModeHostingView(rootView: AnyView(rootView))
        super.init(contentRect: NSRect(x: 0, y: 0, width: 360, height: 40),
                   styleMask: [.nonactivatingPanel, .borderless], backing: .buffered, defer: false)
        isFloatingPanel = true
        level = NSWindow.Level(rawValue: NSWindow.Level.floating.rawValue + 2)
        collectionBehavior = [.fullScreenAuxiliary, .ignoresCycle, .transient]
        hidesOnDeactivate = false
        ignoresMouseEvents = true
        isMovable = false
        isReleasedWhenClosed = false
        isOpaque = false
        backgroundColor = .clear
        hasShadow = true
        animationBehavior = .none
        appearance = NSAppearance(named: .darkAqua)

        let effect = NSVisualEffectView()
        effect.material = .hudWindow
        effect.blendingMode = .behindWindow
        effect.state = .active
        effect.maskImage = Self.capsuleMask(height: 40)
        contentView = effect
        host.sizingOptions = [.intrinsicContentSize]
        host.translatesAutoresizingMaskIntoConstraints = false
        effect.addSubview(host)
        NSLayoutConstraint.activate([
            host.leadingAnchor.constraint(equalTo: effect.leadingAnchor),
            host.trailingAnchor.constraint(equalTo: effect.trailingAnchor),
            host.topAnchor.constraint(equalTo: effect.topAnchor),
            host.bottomAnchor.constraint(equalTo: effect.bottomAnchor),
        ])
    }

    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }

    /// Shows the toast centred over `centerX`, `PcModeStyle.popoverGap` above `strip`, for
    /// `duration` seconds. Showing it again restarts the timer.
    func show(centerX: CGFloat, above strip: CGRect, duration: TimeInterval) {
        let ideal = host.intrinsicContentSize
        let size = NSSize(width: ceil(max(ideal.width, 120)), height: ceil(max(ideal.height, 40)))
        let screen = NSScreen.screens.first { $0.frame.intersects(strip) } ?? NSScreen.main
        let visible = screen?.visibleFrame ?? strip
        let x = max(visible.minX + 8, min(centerX - size.width / 2, visible.maxX - size.width - 8))
        let y = min(strip.maxY + PcModeStyle.popoverGap, visible.maxY - size.height)
        let appearing = !isVisible
        setFrame(NSRect(x: x.rounded(), y: y.rounded(), width: size.width, height: size.height), display: true)
        invalidateShadow()
        orderFrontRegardless()
        if appearing { PixelPanelMotion.springIn(self, offset: CGVector(dx: 0, dy: -8), scale: 0.97) }
        hideTask?.cancel()
        hideTask = Task { @MainActor [weak self] in
            try? await Task.sleep(for: .seconds(duration))
            guard !Task.isCancelled else { return }
            self?.hide()
        }
    }

    func hide(animated: Bool = true) {
        hideTask?.cancel()
        hideTask = nil
        guard isVisible else { return }
        if animated {
            PixelPanelMotion.springOut(self, offset: CGVector(dx: 0, dy: -6), scale: 0.97) { [weak self] in
                self?.orderOut(nil)
            }
        } else {
            orderOut(nil)
        }
    }

    private static func capsuleMask(height: CGFloat) -> NSImage {
        let radius = height / 2
        let edge = 2 * radius + 1
        let image = NSImage(size: NSSize(width: edge, height: edge), flipped: false) { rect in
            NSColor.black.setFill()
            NSBezierPath(roundedRect: rect, xRadius: radius, yRadius: radius).fill()
            return true
        }
        image.capInsets = NSEdgeInsets(top: radius, left: radius, bottom: radius, right: radius)
        image.resizingMode = .stretch
        return image
    }
}

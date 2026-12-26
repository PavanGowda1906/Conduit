import AppKit
import ConduitHelpers

/// The shell every Conduit toast and preview panel shares (R-39): a non-activating, borderless
/// floating panel with exactly one window-level `NSVisualEffectView` (rule 9), masked to a rounded
/// rect, that pauses its auto-dismiss while hovered and hides itself on `dismiss()`. In the Liquid
/// Glass look the system's glass takes the blur's place (`PanelSurface`).
///
/// `dismiss()` always orders the panel out first and only then tells the owner (`onDidDismiss`),
/// so a toast whose owner has already moved on (an orphan) still closes (F-26). Subclasses build
/// their content inside `content` and say when the timer must hold (`canAutoDismiss`).
@MainActor
class ConduitToastPanel: NSPanel {
    /// Lies on the panel's blur or glass; everything the panel shows goes inside it.
    let content: PanelHoverView
    /// The panel hid itself (close button, auto-dismiss). The owner drops its reference here.
    var onDidDismiss: (() -> Void)?
    /// Seconds before the auto-dismiss resumes after the pointer leaves.
    var resumeAfterHover: Double = 3

    private var dismissTask: Task<Void, Never>?
    private(set) var hovering = false
    private var lifetime = ToastLifetime()
    private let surface: PanelSurface

    init(contentRect: NSRect, cornerRadius: CGFloat = 28) {
        let content = PanelHoverView()
        self.content = content
        surface = PanelSurface(content: content, cornerRadius: cornerRadius,
                               mask: PanelMask.roundedRect(radius: cornerRadius))
        super.init(contentRect: contentRect, styleMask: [.nonactivatingPanel, .borderless],
                   backing: .buffered, defer: false)
        isFloatingPanel = true
        level = .statusBar
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
        hidesOnDeactivate = false
        becomesKeyOnlyIfNeeded = true
        isReleasedWhenClosed = false
        isOpaque = false
        backgroundColor = .clear
        hasShadow = true
        animationBehavior = .none

        content.onHover = { [weak self] inside in self?.hoverChanged(inside) }
        surface.attach(to: self)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    override var canBecomeMain: Bool { false }

    /// The colour over the panel's surface; `pixel` is its opacity in the Pixel look.
    func tint(_ palette: PixelPalette, pixel: CGFloat) -> CGColor {
        let opacity = LookStore.shared.panelGlass.map { CGFloat($0.recipe.floating) } ?? pixel
        return palette.nsSurfaceContainerHigh.withAlphaComponent(opacity).cgColor
    }

    // MARK: Auto-dismiss

    /// False while the panel must stay (busy, a reply being typed). Subclasses override.
    var canAutoDismiss: Bool { true }

    func stopTimer() {
        dismissTask?.cancel()
        dismissTask = nil
    }

    /// (Re)starts the auto-dismiss countdown unless hovered or held.
    func restartTimer(seconds: Double) {
        stopTimer()
        guard ToastLifetime.timerMayRun(hovering: hovering, held: !canAutoDismiss) else { return }
        dismissTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(max(0, seconds) * 1_000_000_000))
            guard !Task.isCancelled, let self else { return }
            self.dismissTask = nil
            self.autoDismissFired()
        }
    }

    /// The countdown ran out. Default: `dismiss()`.
    func autoDismissFired() {
        dismiss()
    }

    func hoverChanged(_ inside: Bool) {
        hovering = inside
        if inside { stopTimer() } else { restartTimer(seconds: resumeAfterHover) }
    }

    // MARK: Lifetime

    /// Orders the panel out (subclasses may animate in `hideAnimated`), then notifies the owner
    /// once. Safe to call on an orphaned or already hidden panel.
    func dismiss() {
        stopTimer()
        guard lifetime.dismiss() else { return }
        hideAnimated()
        onDidDismiss?()
    }

    /// Hides without telling the owner (the owner is the one closing it).
    func hidePanel() {
        stopTimer()
        hideAnimated()
    }

    /// Shown again after a dismiss (a reused panel).
    func markShown() {
        lifetime.shown()
    }

    /// Default: order out at once. Subclasses spring out first.
    func hideAnimated() {
        orderOut(nil)
    }
}

/// Rounded-rect and capsule masks for a panel's `NSVisualEffectView` (one copy, R-39).
enum PanelMask {
    static func roundedRect(radius: CGFloat) -> NSImage {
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

    static func capsule(height: CGFloat) -> NSImage {
        roundedRect(radius: height / 2)
    }
}

/// Reports hover for auto-dismiss pausing.
final class PanelHoverView: NSView {
    var onHover: ((Bool) -> Void)?
    private var tracking: NSTrackingArea?

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let tracking { removeTrackingArea(tracking) }
        let area = NSTrackingArea(
            rect: .zero,
            options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        tracking = area
    }

    override func mouseEntered(with event: NSEvent) {
        onHover?(true)
    }

    override func mouseExited(with event: NSEvent) {
        onHover?(false)
    }
}

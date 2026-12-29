import AppKit
import Combine
import ConduitHelpers

/// A notice in a corner of the screen: handoff (links, text, files, clipboard), calls, the way back to a phone.
/// Lives in the bottom-left corner so it never overlaps a new picture. Hover pauses auto-dismiss; the shell
/// (surface, timer, self-dismiss) is `ConduitToastPanel` (R-39), the look is `NoticeToastView`.
@MainActor
final class HandoffToastPanel: ConduitToastPanel {
    struct Button {
        enum Style { case primary, tonal, answer, decline }
        let title: String
        let style: Style
        let handler: () -> Void
    }

    enum Place {
        case bottomLeft
        /// Clear of every other toast.
        case topCentre
    }

    var corner = Place.bottomLeft
    /// No countdown: the owner takes it away, or the user closes it.
    var staysUntilClosed = false

    private let model: NoticeToastModel
    private var themeCancellable: AnyCancellable?

    private static let margin: CGFloat = 14

    init(icon: String, title: String, detail: String) {
        model = NoticeToastModel(icon: icon, title: title, detail: detail)
        PixelFonts.registerIfNeeded()
        super.init(contentRect: NSRect(x: 0, y: 0, width: ToastMetrics.width, height: 100))
        resumeAfterHover = 4
        appearance = PixelThemeStore.shared.nsAppearance
        show(card: NoticeToastView(model: model) { [weak self] in self?.dismiss() })
        place = { [weak self] in
            guard let self else { return }
            self.move(to: self.target)
        }
        themeCancellable = PixelThemeStore.shared.objectWillChange.sink { [weak self] _ in
            Task { @MainActor [weak self] in self?.appearance = PixelThemeStore.shared.nsAppearance }
        }
    }

    override var canBecomeKey: Bool { false }

    /// A transfer in progress keeps the toast up.
    override var canAutoDismiss: Bool { !model.isBusy && !staysUntilClosed }

    override func hoverChanged(_ inside: Bool) {
        model.isHovered = inside
        super.hoverChanged(inside)
    }

    // MARK: Content

    func setBusy(_ busy: Bool) {
        model.isBusy = busy
        if busy { stopTimer() } else { restartTimer(seconds: 8) }
    }

    func setContent(icon: String? = nil, title: String? = nil, detail: String? = nil) {
        if let icon { model.icon = icon }
        if let title { model.title = title }
        if let detail { model.detail = detail }
    }

    func setButtons(_ buttons: [Button]) { model.buttons = buttons }

    func showStatus(_ status: ToastStatus?) {
        model.status = status
        if status != nil { restartTimer(seconds: 6) }
    }

    // MARK: Lifetime

    func show(autoDismiss seconds: Double = 10) {
        let isNew = !isVisible
        markShown()
        fitCard()
        setFrame(target, display: true)
        orderFrontRegardless()
        if isNew { PixelPanelMotion.springIn(self, offset: CGVector(dx: 0, dy: corner == .topCentre ? 14 : -14), scale: 0.95) }
        restartTimer(seconds: seconds)
    }

    override func hideAnimated() {
        guard isVisible else { return }
        PixelPanelMotion.springOut(self, offset: CGVector(dx: 0, dy: corner == .topCentre ? 14 : -14), scale: 0.96) {
            // Strong capture: the owner drops its reference right away; keep alive until hidden.
            self.orderOut(nil)
        }
    }

    private var target: NSRect {
        guard let visible = (NSScreen.main ?? NSScreen.screens.first)?.visibleFrame else { return frame }
        switch corner {
        case .bottomLeft:
            return NSRect(origin: NSPoint(x: visible.minX + Self.margin, y: visible.minY + Self.margin), size: cardSize)
        case .topCentre:
            return NSRect(origin: NSPoint(x: (visible.midX - cardSize.width / 2).rounded(), y: visible.maxY - Self.margin - cardSize.height),
                          size: cardSize)
        }
    }
}

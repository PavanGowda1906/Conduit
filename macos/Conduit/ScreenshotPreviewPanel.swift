import AppKit
import Combine

/// The card of a picture just taken on the phone, in the bottom-right corner. Hover pauses the auto-dismiss
/// timer. The shell (surface, timer, self-dismiss) is `ConduitToastPanel` (R-39), the look is `PictureToastView`.
@MainActor
final class ScreenshotPreviewPanel: ConduitToastPanel {
    let screenshot: ScreenshotInfo
    var onCopy: (() -> Void)?
    var onSave: (() -> Void)?
    var onCopyText: (() -> Void)?

    private let model = PictureToastModel()
    private var themeCancellable: AnyCancellable?

    private static let margin: CGFloat = 14

    init(screenshot: ScreenshotInfo, image: NSImage?) {
        self.screenshot = screenshot
        PixelFonts.registerIfNeeded()
        super.init(contentRect: NSRect(x: 0, y: 0, width: ToastMetrics.width, height: 184))
        appearance = PixelThemeStore.shared.nsAppearance
        show(card: PictureToastView(model: model, picture: screenshot, image: image,
                                    onCopy: { [weak self] in self?.onCopy?() }, onSave: { [weak self] in self?.onSave?() },
                                    onCopyText: { [weak self] in self?.onCopyText?() }, onClose: { [weak self] in self?.dismiss() }))
        place = { [weak self] in
            guard let self else { return }
            self.move(to: self.target)
        }
        themeCancellable = PixelThemeStore.shared.objectWillChange.sink { [weak self] _ in
            Task { @MainActor [weak self] in self?.appearance = PixelThemeStore.shared.nsAppearance }
        }
    }

    override var canBecomeKey: Bool { true }

    /// A copy or save in progress keeps the preview up.
    override var canAutoDismiss: Bool { !model.isBusy }

    override func hoverChanged(_ inside: Bool) {
        model.isHovered = inside
        super.hoverChanged(inside)
    }

    // MARK: Positioning and lifetime

    func show() {
        markShown()
        fitCard()
        setFrame(target, display: true)
        alphaValue = 0
        orderFrontRegardless()
        // Native CASpringAnimation: rises from just below its corner slot.
        PixelPanelMotion.springIn(self, offset: CGVector(dx: 0, dy: -16), scale: 0.95)
        restartTimer(seconds: 8)
    }

    override func hideAnimated() {
        guard isVisible else { return }
        PixelPanelMotion.springOut(self, offset: CGVector(dx: 0, dy: -16), scale: 0.95) {
            // Strong capture: the owner drops its reference right away; keep alive until hidden.
            self.orderOut(nil)
        }
    }

    func setBusy(_ busy: Bool) {
        model.isBusy = busy
        if busy { stopTimer() } else { restartTimer(seconds: 4) }
    }

    func offerText() { model.hasText = true }

    func showStatus(_ status: ToastStatus?) {
        model.status = status
        if status != nil { restartTimer(seconds: 4) }
    }

    private var target: NSRect {
        guard let visible = (NSScreen.main ?? NSScreen.screens.first)?.visibleFrame else { return frame }
        return NSRect(origin: NSPoint(x: visible.maxX - cardSize.width - Self.margin, y: visible.minY + Self.margin), size: cardSize)
    }
}

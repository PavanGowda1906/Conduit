import AppKit
import Combine

/// Compact, non-activating PixelOS screenshot preview that sits in the bottom-right corner.
/// Shows the phone's instant JPEG preview; hover pauses the auto-dismiss timer.
@MainActor
final class ScreenshotPreviewPanel: NSPanel {
    let screenshot: ScreenshotInfo
    var onCopy: (() -> Void)?
    var onSave: (() -> Void)?
    var onDismiss: (() -> Void)?

    private let background = PanelHoverView()
    private let tonalTintView = NSView()
    private let stack = NSStackView()
    private let badgeView = NSView()
    private let badgeImageView = NSImageView()
    private let imageView = NSImageView()
    private let nameLabel = NSTextField(labelWithString: "")
    private let detailLabel = NSTextField(labelWithString: "")
    private let statusLabel = NSTextField(labelWithString: "")
    private let closeBtn = PreviewPillButton(title: "✕", target: nil, action: #selector(dismissTapped), style: .ghost)
    private let copyButton = PreviewPillButton(title: "Copy", target: nil, action: #selector(copyTapped), style: .primary)
    private let saveButton = PreviewPillButton(title: "Save to Desktop", target: nil, action: #selector(saveTapped), style: .tonal)
    private let dismissButton = PreviewPillButton(title: "Dismiss", target: nil, action: #selector(dismissTapped), style: .tonal)
    private var dismissTask: Task<Void, Never>?
    private var themeCancellable: AnyCancellable?
    private var busy = false
    private var hovering = false

    private static let width: CGFloat = 356
    private static let margin: CGFloat = 14

    init(screenshot: ScreenshotInfo, image: NSImage?) {
        self.screenshot = screenshot
        PixelFonts.registerIfNeeded()
        super.init(
            contentRect: NSRect(x: 0, y: 0, width: Self.width, height: 392),
            styleMask: [.nonactivatingPanel, .borderless],
            backing: .buffered,
            defer: false
        )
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
        buildViews()
        render(image: image)
        applyTheme()

        themeCancellable = PixelThemeStore.shared.objectWillChange.sink { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.applyTheme()
            }
        }
    }

    required init?(coder: NSCoder) {
        nil
    }

    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }

    // MARK: Construction

    private func buildViews() {
        background.material = .hudWindow
        background.blendingMode = .behindWindow
        background.state = .active
        background.maskImage = Self.roundedMask(radius: 28)
        background.onHover = { [weak self] inside in self?.hoverChanged(inside) }
        contentView = background

        tonalTintView.wantsLayer = true
        tonalTintView.translatesAutoresizingMaskIntoConstraints = false
        background.addSubview(tonalTintView)
        NSLayoutConstraint.activate([
            tonalTintView.leadingAnchor.constraint(equalTo: background.leadingAnchor),
            tonalTintView.trailingAnchor.constraint(equalTo: background.trailingAnchor),
            tonalTintView.topAnchor.constraint(equalTo: background.topAnchor),
            tonalTintView.bottomAnchor.constraint(equalTo: background.bottomAnchor),
        ])

        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 10
        stack.edgeInsets = NSEdgeInsets(top: 16, left: 18, bottom: 16, right: 18)
        stack.translatesAutoresizingMaskIntoConstraints = false
        background.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: background.leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: background.trailingAnchor),
            stack.topAnchor.constraint(equalTo: background.topAnchor),
            stack.bottomAnchor.constraint(equalTo: background.bottomAnchor),
        ])

        badgeView.wantsLayer = true
        badgeView.layer?.cornerRadius = 12
        badgeView.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([
            badgeView.widthAnchor.constraint(equalToConstant: 24),
            badgeView.heightAnchor.constraint(equalToConstant: 24),
        ])
        badgeImageView.translatesAutoresizingMaskIntoConstraints = false
        badgeView.addSubview(badgeImageView)
        NSLayoutConstraint.activate([
            badgeImageView.centerXAnchor.constraint(equalTo: badgeView.centerXAnchor),
            badgeImageView.centerYAnchor.constraint(equalTo: badgeView.centerYAnchor),
            badgeImageView.widthAnchor.constraint(equalToConstant: 14),
            badgeImageView.heightAnchor.constraint(equalToConstant: 14),
        ])

        closeBtn.target = self
        closeBtn.toolTip = "Dismiss"
        let titleRow = NSStackView(views: [badgeView, nameLabel, NSView(), closeBtn])
        titleRow.orientation = .horizontal
        titleRow.alignment = .centerY
        titleRow.spacing = 8
        stack.addArrangedSubview(titleRow)
        titleRow.widthAnchor.constraint(equalToConstant: Self.width - 36).isActive = true

        nameLabel.font = PixelFonts.uiNSFont(size: 13, weight: .semibold)
        nameLabel.lineBreakMode = .byTruncatingMiddle
        nameLabel.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

        imageView.imageScaling = .scaleProportionallyUpOrDown
        imageView.wantsLayer = true
        imageView.layer?.cornerRadius = 18
        imageView.layer?.masksToBounds = true
        imageView.translatesAutoresizingMaskIntoConstraints = false
        stack.addArrangedSubview(imageView)
        NSLayoutConstraint.activate([
            imageView.widthAnchor.constraint(equalToConstant: Self.width - 36),
            imageView.heightAnchor.constraint(equalToConstant: 238),
        ])

        detailLabel.font = NSFont.monospacedDigitSystemFont(ofSize: 11, weight: .medium)
        detailLabel.lineBreakMode = .byTruncatingTail
        stack.addArrangedSubview(detailLabel)

        copyButton.target = self
        saveButton.target = self
        dismissButton.target = self
        let buttons = NSStackView(views: [copyButton, saveButton, NSView(), dismissButton])
        buttons.orientation = .horizontal
        buttons.spacing = 8
        stack.addArrangedSubview(buttons)
        buttons.widthAnchor.constraint(equalToConstant: Self.width - 36).isActive = true

        statusLabel.font = PixelFonts.uiNSFont(size: 11, weight: .medium)
        statusLabel.isHidden = true
        stack.addArrangedSubview(statusLabel)
    }

    private func render(image: NSImage?) {
        imageView.image = image
        nameLabel.stringValue = screenshot.name
        detailLabel.stringValue = "\(screenshot.width) × \(screenshot.height)"
        if image == nil {
            imageView.image = NSImage(systemSymbolName: "photo", accessibilityDescription: "Screenshot preview")
        }
    }

    func applyTheme() {
        let theme = PixelThemeStore.shared
        appearance = theme.nsAppearance
        let p = theme.currentAppKitPalette

        tonalTintView.layer?.backgroundColor = p.nsSurfaceContainerHigh.withAlphaComponent(0.95).cgColor
        badgeView.layer?.backgroundColor = p.nsSurfaceContainerLow.cgColor
        badgeImageView.image = PixelIcon.nsImage("screenshot", size: 14, filled: true, color: p.nsPrimaryContainer)
        imageView.layer?.backgroundColor = p.nsSurfaceContainerLow.cgColor

        nameLabel.textColor = p.nsOnSurface
        detailLabel.textColor = p.nsOnSurfaceVariant
        statusLabel.textColor = p.nsOnSurfaceVariant

        closeBtn.applyPalette(p)
        copyButton.applyPalette(p)
        saveButton.applyPalette(p)
        dismissButton.applyPalette(p)
    }

    // MARK: Positioning and lifetime

    func show() {
        applyTheme()
        positionBottomRight()
        alphaValue = 0
        orderFrontRegardless()
        // Native CASpringAnimation: rises from just below its corner slot.
        PixelPanelMotion.springIn(self, offset: CGVector(dx: 0, dy: -16), scale: 0.95)
        restartTimer(seconds: 8)
    }

    func hidePanel() {
        stopTimer()
        guard isVisible else { return }
        PixelPanelMotion.springOut(self, offset: CGVector(dx: 0, dy: -16), scale: 0.95) {
            // Strong capture: the owner drops its reference right away; keep alive until hidden.
            self.orderOut(nil)
        }
    }

    func setBusy(_ busy: Bool) {
        self.busy = busy
        copyButton.isEnabled = !busy
        saveButton.isEnabled = !busy
        if busy { stopTimer() } else { restartTimer(seconds: 4) }
    }

    func showStatus(_ text: String) {
        statusLabel.stringValue = text
        statusLabel.isHidden = text.isEmpty
        if !text.isEmpty { restartTimer(seconds: 4) }
    }

    private func positionBottomRight() {
        guard let screen = NSScreen.main ?? NSScreen.screens.first else { return }
        let visible = screen.visibleFrame
        let origin = NSPoint(
            x: visible.maxX - frame.width - Self.margin,
            y: visible.minY + Self.margin
        )
        setFrameOrigin(origin)
    }

    // MARK: Auto-dismiss (paused while hovered or busy)

    private func hoverChanged(_ inside: Bool) {
        hovering = inside
        if inside { stopTimer() } else { restartTimer(seconds: 3) }
    }

    private func stopTimer() {
        dismissTask?.cancel()
        dismissTask = nil
    }

    private func restartTimer(seconds: Double) {
        stopTimer()
        guard !hovering, !busy else { return }
        dismissTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(seconds * 1_000_000_000))
            guard !Task.isCancelled, let self else { return }
            self.onDismiss?()
        }
    }

    // MARK: Actions

    @objc private func copyTapped() {
        onCopy?()
    }

    @objc private func saveTapped() {
        onSave?()
    }

    @objc private func dismissTapped() {
        onDismiss?()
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

// MARK: - Hover tracking

final class PanelHoverView: NSVisualEffectView {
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

/// Material 3 pill button styled with the active `PixelPalette`.
final class PreviewPillButton: NSButton {
    enum Style {
        case primary
        case tonal
        case ghost
    }

    private let buttonStyle: Style

    init(title: String, target: AnyObject?, action: Selector, style: Style) {
        self.buttonStyle = style
        super.init(frame: .zero)
        self.title = title
        self.target = target
        self.action = action
        isBordered = false
        wantsLayer = true
        font = PixelFonts.uiNSFont(size: 12, weight: .semibold)
        setContentHuggingPriority(.required, for: .horizontal)
        applyPalette(PixelThemeStore.shared.currentAppKitPalette)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }

    func applyPalette(_ palette: PixelPalette) {
        let h = intrinsicContentSize.height
        layer?.cornerRadius = h / 2.0
        switch buttonStyle {
        case .primary:
            layer?.backgroundColor = palette.nsPrimaryContainer.cgColor
            attributedTitle = NSAttributedString(string: title, attributes: [
                .font: font ?? NSFont.systemFont(ofSize: 12, weight: .semibold),
                .foregroundColor: palette.nsOnPrimaryContainer,
            ])
        case .tonal:
            layer?.backgroundColor = palette.nsSurfaceContainerLow.cgColor
            attributedTitle = NSAttributedString(string: title, attributes: [
                .font: font ?? NSFont.systemFont(ofSize: 12, weight: .semibold),
                .foregroundColor: palette.nsOnSurface,
            ])
        case .ghost:
            layer?.backgroundColor = palette.nsSurfaceContainerLow.withAlphaComponent(0.75).cgColor
            attributedTitle = NSAttributedString(string: title, attributes: [
                .font: font ?? NSFont.systemFont(ofSize: 11, weight: .semibold),
                .foregroundColor: palette.nsOnSurfaceVariant,
            ])
        }
    }

    override var intrinsicContentSize: NSSize {
        let s = super.intrinsicContentSize
        if buttonStyle == .ghost {
            return NSSize(width: 26, height: 26)
        }
        return NSSize(width: s.width + 22, height: max(s.height + 10, 28))
    }
}

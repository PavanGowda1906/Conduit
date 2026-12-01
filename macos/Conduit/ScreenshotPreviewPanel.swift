import AppKit

/// Compact, non-activating photo/screenshot preview that sits in the bottom-right corner.
/// Shows the phone's instant JPEG preview; hover pauses the auto-dismiss timer.
@MainActor
final class ScreenshotPreviewPanel: NSPanel {
    let screenshot: ScreenshotInfo
    var onCopy: (() -> Void)?
    var onSave: (() -> Void)?
    var onDismiss: (() -> Void)?

    private let background = HoverEffectView()
    private let stack = NSStackView()
    private let imageView = NSImageView()
    private let nameLabel = NSTextField(labelWithString: "")
    private let detailLabel = NSTextField(labelWithString: "")
    private let statusLabel = NSTextField(labelWithString: "")
    private let copyButton = NSButton(title: "Copy", target: nil, action: nil)
    private let saveButton = NSButton(title: "Save to Desktop", target: nil, action: nil)
    private var dismissTask: Task<Void, Never>?
    private var busy = false
    private var hovering = false

    private static let width: CGFloat = 340
    private static let margin: CGFloat = 12

    init(screenshot: ScreenshotInfo, image: NSImage?) {
        self.screenshot = screenshot
        super.init(
            contentRect: NSRect(x: 0, y: 0, width: Self.width, height: 370),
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
    }

    required init?(coder: NSCoder) {
        nil
    }

    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }

    // MARK: Construction

    private func buildViews() {
        background.material = .popover
        background.blendingMode = .behindWindow
        background.state = .active
        background.maskImage = Self.roundedMask(radius: 16)
        background.onHover = { [weak self] inside in self?.hoverChanged(inside) }
        contentView = background

        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 8
        stack.edgeInsets = NSEdgeInsets(top: 12, left: 14, bottom: 12, right: 14)
        stack.translatesAutoresizingMaskIntoConstraints = false
        background.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: background.leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: background.trailingAnchor),
            stack.topAnchor.constraint(equalTo: background.topAnchor),
            stack.bottomAnchor.constraint(equalTo: background.bottomAnchor),
        ])

        let titleRow = NSStackView(views: [nameLabel, NSView(), closeButton()])
        titleRow.orientation = .horizontal
        titleRow.spacing = 6
        stack.addArrangedSubview(titleRow)
        titleRow.widthAnchor.constraint(equalToConstant: Self.width - 28).isActive = true

        nameLabel.font = .systemFont(ofSize: 12, weight: .semibold)
        nameLabel.lineBreakMode = .byTruncatingMiddle
        nameLabel.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

        imageView.imageScaling = .scaleProportionallyUpOrDown
        imageView.wantsLayer = true
        imageView.layer?.cornerRadius = 8
        imageView.layer?.masksToBounds = true
        imageView.translatesAutoresizingMaskIntoConstraints = false
        stack.addArrangedSubview(imageView)
        NSLayoutConstraint.activate([
            imageView.widthAnchor.constraint(equalToConstant: Self.width - 28),
            imageView.heightAnchor.constraint(equalToConstant: 238),
        ])

        detailLabel.font = .systemFont(ofSize: 11)
        detailLabel.textColor = .secondaryLabelColor
        detailLabel.lineBreakMode = .byTruncatingTail
        stack.addArrangedSubview(detailLabel)

        for button in [copyButton, saveButton] {
            button.bezelStyle = .rounded
            button.target = self
            button.controlSize = .small
        }
        copyButton.action = #selector(copyTapped)
        saveButton.action = #selector(saveTapped)
        let dismiss = NSButton(title: "Dismiss", target: self, action: #selector(dismissTapped))
        dismiss.bezelStyle = .rounded
        dismiss.controlSize = .small
        let buttons = NSStackView(views: [copyButton, saveButton, NSView(), dismiss])
        buttons.orientation = .horizontal
        buttons.spacing = 8
        stack.addArrangedSubview(buttons)
        buttons.widthAnchor.constraint(equalToConstant: Self.width - 28).isActive = true

        statusLabel.font = .systemFont(ofSize: 11)
        statusLabel.textColor = .secondaryLabelColor
        statusLabel.isHidden = true
        stack.addArrangedSubview(statusLabel)
    }

    private func closeButton() -> NSButton {
        let button = NSButton(title: "✕", target: self, action: #selector(dismissTapped))
        button.isBordered = false
        button.font = .systemFont(ofSize: 12, weight: .medium)
        button.toolTip = "Dismiss"
        return button
    }

    private func render(image: NSImage?) {
        imageView.image = image
        nameLabel.stringValue = screenshot.name
        detailLabel.stringValue = "\(screenshot.width) × \(screenshot.height)"
        if image == nil {
            imageView.image = NSImage(systemSymbolName: "photo", accessibilityDescription: "Capture preview")
            imageView.contentTintColor = .tertiaryLabelColor
        }
    }

    // MARK: Positioning and lifetime

    func show() {
        positionBottomRight()
        orderFrontRegardless()
        restartTimer(seconds: 8)
    }

    func hidePanel() {
        stopTimer()
        orderOut(nil)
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
        NSImage(size: NSSize(width: width, height: 370), flipped: false) { rect in
            NSColor.black.setFill()
            NSBezierPath(roundedRect: rect, xRadius: radius, yRadius: radius).fill()
            return true
        }
    }
}

// MARK: - Hover tracking

private final class HoverEffectView: NSVisualEffectView {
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

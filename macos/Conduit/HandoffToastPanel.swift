import AppKit
import Combine
import ConduitHelpers

/// Non-activating PixelOS toast for wireless handoff (links, text, files, clipboard). Lives in the
/// bottom-left corner so it never overlaps the screenshot preview. Hover pauses auto-dismiss.
@MainActor
final class HandoffToastPanel: NSPanel {
    struct Button {
        enum Style { case primary, tonal }
        let title: String
        let style: Style
        let handler: () -> Void
    }

    var onDismiss: (() -> Void)?

    private let background = PanelHoverView()
    private let tonalTintView = NSView()
    private let stack = NSStackView()
    private let badgeView = NSView()
    private let badgeImageView = NSImageView()
    private let titleLabel = NSTextField(labelWithString: "")
    private let detailLabel = NSTextField(wrappingLabelWithString: "")
    private let statusLabel = NSTextField(labelWithString: "")
    private let progress = NSProgressIndicator()
    private let closeButton = PreviewPillButton(title: "✕", target: nil, action: #selector(dismissTapped), style: .ghost)
    private let buttonRow = NSStackView()
    private var actionButtons: [PreviewPillButton] = []
    private var buttonHandlers: [() -> Void] = []
    private var iconName: String
    private var dismissTask: Task<Void, Never>?
    private var themeCancellable: AnyCancellable?
    private var hovering = false

    private static let width: CGFloat = 356
    private static let margin: CGFloat = 14

    init(icon: String, title: String, detail: String) {
        iconName = icon
        PixelFonts.registerIfNeeded()
        super.init(
            contentRect: NSRect(x: 0, y: 0, width: Self.width, height: 140),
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
        titleLabel.stringValue = title
        detailLabel.stringValue = detail
        applyTheme()
        themeCancellable = PixelThemeStore.shared.objectWillChange.sink { [weak self] _ in
            Task { @MainActor [weak self] in self?.applyTheme() }
        }
    }

    required init?(coder: NSCoder) { nil }

    override var canBecomeKey: Bool { false }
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
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 10
        stack.edgeInsets = NSEdgeInsets(top: 16, left: 18, bottom: 16, right: 18)
        stack.translatesAutoresizingMaskIntoConstraints = false
        background.addSubview(stack)
        NSLayoutConstraint.activate([
            tonalTintView.leadingAnchor.constraint(equalTo: background.leadingAnchor),
            tonalTintView.trailingAnchor.constraint(equalTo: background.trailingAnchor),
            tonalTintView.topAnchor.constraint(equalTo: background.topAnchor),
            tonalTintView.bottomAnchor.constraint(equalTo: background.bottomAnchor),
            stack.leadingAnchor.constraint(equalTo: background.leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: background.trailingAnchor),
            stack.topAnchor.constraint(equalTo: background.topAnchor),
        ])

        badgeView.wantsLayer = true
        badgeView.layer?.cornerRadius = 12
        badgeView.translatesAutoresizingMaskIntoConstraints = false
        badgeImageView.translatesAutoresizingMaskIntoConstraints = false
        badgeView.addSubview(badgeImageView)
        NSLayoutConstraint.activate([
            badgeView.widthAnchor.constraint(equalToConstant: 24),
            badgeView.heightAnchor.constraint(equalToConstant: 24),
            badgeImageView.centerXAnchor.constraint(equalTo: badgeView.centerXAnchor),
            badgeImageView.centerYAnchor.constraint(equalTo: badgeView.centerYAnchor),
            badgeImageView.widthAnchor.constraint(equalToConstant: 14),
            badgeImageView.heightAnchor.constraint(equalToConstant: 14),
        ])

        closeButton.target = self
        closeButton.toolTip = "Dismiss"
        titleLabel.font = PixelFonts.uiNSFont(size: 13, weight: .semibold)
        titleLabel.lineBreakMode = .byTruncatingTail
        titleLabel.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        let titleRow = NSStackView(views: [badgeView, titleLabel, NSView(), closeButton])
        titleRow.orientation = .horizontal
        titleRow.alignment = .centerY
        titleRow.spacing = 8
        stack.addArrangedSubview(titleRow)
        titleRow.widthAnchor.constraint(equalToConstant: Self.width - 36).isActive = true

        detailLabel.font = PixelFonts.uiNSFont(size: 12, weight: .regular)
        detailLabel.maximumNumberOfLines = 3
        detailLabel.lineBreakMode = .byTruncatingTail
        detailLabel.preferredMaxLayoutWidth = Self.width - 36
        stack.addArrangedSubview(detailLabel)
        detailLabel.widthAnchor.constraint(equalToConstant: Self.width - 36).isActive = true

        progress.style = .bar
        progress.isIndeterminate = true
        progress.controlSize = .small
        progress.isHidden = true
        stack.addArrangedSubview(progress)
        progress.widthAnchor.constraint(equalToConstant: Self.width - 36).isActive = true

        buttonRow.orientation = .horizontal
        buttonRow.spacing = 8
        buttonRow.isHidden = true
        stack.addArrangedSubview(buttonRow)

        statusLabel.font = PixelFonts.uiNSFont(size: 11, weight: .medium)
        statusLabel.isHidden = true
        stack.addArrangedSubview(statusLabel)
    }

    func applyTheme() {
        let theme = PixelThemeStore.shared
        appearance = theme.nsAppearance
        let p = theme.currentAppKitPalette
        tonalTintView.layer?.backgroundColor = p.nsSurfaceContainerHigh.withAlphaComponent(0.95).cgColor
        badgeView.layer?.backgroundColor = p.nsSurfaceContainerLow.cgColor
        badgeImageView.image = PixelIcon.nsImage(iconName, size: 14, filled: true, color: p.nsPrimaryContainer)
        titleLabel.textColor = p.nsOnSurface
        detailLabel.textColor = p.nsOnSurfaceVariant
        statusLabel.textColor = p.nsOnSurfaceVariant
        closeButton.applyPalette(p)
        actionButtons.forEach { $0.applyPalette(p) }
    }

    // MARK: Content

    func setBusy(_ busy: Bool) {
        progress.isHidden = !busy
        if busy { progress.startAnimation(nil) } else { progress.stopAnimation(nil) }
        actionButtons.forEach { $0.isEnabled = !busy }
        if busy { stopTimer() } else { restartTimer(seconds: 8) }
        resize()
    }

    func setContent(icon: String? = nil, title: String? = nil, detail: String? = nil) {
        if let icon { iconName = icon }
        if let title { titleLabel.stringValue = title }
        if let detail { detailLabel.stringValue = detail }
        applyTheme()
        resize()
    }

    func setButtons(_ buttons: [Button]) {
        actionButtons.forEach { $0.removeFromSuperview() }
        actionButtons.removeAll()
        buttonHandlers.removeAll()
        for (index, spec) in buttons.enumerated() {
            let b = PreviewPillButton(
                title: spec.title, target: self, action: #selector(actionTapped(_:)),
                style: spec.style == .primary ? .primary : .tonal
            )
            b.tag = index
            actionButtons.append(b)
            buttonHandlers.append(spec.handler)
            buttonRow.addArrangedSubview(b)
        }
        buttonRow.isHidden = buttons.isEmpty
        applyTheme()
        resize()
    }

    func showStatus(_ text: String) {
        statusLabel.stringValue = text
        statusLabel.isHidden = text.isEmpty
        if !text.isEmpty { restartTimer(seconds: 6) }
        resize()
    }

    private func resize() {
        background.layoutSubtreeIfNeeded()
        let height = max(stack.fittingSize.height, 72)
        setContentSize(NSSize(width: Self.width, height: height))
        if isVisible { positionBottomLeft() }
    }

    // MARK: Lifetime

    func show(autoDismiss seconds: Double = 10) {
        applyTheme()
        resize()
        positionBottomLeft()
        orderFrontRegardless()
        restartTimer(seconds: seconds)
    }

    func hidePanel() {
        stopTimer()
        orderOut(nil)
    }

    private func positionBottomLeft() {
        guard let screen = NSScreen.main ?? NSScreen.screens.first else { return }
        let visible = screen.visibleFrame
        setFrameOrigin(NSPoint(x: visible.minX + Self.margin, y: visible.minY + Self.margin))
    }

    private func hoverChanged(_ inside: Bool) {
        hovering = inside
        if inside { stopTimer() } else { restartTimer(seconds: 4) }
    }

    private func stopTimer() {
        dismissTask?.cancel()
        dismissTask = nil
    }

    private func restartTimer(seconds: Double) {
        stopTimer()
        guard !hovering, progress.isHidden else { return }
        dismissTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(seconds * 1_000_000_000))
            guard !Task.isCancelled, let self else { return }
            self.onDismiss?()
        }
    }

    @objc private func actionTapped(_ sender: NSButton) {
        guard buttonHandlers.indices.contains(sender.tag) else { return }
        buttonHandlers[sender.tag]()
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

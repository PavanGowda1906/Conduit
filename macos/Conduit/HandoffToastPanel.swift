import AppKit
import Combine
import ConduitHelpers

/// Non-activating PixelOS toast for wireless handoff (links, text, files, clipboard) and calls. Lives in
/// the bottom-left corner so it never overlaps the screenshot preview. Hover pauses auto-dismiss; the
/// shell (blur, mask, timer, self-dismiss) is `ConduitToastPanel` (R-39).
@MainActor
final class HandoffToastPanel: ConduitToastPanel {
    struct Button {
        enum Style { case primary, tonal }
        let title: String
        let style: Style
        let handler: () -> Void
    }

    enum Place {
        case bottomLeft
        /// Clear of every other toast.
        case topCentre
    }

    var place = Place.bottomLeft
    /// No countdown: the owner takes it away, or the user closes it.
    var staysUntilClosed = false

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
    private var themeCancellable: AnyCancellable?

    private static let width: CGFloat = 356
    private static let margin: CGFloat = 14

    init(icon: String, title: String, detail: String) {
        iconName = icon
        PixelFonts.registerIfNeeded()
        super.init(contentRect: NSRect(x: 0, y: 0, width: Self.width, height: 140))
        resumeAfterHover = 4
        buildViews()
        titleLabel.stringValue = title
        detailLabel.stringValue = detail
        applyTheme()
        themeCancellable = LookStore.panelChanges.sink { [weak self] _ in
            Task { @MainActor [weak self] in self?.applyTheme() }
        }
    }

    override var canBecomeKey: Bool { false }

    /// A transfer in progress keeps the toast up.
    override var canAutoDismiss: Bool { progress.isHidden && !staysUntilClosed }

    // MARK: Construction

    private func buildViews() {
        tonalTintView.wantsLayer = true
        tonalTintView.translatesAutoresizingMaskIntoConstraints = false
        content.addSubview(tonalTintView)
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 10
        stack.edgeInsets = NSEdgeInsets(top: 16, left: 18, bottom: 16, right: 18)
        stack.translatesAutoresizingMaskIntoConstraints = false
        content.addSubview(stack)
        NSLayoutConstraint.activate([
            tonalTintView.leadingAnchor.constraint(equalTo: content.leadingAnchor),
            tonalTintView.trailingAnchor.constraint(equalTo: content.trailingAnchor),
            tonalTintView.topAnchor.constraint(equalTo: content.topAnchor),
            tonalTintView.bottomAnchor.constraint(equalTo: content.bottomAnchor),
            stack.leadingAnchor.constraint(equalTo: content.leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: content.trailingAnchor),
            stack.topAnchor.constraint(equalTo: content.topAnchor),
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
        // Not `lineBreakMode = .byTruncatingTail`: that keeps a label to one line.
        detailLabel.cell?.truncatesLastVisibleLine = true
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
        let p = LookStore.shared.panelPalette(theme.currentAppKitPalette)
        tonalTintView.layer?.backgroundColor = tint(p, pixel: 0.95)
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
        content.layoutSubtreeIfNeeded()
        let height = max(stack.fittingSize.height, 72)
        setContentSize(NSSize(width: Self.width, height: height))
        if isVisible { position() }
    }

    // MARK: Lifetime

    func show(autoDismiss seconds: Double = 10) {
        markShown()
        applyTheme()
        resize()
        position()
        orderFrontRegardless()
        restartTimer(seconds: seconds)
    }

    private func position() {
        guard let screen = NSScreen.main ?? NSScreen.screens.first else { return }
        let visible = screen.visibleFrame
        switch place {
        case .bottomLeft:
            setFrameOrigin(NSPoint(x: visible.minX + Self.margin, y: visible.minY + Self.margin))
        case .topCentre:
            setFrameOrigin(NSPoint(x: (visible.midX - frame.width / 2).rounded(), y: visible.maxY - Self.margin - frame.height))
        }
    }

    @objc private func actionTapped(_ sender: NSButton) {
        guard buttonHandlers.indices.contains(sender.tag) else { return }
        buttonHandlers[sender.tag]()
    }

    @objc private func dismissTapped() {
        dismiss()
    }
}

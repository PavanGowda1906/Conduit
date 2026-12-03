import AppKit
import Combine

/// Callbacks for toast buttons. Each returns `nil` on success or a short, content-free error.
@MainActor
protocol ToastActionHandler: AnyObject {
    func toastReply(key: String, text: String) async -> String?
    func toastInvoke(key: String, index: UInt8) async -> String?
    func toastDismissOnPhone(key: String) async -> String?
    func toastOpenOnPhone(package: String) async -> String?
}

/// Stacks non-activating PixelOS floating panels in the top-right corner of the main screen.
/// Panels never activate the app or steal focus unless the user clicks into the reply field.
@MainActor
final class FloatingToastController {
    weak var handler: ToastActionHandler?

    static let width: CGFloat = 368
    private static let margin: CGFloat = 14
    private static let spacing: CGFloat = 10
    private static let maxVisible = 4

    /// Top to bottom.
    private var panels: [ToastPanel] = []
    private var themeCancellable: AnyCancellable?

    init() {
        themeCancellable = PixelThemeStore.shared.objectWillChange.sink { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.panels.forEach { $0.applyTheme() }
            }
        }
    }

    func show(_ item: NotificationItem) {
        PixelFonts.registerIfNeeded()
        if let existing = panels.first(where: { $0.item.key == item.key }) {
            existing.update(item)
        } else {
            let panel = ToastPanel(item: item, controller: self)
            panels.insert(panel, at: 0)
            while panels.count > Self.maxVisible, let last = panels.last {
                close(last)
            }
            panel.alphaValue = 0
            layout(animated: false, only: panel)
            panel.orderFrontRegardless()
            // Native CASpringAnimation: drops in from just above its slot.
            PixelPanelMotion.springIn(panel, offset: CGVector(dx: 0, dy: 14), scale: 0.95)
        }
        layout(animated: true)
    }

    /// Removes the toast for `key` without touching the phone (e.g. it was cleared there).
    func dismiss(key: String) {
        guard let panel = panels.first(where: { $0.item.key == key }) else { return }
        panelDidFinish(panel)
    }

    func dismissAll() {
        panels.forEach { $0.orderOut(nil) }
        panels.removeAll()
    }

    fileprivate func panelDidFinish(_ panel: ToastPanel) {
        guard panels.contains(where: { $0 === panel }), !panel.isExiting else { return }
        panel.isExiting = true
        panel.stopTimer()
        // Springs right toward the screen edge, then the remaining toasts recoil upward.
        PixelPanelMotion.springOut(panel, offset: CGVector(dx: 24, dy: 0), scale: 0.96) { [weak self, weak panel] in
            guard let self, let panel else { return }
            self.close(panel)
            self.layout(animated: true)
        }
    }

    fileprivate func panelDidResize(_ panel: ToastPanel) {
        layout(animated: true)
    }

    private func close(_ panel: ToastPanel) {
        panel.stopTimer()
        panel.orderOut(nil)
        panels.removeAll { $0 === panel }
    }

    private func layout(animated: Bool, only: ToastPanel? = nil) {
        guard let screen = NSScreen.main ?? NSScreen.screens.first else { return }
        let visible = screen.visibleFrame
        var top = visible.maxY - Self.margin
        for panel in panels {
            let size = panel.frame.size
            let frame = NSRect(x: visible.maxX - Self.margin - size.width, y: top - size.height,
                               width: size.width, height: size.height)
            top = frame.minY - Self.spacing
            if let only, only !== panel { continue }
            if animated && panel.frame.origin != frame.origin {
                // Window frames can't take CA springs; use an emphasized-decelerate curve sized
                // from the default spatial token for the stack push-down / recoil.
                NSAnimationContext.runAnimationGroup { ctx in
                    ctx.duration = PixelMotion.reduceMotion ? 0.12 : 0.32
                    ctx.timingFunction = CAMediaTimingFunction(controlPoints: 0.05, 0.7, 0.1, 1.0)
                    panel.animator().setFrame(frame, display: true)
                }
            } else {
                panel.setFrame(frame, display: true)
            }
        }
    }
}

// MARK: - Panel

private final class ToastPanel: NSPanel {
    private(set) var item: NotificationItem
    /// Set while the exit spring runs so repeated dismissals don't stack animations.
    var isExiting = false
    private weak var controller: FloatingToastController?

    private let background = HoverEffectView()
    private let tonalTintView = NSView()
    private let stack = NSStackView()
    private let badgeView = NSView()
    private let badgeImageView = NSImageView()
    private let appLabel = NSTextField(labelWithString: "")
    private let closeButton = PillToastButton(title: "✕", target: nil, action: #selector(closeTapped), style: .ghost)
    private let titleLabel = NSTextField(wrappingLabelWithString: "")
    private let bodyLabel = NSTextField(wrappingLabelWithString: "")
    private let statusLabel = NSTextField(labelWithString: "")
    private let actionRow = NSStackView()
    private let phoneRow = NSStackView()
    private let replyContainer = NSView()
    private let replyField = NSTextField()
    private let sendButton = PillToastButton(title: "Send", target: nil, action: #selector(sendReply), style: .primary)
    private let openPhoneButton = PillToastButton(title: "Open on Phone", target: nil, action: #selector(openOnPhone), style: .tonal)
    private let dismissButton = PillToastButton(title: "Dismiss", target: nil, action: #selector(dismissOnPhone), style: .tonal)
    private var dismissTask: Task<Void, Never>?
    private var busy = false

    init(item: NotificationItem, controller: FloatingToastController) {
        self.item = item
        self.controller = controller
        super.init(contentRect: NSRect(x: 0, y: 0, width: FloatingToastController.width, height: 100),
                   styleMask: [.nonactivatingPanel, .borderless], backing: .buffered, defer: false)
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
        render()
        applyTheme()
    }

    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }

    // Single window-level NSVisualEffectView blur + flat Monet 28pt tonal surface.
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
        stack.spacing = 8
        stack.edgeInsets = NSEdgeInsets(top: 16, left: 18, bottom: 16, right: 18)
        stack.translatesAutoresizingMaskIntoConstraints = false
        background.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: background.leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: background.trailingAnchor),
            stack.topAnchor.constraint(equalTo: background.topAnchor),
            stack.widthAnchor.constraint(equalToConstant: FloatingToastController.width),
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

        appLabel.font = PixelFonts.uiNSFont(size: 12, weight: .semibold)
        closeButton.target = self
        closeButton.toolTip = "Hide this alert"
        let header = NSStackView(views: [badgeView, appLabel, NSView(), closeButton])
        header.orientation = .horizontal
        header.alignment = .centerY
        header.spacing = 8
        stack.addArrangedSubview(header)
        header.widthAnchor.constraint(equalTo: stack.widthAnchor, constant: -36).isActive = true

        titleLabel.font = PixelFonts.uiNSFont(size: 14, weight: .semibold)
        titleLabel.maximumNumberOfLines = 2
        bodyLabel.font = PixelFonts.uiNSFont(size: 13, weight: .regular)
        bodyLabel.maximumNumberOfLines = 4
        for label in [titleLabel, bodyLabel] {
            label.lineBreakMode = .byTruncatingTail
            label.preferredMaxLayoutWidth = FloatingToastController.width - 36
            stack.addArrangedSubview(label)
        }

        // Inline pill reply row
        replyContainer.wantsLayer = true
        replyContainer.layer?.cornerRadius = 18
        replyContainer.translatesAutoresizingMaskIntoConstraints = false
        replyContainer.isHidden = true

        replyField.placeholderString = "Reply…"
        replyField.font = PixelFonts.uiNSFont(size: 12, weight: .regular)
        replyField.isBordered = false
        replyField.drawsBackground = false
        replyField.focusRingType = .none
        replyField.target = self
        replyField.action = #selector(sendReply)
        replyField.translatesAutoresizingMaskIntoConstraints = false

        sendButton.target = self
        sendButton.translatesAutoresizingMaskIntoConstraints = false
        replyContainer.addSubview(replyField)
        replyContainer.addSubview(sendButton)
        NSLayoutConstraint.activate([
            replyContainer.heightAnchor.constraint(equalToConstant: 36),
            replyField.leadingAnchor.constraint(equalTo: replyContainer.leadingAnchor, constant: 14),
            replyField.centerYAnchor.constraint(equalTo: replyContainer.centerYAnchor),
            replyField.trailingAnchor.constraint(equalTo: sendButton.leadingAnchor, constant: -8),
            sendButton.trailingAnchor.constraint(equalTo: replyContainer.trailingAnchor, constant: -4),
            sendButton.centerYAnchor.constraint(equalTo: replyContainer.centerYAnchor),
        ])
        stack.addArrangedSubview(replyContainer)
        replyContainer.widthAnchor.constraint(equalTo: stack.widthAnchor, constant: -36).isActive = true

        for row in [actionRow, phoneRow] {
            row.orientation = .horizontal
            row.spacing = 8
            stack.addArrangedSubview(row)
        }
        openPhoneButton.target = self
        dismissButton.target = self
        phoneRow.addArrangedSubview(openPhoneButton)
        phoneRow.addArrangedSubview(dismissButton)

        statusLabel.font = PixelFonts.uiNSFont(size: 11, weight: .medium)
        statusLabel.isHidden = true
        stack.addArrangedSubview(statusLabel)
    }

    func update(_ item: NotificationItem) {
        self.item = item
        render()
        applyTheme()
    }

    func applyTheme() {
        let theme = PixelThemeStore.shared
        appearance = theme.nsAppearance
        let p = theme.currentAppKitPalette

        tonalTintView.layer?.backgroundColor = p.nsSurfaceContainerHigh.withAlphaComponent(0.94).cgColor
        badgeView.layer?.backgroundColor = p.nsSurfaceContainerLow.cgColor
        badgeImageView.image = PixelIcon.nsImage(
            item.redacted ? "lock" : (item.otp != nil ? "security" : "notifications_active"),
            size: 14,
            filled: true,
            color: item.otp != nil ? p.nsPrimaryContainer : p.nsOnSurfaceVariant
        )

        appLabel.textColor = p.nsOnSurfaceVariant
        titleLabel.textColor = item.redacted ? p.nsOnSurfaceVariant : p.nsOnSurface
        bodyLabel.textColor = p.nsOnSurfaceVariant
        statusLabel.textColor = p.nsOnSurfaceVariant

        replyContainer.layer?.backgroundColor = p.nsSurfaceContainerLow.cgColor
        replyField.textColor = p.nsOnSurface

        closeButton.applyPalette(p)
        sendButton.applyPalette(p)
        openPhoneButton.applyPalette(p)
        dismissButton.applyPalette(p)
        for view in actionRow.arrangedSubviews {
            (view as? PillToastButton)?.applyPalette(p)
        }
    }

    private func render() {
        appLabel.stringValue = item.appLabel.isEmpty ? item.package : item.appLabel
        if item.redacted {
            titleLabel.stringValue = "Hidden for privacy"
            bodyLabel.stringValue = "Content from this app is not shown on the Mac."
        } else {
            titleLabel.stringValue = item.title
            bodyLabel.stringValue = item.text
        }
        titleLabel.isHidden = titleLabel.stringValue.isEmpty
        bodyLabel.isHidden = bodyLabel.stringValue.isEmpty

        actionRow.arrangedSubviews.forEach { $0.removeFromSuperview() }
        if let otp = item.otp {
            actionRow.addArrangedSubview(
                PillToastButton(title: "Copy \(otp)", target: self, action: #selector(copyOTP), style: .primary)
            )
        }
        if item.actions.contains(where: { $0.hasReply }) {
            actionRow.addArrangedSubview(
                PillToastButton(title: "Reply", target: self, action: #selector(showReply), style: .tonal)
            )
        }
        for action in item.actions.filter({ !$0.hasReply }).prefix(2) {
            let b = PillToastButton(title: String(action.title.prefix(18)), target: self, action: #selector(invokeAction(_:)), style: .tonal)
            b.tag = Int(action.index)
            actionRow.addArrangedSubview(b)
        }
        actionRow.isHidden = actionRow.arrangedSubviews.isEmpty
        resizeToFit()
        restartTimer()
    }

    private func resizeToFit() {
        stack.layoutSubtreeIfNeeded()
        let height = ceil(stack.fittingSize.height)
        var f = frame
        f.origin.y += f.height - height
        f.size = NSSize(width: FloatingToastController.width, height: height)
        setFrame(f, display: true)
        invalidateShadow()
        controller?.panelDidResize(self)
    }

    // MARK: Auto-dismiss (paused while hovered or replying)

    private var hovering = false

    private func hoverChanged(_ inside: Bool) {
        hovering = inside
        if inside { stopTimer() } else { restartTimer(seconds: 3) }
    }

    func stopTimer() {
        dismissTask?.cancel()
        dismissTask = nil
    }

    private func restartTimer(seconds: Double? = nil) {
        stopTimer()
        guard !hovering, !busy, replyContainer.isHidden else { return }
        let delay = seconds ?? (item.otp != nil ? 15 : 6)
        dismissTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(delay * 1_000_000_000))
            guard !Task.isCancelled, let self else { return }
            self.controller?.panelDidFinish(self)
        }
    }

    // MARK: Actions

    @objc private func closeTapped() {
        controller?.panelDidFinish(self)
    }

    @objc private func copyOTP() {
        guard let otp = item.otp else { return }
        let pb = NSPasteboard.general
        pb.clearContents()
        // Marks the value as secret so well-behaved clipboard managers skip it.
        let concealed = NSPasteboard.PasteboardType("org.nspasteboard.ConcealedType")
        pb.declareTypes([.string, concealed], owner: nil)
        pb.setString(otp, forType: .string)
        pb.setString("", forType: concealed)
        showStatus("Code copied")
        restartTimer(seconds: 2)
    }

    @objc private func showReply() {
        replyContainer.isHidden = false
        stopTimer()
        resizeToFit()
        makeKey()
        makeFirstResponder(replyField)
    }

    @objc private func sendReply() {
        let text = replyField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, !busy else { return }
        run(status: "Sending…") { handler, item in
            await handler.toastReply(key: item.key, text: text)
        } onSuccess: { [weak self] in
            self?.replyField.stringValue = ""
            self?.showStatus("Sent")
            self?.finish(after: 0.8)
        }
    }

    @objc private func invokeAction(_ sender: NSButton) {
        let index = UInt8(clamping: sender.tag)
        run(status: nil) { handler, item in
            await handler.toastInvoke(key: item.key, index: index)
        } onSuccess: { [weak self] in self?.finish(after: 0) }
    }

    @objc private func openOnPhone() {
        run(status: "Opening on phone…") { handler, item in
            await handler.toastOpenOnPhone(package: item.package)
        } onSuccess: { [weak self] in self?.finish(after: 0.5) }
    }

    @objc private func dismissOnPhone() {
        run(status: nil) { handler, item in
            await handler.toastDismissOnPhone(key: item.key)
        } onSuccess: { [weak self] in self?.finish(after: 0) }
    }

    private func run(status: String?,
                     _ op: @escaping @MainActor (ToastActionHandler, NotificationItem) async -> String?,
                     onSuccess: @escaping @MainActor () -> Void) {
        guard let handler = controller?.handler, !busy else { return }
        busy = true
        stopTimer()
        if let status { showStatus(status) }
        let item = self.item
        Task { [weak self] in
            let error = await op(handler, item)
            guard let self else { return }
            self.busy = false
            if let error {
                self.showStatus(error)
                self.restartTimer(seconds: 5)
            } else {
                onSuccess()
            }
        }
    }

    private func finish(after seconds: Double) {
        let work = { [weak self] in
            guard let self else { return }
            self.controller?.panelDidFinish(self)
        }
        if seconds <= 0 { work(); return }
        Task { @MainActor in
            try? await Task.sleep(nanoseconds: UInt64(seconds * 1_000_000_000))
            work()
        }
    }

    private func showStatus(_ text: String) {
        statusLabel.stringValue = text
        if statusLabel.isHidden {
            statusLabel.isHidden = false
            resizeToFit()
        }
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

/// The panel's single window-level blur; also reports hover for auto-dismiss pausing.
private final class HoverEffectView: NSVisualEffectView {
    var onHover: ((Bool) -> Void)?

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        trackingAreas.forEach(removeTrackingArea)
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect],
                                       owner: self, userInfo: nil))
    }

    override func mouseEntered(with event: NSEvent) { onHover?(true) }
    override func mouseExited(with event: NSEvent) { onHover?(false) }
}

/// Material 3 pill button styled with the active `PixelPalette`.
private final class PillToastButton: NSButton {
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
            contentTintColor = palette.nsOnPrimaryContainer
            attributedTitle = NSAttributedString(string: title, attributes: [
                .font: font ?? NSFont.systemFont(ofSize: 12, weight: .semibold),
                .foregroundColor: palette.nsOnPrimaryContainer,
            ])
        case .tonal:
            layer?.backgroundColor = palette.nsSurfaceContainerLow.cgColor
            contentTintColor = palette.nsOnSurface
            attributedTitle = NSAttributedString(string: title, attributes: [
                .font: font ?? NSFont.systemFont(ofSize: 12, weight: .semibold),
                .foregroundColor: palette.nsOnSurface,
            ])
        case .ghost:
            layer?.backgroundColor = palette.nsSurfaceContainerLow.withAlphaComponent(0.75).cgColor
            contentTintColor = palette.nsOnSurfaceVariant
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
        return NSSize(width: s.width + 24, height: max(s.height + 10, 28))
    }
}

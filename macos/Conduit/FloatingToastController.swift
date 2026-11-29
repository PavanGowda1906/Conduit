import AppKit

/// Callbacks for toast buttons. Each returns `nil` on success or a short, content-free error.
@MainActor
protocol ToastActionHandler: AnyObject {
    func toastReply(key: String, text: String) async -> String?
    func toastInvoke(key: String, index: UInt8) async -> String?
    func toastDismissOnPhone(key: String) async -> String?
    func toastOpenOnPhone(package: String) async -> String?
}

/// Stacks non-activating floating panels in the top-right corner of the main screen.
/// Panels never activate the app or steal focus unless the user clicks into the reply field.
@MainActor
final class FloatingToastController {
    weak var handler: ToastActionHandler?

    static let width: CGFloat = 360
    private static let margin: CGFloat = 12
    private static let spacing: CGFloat = 8
    private static let maxVisible = 4

    /// Top to bottom.
    private var panels: [ToastPanel] = []

    func show(_ item: NotificationItem) {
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
            NSAnimationContext.runAnimationGroup { ctx in
                ctx.duration = 0.18
                panel.animator().alphaValue = 1
            }
        }
        layout(animated: true)
    }

    /// Removes the toast for `key` without touching the phone (e.g. it was cleared there).
    func dismiss(key: String) {
        guard let panel = panels.first(where: { $0.item.key == key }) else { return }
        close(panel)
        layout(animated: true)
    }

    func dismissAll() {
        panels.forEach { $0.orderOut(nil) }
        panels.removeAll()
    }

    fileprivate func panelDidFinish(_ panel: ToastPanel) {
        guard panels.contains(where: { $0 === panel }) else { return }
        NSAnimationContext.runAnimationGroup({ ctx in
            ctx.duration = 0.15
            panel.animator().alphaValue = 0
        }, completionHandler: { [weak self, weak panel] in
            MainActor.assumeIsolated {
                guard let self, let panel else { return }
                self.close(panel)
                self.layout(animated: true)
            }
        })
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
                NSAnimationContext.runAnimationGroup { ctx in
                    ctx.duration = 0.18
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
    private weak var controller: FloatingToastController?

    private let background = HoverEffectView()
    private let stack = NSStackView()
    private let appLabel = NSTextField(labelWithString: "")
    private let titleLabel = NSTextField(wrappingLabelWithString: "")
    private let bodyLabel = NSTextField(wrappingLabelWithString: "")
    private let statusLabel = NSTextField(labelWithString: "")
    private let actionRow = NSStackView()
    private let phoneRow = NSStackView()
    private let replyRow = NSStackView()
    private let replyField = NSTextField()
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
    }

    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }

    // The only blur in the panel; every inner control is flat.
    private func buildViews() {
        background.material = .popover
        background.blendingMode = .behindWindow
        background.state = .active
        background.maskImage = Self.roundedMask(radius: 14)
        background.onHover = { [weak self] inside in self?.hoverChanged(inside) }
        contentView = background

        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 6
        stack.edgeInsets = NSEdgeInsets(top: 12, left: 14, bottom: 12, right: 14)
        stack.translatesAutoresizingMaskIntoConstraints = false
        background.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: background.leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: background.trailingAnchor),
            stack.topAnchor.constraint(equalTo: background.topAnchor),
            stack.widthAnchor.constraint(equalToConstant: FloatingToastController.width),
        ])

        appLabel.font = .systemFont(ofSize: 11, weight: .medium)
        appLabel.textColor = .secondaryLabelColor
        let close = FlatButton(title: "✕", target: self, action: #selector(closeTapped))
        close.toolTip = "Hide this alert"
        let header = NSStackView(views: [appLabel, NSView(), close])
        header.orientation = .horizontal
        stack.addArrangedSubview(header)
        header.widthAnchor.constraint(equalTo: stack.widthAnchor, constant: -28).isActive = true

        titleLabel.font = .systemFont(ofSize: 13, weight: .semibold)
        titleLabel.maximumNumberOfLines = 2
        bodyLabel.font = .systemFont(ofSize: 12)
        bodyLabel.maximumNumberOfLines = 4
        for label in [titleLabel, bodyLabel] {
            label.lineBreakMode = .byTruncatingTail
            label.preferredMaxLayoutWidth = FloatingToastController.width - 28
            stack.addArrangedSubview(label)
        }

        replyField.placeholderString = "Reply…"
        replyField.font = .systemFont(ofSize: 12)
        replyField.isBordered = true
        replyField.bezelStyle = .roundedBezel
        replyField.focusRingType = .none
        replyField.target = self
        replyField.action = #selector(sendReply)
        let send = FlatButton(title: "Send", target: self, action: #selector(sendReply))
        replyRow.setViews([replyField, send], in: .leading)
        replyRow.orientation = .horizontal
        replyRow.isHidden = true
        stack.addArrangedSubview(replyRow)
        replyRow.widthAnchor.constraint(equalTo: stack.widthAnchor, constant: -28).isActive = true

        for row in [actionRow, phoneRow] {
            row.orientation = .horizontal
            row.spacing = 6
            stack.addArrangedSubview(row)
        }
        phoneRow.addArrangedSubview(FlatButton(title: "Open on Phone", target: self, action: #selector(openOnPhone)))
        phoneRow.addArrangedSubview(FlatButton(title: "Dismiss", target: self, action: #selector(dismissOnPhone)))

        statusLabel.font = .systemFont(ofSize: 11)
        statusLabel.textColor = .secondaryLabelColor
        statusLabel.isHidden = true
        stack.addArrangedSubview(statusLabel)
    }

    func update(_ item: NotificationItem) {
        self.item = item
        render()
    }

    private func render() {
        appLabel.stringValue = item.appLabel.isEmpty ? item.package : item.appLabel
        if item.redacted {
            titleLabel.stringValue = "Hidden for privacy"
            titleLabel.textColor = .secondaryLabelColor
            bodyLabel.stringValue = "Content from this app is not shown on the Mac."
        } else {
            titleLabel.stringValue = item.title
            titleLabel.textColor = .labelColor
            bodyLabel.stringValue = item.text
        }
        titleLabel.isHidden = titleLabel.stringValue.isEmpty
        bodyLabel.isHidden = bodyLabel.stringValue.isEmpty

        actionRow.arrangedSubviews.forEach { $0.removeFromSuperview() }
        if let otp = item.otp {
            actionRow.addArrangedSubview(FlatButton(title: "Copy \(otp)", target: self, action: #selector(copyOTP), prominent: true))
        }
        if item.actions.contains(where: { $0.hasReply }) {
            actionRow.addArrangedSubview(FlatButton(title: "Reply", target: self, action: #selector(showReply)))
        }
        for action in item.actions.filter({ !$0.hasReply }).prefix(2) {
            let b = FlatButton(title: String(action.title.prefix(18)), target: self, action: #selector(invokeAction(_:)))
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
        guard !hovering, !busy, replyRow.isHidden else { return }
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
        replyRow.isHidden = false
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

/// Flat, borderless button with a static tinted background (no blur, no hover scaling).
private final class FlatButton: NSButton {
    convenience init(title: String, target: AnyObject?, action: Selector, prominent: Bool = false) {
        self.init(frame: .zero)
        self.title = title
        self.target = target
        self.action = action
        isBordered = false
        wantsLayer = true
        layer?.cornerRadius = 6
        layer?.backgroundColor = (prominent ? NSColor.controlAccentColor.withAlphaComponent(0.22)
                                            : NSColor.labelColor.withAlphaComponent(0.08)).cgColor
        font = .systemFont(ofSize: 11, weight: .medium)
        contentTintColor = .labelColor
        setContentHuggingPriority(.required, for: .horizontal)
    }

    override var intrinsicContentSize: NSSize {
        let s = super.intrinsicContentSize
        return NSSize(width: s.width + 14, height: max(s.height + 6, 22))
    }
}

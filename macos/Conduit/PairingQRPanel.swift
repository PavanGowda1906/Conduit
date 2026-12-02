import AppKit
import ConduitHelpers

/// Standalone floating AppKit panel rendering a `conduit://pair?...` QR code via Apple
/// `CoreImage` (`CIQRCodeGenerator`), loading spinner, retry/code-fallback error state,
/// countdown timer, copyable code, and 6-digit SAS result.
@MainActor
final class PairingQRPanelController: NSObject, NSWindowDelegate {
    private var panel: NSPanel?
    private var qrContainer: NSView?
    private var qrImageView: NSImageView?
    private var spinner: NSProgressIndicator?
    private var statusLabel: NSTextField?
    private var interfaceLabel: NSTextField?
    private var countdownLabel: NSTextField?
    private var uriField: NSTextField?
    private var sasLabel: NSTextField?

    private var copyButton: NSButton?
    private var retryButton: NSButton?
    private var codeFallbackButton: NSButton?
    private var actionButton: NSButton?

    private var timer: Timer?
    private var expiresAt: Date = Date()
    private var currentUri: String = ""
    private var isTerminalState = false

    private var onCancel: (() -> Void)?
    private var onRetry: (() -> Void)?
    private var onPairViaCode: (() -> Void)?

    var isVisible: Bool { panel?.isVisible == true }

    func showLoading(
        onCancel: @escaping () -> Void,
        onRetry: @escaping () -> Void,
        onPairViaCode: @escaping () -> Void
    ) {
        self.onCancel = onCancel
        self.onRetry = onRetry
        self.onPairViaCode = onPairViaCode
        self.currentUri = ""
        self.isTerminalState = false
        timer?.invalidate()
        timer = nil

        let window = ensurePanel()
        qrImageView?.image = nil
        qrImageView?.isHidden = true
        qrContainer?.isHidden = false
        spinner?.isHidden = false
        spinner?.startAnimation(nil)

        statusLabel?.stringValue = "Starting encrypted pairing listener on local network…"
        interfaceLabel?.stringValue = "Inspecting active Wi-Fi, Ethernet, bridge, and USB interfaces"
        interfaceLabel?.isHidden = false
        countdownLabel?.stringValue = ""
        countdownLabel?.isHidden = true
        sasLabel?.isHidden = true
        uriField?.stringValue = ""
        uriField?.isHidden = true

        copyButton?.isHidden = true
        retryButton?.isHidden = true
        codeFallbackButton?.isHidden = true
        actionButton?.title = "Cancel"

        presentPanel(window)
    }

    func showListening(
        uri: String,
        host: String,
        interfaceName: String?,
        port: UInt16,
        ttlSeconds: TimeInterval = 120
    ) {
        self.currentUri = uri
        self.expiresAt = Date().addingTimeInterval(ttlSeconds)
        self.isTerminalState = false

        let window = ensurePanel()
        spinner?.stopAnimation(nil)
        spinner?.isHidden = true
        qrContainer?.isHidden = false

        if let cgImage = QrCodeRenderer.makeCGImage(from: uri, scale: 10.0) {
            qrImageView?.image = NSImage(cgImage: cgImage, size: NSSize(width: 224, height: 224))
            qrImageView?.isHidden = false
        } else {
            qrImageView?.image = nil
            qrImageView?.isHidden = true
        }

        statusLabel?.stringValue = "Scan this QR code with \"Scan Mac QR\" in Conduit on your phone."
        let ifaceSuffix = interfaceName.map { " on \($0)" } ?? ""
        interfaceLabel?.stringValue = "Bound to \(host):\(port)\(ifaceSuffix)"
        interfaceLabel?.isHidden = false

        uriField?.stringValue = uri
        uriField?.isHidden = false
        countdownLabel?.isHidden = false
        sasLabel?.isHidden = true

        copyButton?.isHidden = false
        retryButton?.isHidden = true
        codeFallbackButton?.isHidden = true
        actionButton?.title = "Cancel"

        updateCountdown()
        timer?.invalidate()
        timer = Timer.scheduledTimer(withTimeInterval: 1.0, repeats: true) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.updateCountdown()
            }
        }

        presentPanel(window)
    }

    func showCompleted(deviceName: String, sasCode: String) {
        timer?.invalidate()
        timer = nil
        isTerminalState = true

        let window = ensurePanel()
        spinner?.stopAnimation(nil)
        spinner?.isHidden = true
        qrImageView?.isHidden = true
        qrContainer?.isHidden = true

        statusLabel?.stringValue = "Paired with \(deviceName)!"
        interfaceLabel?.isHidden = true
        countdownLabel?.stringValue = "Connecting encrypted Protocol v3 tunnel…"
        countdownLabel?.isHidden = false
        sasLabel?.stringValue = "Security code: \(sasCode)"
        sasLabel?.isHidden = false
        uriField?.isHidden = true

        copyButton?.isHidden = true
        retryButton?.isHidden = true
        codeFallbackButton?.isHidden = true
        actionButton?.title = "Done"

        presentPanel(window)
    }

    func showError(_ message: String) {
        timer?.invalidate()
        timer = nil
        isTerminalState = true

        let window = ensurePanel()
        spinner?.stopAnimation(nil)
        spinner?.isHidden = true
        qrImageView?.image = nil
        qrImageView?.isHidden = true
        qrContainer?.isHidden = true

        statusLabel?.stringValue = message
        interfaceLabel?.stringValue = "Join Wi-Fi, turn on phone Hotspot, or connect Ethernet/USB tether, then Retry."
        interfaceLabel?.isHidden = false
        countdownLabel?.isHidden = true
        sasLabel?.isHidden = true
        uriField?.isHidden = true

        copyButton?.isHidden = true
        retryButton?.isHidden = false
        codeFallbackButton?.isHidden = (onPairViaCode == nil)
        actionButton?.title = "Close"

        presentPanel(window)
    }

    func bringToFront() {
        let window = ensurePanel()
        presentPanel(window)
    }

    func dismiss() {
        timer?.invalidate()
        timer = nil
        isTerminalState = true
        onCancel = nil
        panel?.close()
    }

    func windowWillClose(_ notification: Notification) {
        timer?.invalidate()
        timer = nil
        if !isTerminalState {
            isTerminalState = true
            let cancelHandler = onCancel
            onCancel = nil
            cancelHandler?()
        }
    }

    private func presentPanel(_ window: NSPanel) {
        centerOnActiveScreen(window)
        NSApp.activate(ignoringOtherApps: true)
        window.orderFrontRegardless()
        window.makeKeyAndOrderFront(nil)
    }

    private func centerOnActiveScreen(_ window: NSWindow) {
        let targetScreen = window.screen ?? NSScreen.main ?? NSScreen.screens.first
        guard let visible = targetScreen?.visibleFrame else {
            window.center()
            return
        }
        let size = window.frame.size
        let origin = NSPoint(
            x: visible.midX - size.width * 0.5,
            y: visible.midY - size.height * 0.5
        )
        window.setFrameOrigin(origin)
    }

    private func updateCountdown() {
        guard !isTerminalState else { return }
        let rem = max(0, Int(ceil(expiresAt.timeIntervalSinceNow)))
        countdownLabel?.stringValue = rem > 0 ? "Expires in \(rem)s" : "Pairing window expired."
        if rem == 0 {
            timer?.invalidate()
            timer = nil
        }
    }

    @objc private func copyCodePressed() {
        guard !currentUri.isEmpty else { return }
        let pb = NSPasteboard.general
        pb.clearContents()
        pb.setString(currentUri, forType: .string)
        // Mark transient/concealed so clipboard managers don't retain the one-time token.
        pb.setData(Data(), forType: NSPasteboard.PasteboardType("org.nspasteboard.TransientType"))
        pb.setData(Data(), forType: NSPasteboard.PasteboardType("org.nspasteboard.ConcealedType"))
        countdownLabel?.stringValue = "Copied pairing code to clipboard."
    }

    @objc private func retryPressed() {
        onRetry?()
    }

    @objc private func pairViaCodePressed() {
        onPairViaCode?()
    }

    @objc private func actionButtonPressed() {
        if !isTerminalState {
            isTerminalState = true
            let cancelHandler = onCancel
            onCancel = nil
            cancelHandler?()
        }
        panel?.close()
    }

    private func ensurePanel() -> NSPanel {
        if let existing = panel {
            return existing
        }

        let panel = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: 410, height: 530),
            styleMask: [.titled, .closable],
            backing: .buffered,
            defer: false
        )
        panel.title = "Pair Phone via QR"
        panel.isFloatingPanel = true
        panel.level = .floating
        panel.hidesOnDeactivate = false
        panel.isReleasedWhenClosed = false
        panel.collectionBehavior = [.moveToActiveSpace, .fullScreenAuxiliary]
        panel.delegate = self

        let content = NSView(frame: NSRect(x: 0, y: 0, width: 410, height: 530))

        let title = NSTextField(wrappingLabelWithString: "Conduit Wireless Pairing")
        title.font = .systemFont(ofSize: 16, weight: .semibold)
        title.alignment = .center
        title.translatesAutoresizingMaskIntoConstraints = false

        let status = NSTextField(wrappingLabelWithString: "")
        status.font = .systemFont(ofSize: 12.5)
        status.alignment = .center
        status.textColor = .labelColor
        status.translatesAutoresizingMaskIntoConstraints = false

        let iface = NSTextField(wrappingLabelWithString: "")
        iface.font = .monospacedSystemFont(ofSize: 11, weight: .regular)
        iface.alignment = .center
        iface.textColor = .secondaryLabelColor
        iface.translatesAutoresizingMaskIntoConstraints = false

        // High-contrast white quiet zone guarantees reliable Camera2/ZXing scans in Dark Mode.
        let qrBox = NSView()
        qrBox.wantsLayer = true
        qrBox.layer?.backgroundColor = NSColor.white.cgColor
        qrBox.layer?.cornerRadius = 12
        qrBox.translatesAutoresizingMaskIntoConstraints = false

        let qrView = NSImageView()
        qrView.imageScaling = .scaleProportionallyUpOrDown
        qrView.translatesAutoresizingMaskIntoConstraints = false
        qrBox.addSubview(qrView)

        let spin = NSProgressIndicator()
        spin.style = .spinning
        spin.controlSize = .regular
        spin.translatesAutoresizingMaskIntoConstraints = false
        qrBox.addSubview(spin)

        let countdown = NSTextField(labelWithString: "")
        countdown.font = .monospacedDigitSystemFont(ofSize: 12, weight: .medium)
        countdown.alignment = .center
        countdown.textColor = .secondaryLabelColor
        countdown.translatesAutoresizingMaskIntoConstraints = false

        let sas = NSTextField(labelWithString: "")
        sas.font = .monospacedSystemFont(ofSize: 18, weight: .bold)
        sas.alignment = .center
        sas.isSelectable = true
        sas.translatesAutoresizingMaskIntoConstraints = false

        let uri = NSTextField()
        uri.isEditable = false
        uri.isSelectable = true
        uri.font = .monospacedSystemFont(ofSize: 10, weight: .regular)
        uri.lineBreakMode = .byTruncatingMiddle
        uri.translatesAutoresizingMaskIntoConstraints = false

        let copyBtn = NSButton(title: "Copy Code", target: self, action: #selector(copyCodePressed))
        copyBtn.bezelStyle = .rounded

        let retryBtn = NSButton(title: "Retry", target: self, action: #selector(retryPressed))
        retryBtn.bezelStyle = .rounded

        let codeBtn = NSButton(title: "Pair via Code…", target: self, action: #selector(pairViaCodePressed))
        codeBtn.bezelStyle = .rounded

        let closeBtn = NSButton(title: "Cancel", target: self, action: #selector(actionButtonPressed))
        closeBtn.bezelStyle = .rounded

        let btnRow = NSStackView(views: [retryBtn, codeBtn, copyBtn, closeBtn])
        btnRow.orientation = .horizontal
        btnRow.spacing = 10
        btnRow.translatesAutoresizingMaskIntoConstraints = false

        let stack = NSStackView(views: [title, status, iface, qrBox, countdown, sas, uri, btnRow])
        stack.orientation = .vertical
        stack.alignment = .centerX
        stack.spacing = 10
        stack.translatesAutoresizingMaskIntoConstraints = false
        content.addSubview(stack)

        NSLayoutConstraint.activate([
            stack.topAnchor.constraint(equalTo: content.topAnchor, constant: 18),
            stack.leadingAnchor.constraint(equalTo: content.leadingAnchor, constant: 20),
            stack.trailingAnchor.constraint(equalTo: content.trailingAnchor, constant: -20),
            stack.bottomAnchor.constraint(lessThanOrEqualTo: content.bottomAnchor, constant: -18),

            title.widthAnchor.constraint(equalTo: stack.widthAnchor),
            status.widthAnchor.constraint(equalTo: stack.widthAnchor),
            iface.widthAnchor.constraint(equalTo: stack.widthAnchor),
            uri.widthAnchor.constraint(equalTo: stack.widthAnchor),

            qrBox.widthAnchor.constraint(equalToConstant: 256),
            qrBox.heightAnchor.constraint(equalToConstant: 256),

            qrView.centerXAnchor.constraint(equalTo: qrBox.centerXAnchor),
            qrView.centerYAnchor.constraint(equalTo: qrBox.centerYAnchor),
            qrView.widthAnchor.constraint(equalToConstant: 224),
            qrView.heightAnchor.constraint(equalToConstant: 224),

            spin.centerXAnchor.constraint(equalTo: qrBox.centerXAnchor),
            spin.centerYAnchor.constraint(equalTo: qrBox.centerYAnchor),
        ])

        panel.contentView = content
        self.panel = panel
        self.qrContainer = qrBox
        self.qrImageView = qrView
        self.spinner = spin
        self.statusLabel = status
        self.interfaceLabel = iface
        self.countdownLabel = countdown
        self.uriField = uri
        self.sasLabel = sas
        self.copyButton = copyBtn
        self.retryButton = retryBtn
        self.codeFallbackButton = codeBtn
        self.actionButton = closeBtn
        return panel
    }
}

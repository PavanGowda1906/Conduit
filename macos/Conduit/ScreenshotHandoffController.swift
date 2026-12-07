import AppKit

/// Owns instant photo/screenshot handoff: subscribes to the Rust feed while a client exists,
/// forwards the enable toggle, and presents a floating preview with Copy / Save / Dismiss.
/// Screenshot paths, names and bytes are never logged.
@MainActor
final class ScreenshotHandoffController {
    private enum Keys {
        static let enabled = "screenshotHandoffEnabled"
        static let autoCopy = "screenshotAutoCopyEnabled"
    }

    /// Cap for the full-resolution fetch; the protocol preview is only 64 KiB.
    private static let maxImageBytes: UInt32 = 16 * 1024 * 1024

    private let clipboard: ClipboardController
    private let defaults = UserDefaults.standard
    private var client: ConduitClient?
    private var subscription: ScreenshotSubscription?
    private var connected = false
    private var panel: ScreenshotPreviewPanel?

    var onChange: (() -> Void)?

    private(set) var enabled: Bool
    var autoCopyEnabled: Bool {
        didSet {
            defaults.set(autoCopyEnabled, forKey: Keys.autoCopy)
            onChange?()
        }
    }

    /// Forwards Rust callbacks (background thread) to the main actor in FIFO order.
    private final class Bridge: ScreenshotListener, @unchecked Sendable {
        let forward: @Sendable (ScreenshotUpdate) -> Void
        init(_ forward: @escaping @Sendable (ScreenshotUpdate) -> Void) { self.forward = forward }
        func onScreenshot(update: ScreenshotUpdate) { forward(update) }
    }

    init(clipboard: ClipboardController) {
        self.clipboard = clipboard
        // Handoff is the point of the feature: show the preview and copy it straight away unless
        // the user has explicitly turned either behavior off.
        let defaults = UserDefaults.standard
        defaults.register(defaults: [Keys.enabled: true, Keys.autoCopy: true])
        enabled = defaults.bool(forKey: Keys.enabled)
        autoCopyEnabled = defaults.bool(forKey: Keys.autoCopy)
    }

    func attach(_ client: ConduitClient) {
        subscription?.cancel()
        self.client = client
        subscription = client.subscribeScreenshots(listener: Bridge { [weak self] update in
            // DispatchQueue.main keeps screenshot panels strictly ordered.
            DispatchQueue.main.async {
                MainActor.assumeIsolated { self?.received(update) }
            }
        })
    }

    /// The client was shut down (R-01): cancel its subscriptions and let go of it.
    func detach() {
        subscription?.cancel()
        subscription = nil
        client = nil
    }

    func connectionChanged(active: Bool) {
        // `onChange` also fires for telemetry pings; only apply on real state transitions.
        guard active != connected else { return }
        connected = active
        if active {
            // Always sync the desired state after a reconnect. Rust remembers `true` from before
            // a disconnect and re-arms the watcher, so sending `false` here stops it again.
            applyEnabled(enabled)
        } else {
            closePanel()
        }
    }

    func setEnabled(_ value: Bool) {
        guard value != enabled else { return }
        enabled = value
        defaults.set(value, forKey: Keys.enabled)
        if connected {
            applyEnabled(value)
        }
        if !value {
            closePanel()
        }
        onChange?()
    }

    func toggle() {
        setEnabled(!enabled)
    }

    func shutdown() {
        subscription?.cancel()
        subscription = nil
        client = nil
        connected = false
        closePanel()
    }

    private func applyEnabled(_ on: Bool) {
        guard let client else { return }
        Task { [weak self] in
            do {
                try await client.setScreenshotHandoff(enabled: on)
            } catch {
                self?.panel?.showStatus(on ? "Could not enable handoff" : "Could not disable handoff")
            }
        }
    }

    // MARK: Events

    private func received(_ update: ScreenshotUpdate) {
        switch update {
        case .screenshot(let screenshot):
            // An in-flight push can arrive after the toggle turns off; never show it then.
            guard enabled else { return }
            closePanel()
            guard let image = NSImage(data: screenshot.previewJpeg) else { return }
            let preview = ScreenshotPreviewPanel(screenshot: screenshot, image: image)
            panel = preview
            // The preview hides itself (R-39); the owner only forgets it.
            preview.onDidDismiss = { [weak self, weak preview] in
                guard let self, let preview else { return }
                self.dismiss(preview)
            }
            preview.onCopy = { [weak self, weak preview] in
                guard let self, let preview else { return }
                self.copy(screenshot, from: preview)
            }
            preview.onSave = { [weak self, weak preview] in
                guard let self, let preview else { return }
                self.save(screenshot, from: preview)
            }
            preview.show()
            if autoCopyEnabled {
                copy(screenshot, from: preview)
            }
        case .offline:
            closePanel()
        }
    }

    private func dismiss(_ preview: ScreenshotPreviewPanel) {
        guard preview === panel else { return }
        panel = nil
    }

    private func closePanel() {
        panel?.hidePanel()
        panel = nil
    }

    // MARK: Copy / Save

    private func copy(_ screenshot: ScreenshotInfo, from preview: ScreenshotPreviewPanel) {
        guard preview === panel else { return }
        guard let client else {
            preview.showStatus("Phone not connected")
            return
        }
        guard screenshot.sizeBytes <= UInt64(Self.maxImageBytes) else {
            preview.showStatus("Image is too large to copy")
            return
        }
        preview.setBusy(true)
        preview.showStatus("Copying…")
        let limit = Self.maxImageBytes
        Task { [weak self, weak preview] in
            do {
                // The FFI read runs on the Rust runtime; the main actor only receives the bytes.
                let data = try await Task.detached(priority: .userInitiated) {
                    try await client.vfsReadFile(remotePath: screenshot.vfsPath, maxBytes: limit)
                }.value
                guard let self, let preview, preview === self.panel else { return }
                if self.clipboard.copyImageToPasteboard(mime: screenshot.mime, bytes: data) {
                    preview.showStatus("Copied")
                } else {
                    preview.showStatus("Could not copy image")
                }
                preview.setBusy(false)
            } catch {
                guard let preview, preview === self?.panel else { return }
                preview.showStatus("Could not copy image")
                preview.setBusy(false)
            }
        }
    }

    private func save(_ screenshot: ScreenshotInfo, from preview: ScreenshotPreviewPanel) {
        guard preview === panel else { return }
        guard let client else {
            preview.showStatus("Phone not connected")
            return
        }
        guard let destination = Self.desktopDestination(for: screenshot.name, mime: screenshot.mime) else {
            preview.showStatus("Desktop folder unavailable")
            return
        }
        preview.setBusy(true)
        preview.showStatus("Saving…")
        Task { [weak self, weak preview] in
            do {
                // Streams to the final file (via a sibling .conduit-part) so no temp folder is used.
                _ = try await Task.detached(priority: .userInitiated) {
                    try await client.vfsDownloadFile(remotePath: screenshot.vfsPath, localPath: destination.path)
                }.value
                guard let preview, preview === self?.panel else { return }
                preview.showStatus("Saved to Desktop")
                preview.setBusy(false)
                NSWorkspace.shared.activateFileViewerSelecting([destination])
            } catch {
                guard let preview, preview === self?.panel else { return }
                preview.showStatus("Could not save image")
                preview.setBusy(false)
            }
        }
    }

    /// `~/Desktop/<unique name>`, adding " (2)", " (3)"… rather than overwriting an existing file.
    private static func desktopDestination(for name: String, mime: String) -> URL? {
        guard let desktop = FileManager.default.urls(for: .desktopDirectory, in: .userDomainMask).first else {
            return nil
        }
        let fallbackExtension = mime == "image/jpeg" ? "jpg" : "png"
        let lastComponent = URL(fileURLWithPath: name).lastPathComponent
        var safeName = lastComponent
        if safeName.isEmpty || safeName == "." || safeName == ".." || safeName.hasPrefix(".") {
            safeName = "Screenshot.\(fallbackExtension)"
        }
        let nsName = safeName as NSString
        var base = nsName.deletingPathExtension
        var ext = nsName.pathExtension
        if base.isEmpty { base = "Screenshot" }
        if ext.isEmpty { ext = fallbackExtension }
        // Keep well under the 255-byte filesystem name limit even for long OEM names.
        while base.utf8.count > 180 { base.removeLast() }
        var candidate = desktop.appendingPathComponent("\(base).\(ext)")
        var index = 2
        while FileManager.default.fileExists(atPath: candidate.path) {
            candidate = desktop.appendingPathComponent("\(base) (\(index)).\(ext)")
            index += 1
        }
        return candidate
    }
}

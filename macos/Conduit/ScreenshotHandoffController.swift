import AppKit
import ConduitHelpers

/// Owns instant photo/screenshot handoff: subscribes to the Rust feed while a client exists,
/// forwards the enable toggle, and presents a floating preview with Copy / Save / Dismiss.
/// Screenshot paths, names and bytes are never logged.
@MainActor
final class ScreenshotHandoffController {
    private enum Keys {
        static let enabled = DefaultsKey.screenshotHandoff.rawValue
        static let autoCopy = DefaultsKey.screenshotAutoCopy.rawValue
        static let saveNew = DefaultsKey.saveNewPictures.rawValue
    }

    /// Cap for the full-resolution fetch; the protocol preview is only 64 KiB.
    private static let maxImageBytes: UInt32 = 16 * 1024 * 1024

    private let clipboard: ClipboardController
    private let defaults = UserDefaults.standard
    private var client: ConduitClient?
    private var subscription: FfiSubscription?
    private var connected = false
    private var panel: ScreenshotPreviewPanel? {
        didSet { if panel !== oldValue { onPreviewChange?(panel) } }
    }

    var onChange: (() -> Void)?
    /// The Activity tab's feed (memory only; the preview JPEG is the row's thumbnail).
    weak var activity: ActivityStore?
    /// The preview on screen (or `nil`), so the transfer pill can step out of its way.
    var onPreviewChange: ((NSWindow?) -> Void)?

    private(set) var enabled: Bool
    var autoCopyEnabled: Bool {
        didSet {
            defaults.set(autoCopyEnabled, forKey: Keys.autoCopy)
            onChange?()
        }
    }

    /// Every new one also goes into Pictures › Conduit.
    var savesNew: Bool {
        didSet {
            guard savesNew != oldValue else { return }
            defaults.set(savesNew, forKey: Keys.saveNew)
            if connected { applyWatch() }
            onChange?()
        }
    }

    private let keeper = PictureKeeper()
    /// The phone tells of new pictures only while something here wants them.
    private var wantsPictures: Bool { enabled || savesNew }

    init(clipboard: ClipboardController) {
        self.clipboard = clipboard
        // Handoff is the point of the feature: show the preview and copy it straight away unless
        // the user has explicitly turned either behavior off.
        let defaults = UserDefaults.standard
        defaults.register(defaults: [Keys.enabled: true, Keys.autoCopy: true])
        enabled = defaults.bool(forKey: Keys.enabled)
        autoCopyEnabled = defaults.bool(forKey: Keys.autoCopy)
        savesNew = defaults.bool(forKey: Keys.saveNew)
    }

    func attach(_ client: ConduitClient) {
        subscription?.cancel()
        self.client = client
        // R-03: an ordered stream drained by one main-actor task.
        subscription = FfiSubscription(
            FfiStream<ScreenshotUpdate>(),
            subscribe: { client.subscribeScreenshots(listener: $0).cancel },
            handle: { [weak self] event in self?.received(event) }
        )
    }

    /// The client was shut down (R-01): cancel its subscriptions and let go of it.
    func detach() {
        keeper.forget()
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
            applyWatch()
            if let client { keeper.phoneIsBack(client) { [weak self] in self?.connected ?? false } }
        } else {
            closePanel()
        }
    }

    func setEnabled(_ value: Bool) {
        guard value != enabled else { return }
        enabled = value
        defaults.set(value, forKey: Keys.enabled)
        if connected { applyWatch() }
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

    private func applyWatch() {
        guard let client else { return }
        let on = wantsPictures
        Task { [weak self] in
            do {
                try await client.setScreenshotHandoff(enabled: on)
            } catch {
                self?.panel?.showStatus(.problem(on ? "Could not enable handoff" : "Could not disable handoff"))
            }
        }
    }

    // MARK: Events

    private func received(_ update: ScreenshotUpdate) {
        switch update {
        case .screenshot(let screenshot):
            // An in-flight push can arrive after the toggle turns off; never show it then.
            guard wantsPictures else { return }
            let entry = activity?.record(.screenshot(screenshot, status: nil))
            if savesNew { keep(screenshot, entry: entry) }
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
            preview.onCopyText = { [weak self, weak preview] in
                guard let self, let preview else { return }
                self.copyText(screenshot, from: preview)
            }
            preview.show()
            if autoCopyEnabled {
                copy(screenshot, from: preview)
            } else if screenshot.sizeBytes <= UInt64(Self.maxImageBytes) {
                // The small preview shows no writing: whether there is any is seen once the picture is here.
                preview.offerText()
            }
        case .offline:
            closePanel()
        }
    }

    private func keep(_ picture: ScreenshotInfo, entry: UInt64?) {
        guard let client else { return }
        keeper.keep(picture, from: client, isConnected: { [weak self] in self?.connected ?? false }, report: { [weak self] words in
            if let entry { self?.activity?.update(entry) { $0 = .screenshot(picture, status: words) } }
        })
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
            preview.showStatus(.problem("Phone not connected"))
            return
        }
        guard screenshot.sizeBytes <= UInt64(Self.maxImageBytes) else {
            preview.showStatus(.problem("Too large to copy. Save it instead."))
            return
        }
        preview.setBusy(true)
        preview.showStatus(.working("Copying…"))
        let limit = Self.maxImageBytes
        Task { [weak self, weak preview] in
            do {
                // The FFI read runs on the Rust runtime; the main actor only receives the bytes.
                let data = try await Task.detached(priority: .userInitiated) {
                    try await client.vfsReadFile(remotePath: screenshot.vfsPath, maxBytes: limit)
                }.value
                guard let self, let preview, preview === self.panel else { return }
                if await Self.hasText(data), preview === self.panel { preview.offerText() }
                let isCopied = await self.clipboard.copyImageToPasteboard(data)
                guard preview === self.panel else { return }
                if isCopied {
                    preview.showStatus(.done("Copied"))
                } else {
                    preview.showStatus(.problem("Could not copy image"))
                }
                preview.setBusy(false)
            } catch {
                guard let preview, preview === self?.panel else { return }
                let isAway = (error as? ConduitError) == .NotConnected
                preview.showStatus(.problem(isAway ? "Phone not connected" : "Could not copy image"))
                preview.setBusy(false)
            }
        }
    }

    private static func hasText(_ picture: Data) async -> Bool {
        await Task.detached(priority: .userInitiated) { PictureText.isIn(picture) }.value
    }

    private func copyText(_ screenshot: ScreenshotInfo, from preview: ScreenshotPreviewPanel) {
        guard preview === panel else { return }
        preview.setBusy(true)
        preview.showStatus(.working("Reading…"))
        let slow = Task { [weak preview] in
            try await Task.sleep(nanoseconds: 2_000_000_000)
            preview?.showStatus(.working(Self.firstReading))
        }
        Task { [weak self, weak preview] in
            let status = await self?.textToPasteboard(screenshot)
            slow.cancel()
            guard let status, let preview, preview === self?.panel else { return }
            preview.showStatus(status)
            preview.setBusy(false)
        }
    }

    private static let firstReading = "Reading. The first time takes up to half a minute…"

    /// The writing in the whole picture, onto this Mac's clipboard and nowhere else.
    private func textToPasteboard(_ screenshot: ScreenshotInfo) async -> ToastStatus {
        guard let client else { return .problem("Phone not connected") }
        let limit = Self.maxImageBytes
        guard screenshot.sizeBytes <= UInt64(limit) else { return .problem("Too large to read here") }
        do {
            let text = try await Task.detached(priority: .userInitiated) {
                PictureText.read(from: try await client.vfsReadFile(remotePath: screenshot.vfsPath, maxBytes: limit))
            }.value
            guard let text else { return .problem("No text found in it") }
            clipboard.copyTextToPasteboard(text)
            return .done("Text copied")
        } catch {
            return .problem((error as? ConduitError) == .NotConnected ? "Phone not connected" : "Could not read the picture")
        }
    }

    private func save(_ screenshot: ScreenshotInfo, from preview: ScreenshotPreviewPanel) {
        guard preview === panel else { return }
        guard let client else {
            preview.showStatus(.problem("Phone not connected"))
            return
        }
        guard let destination = Self.desktopDestination(for: screenshot.name, mime: screenshot.mime) else {
            preview.showStatus(.problem("Desktop folder unavailable"))
            return
        }
        preview.setBusy(true)
        preview.showStatus(.working("Saving…"))
        Task { [weak self, weak preview] in
            do {
                // Streams to the final file (via a hidden sibling partial file) so no temp folder is used.
                _ = try await Task.detached(priority: .userInitiated) {
                    try await client.vfsDownloadFile(remotePath: screenshot.vfsPath, localPath: destination.path)
                }.value
                HandoffController.markDownloaded(destination)
                guard let preview, preview === self?.panel else { return }
                preview.showStatus(.done("Saved to Desktop"))
                preview.setBusy(false)
                NSWorkspace.shared.activateFileViewerSelecting([destination])
            } catch {
                guard let preview, preview === self?.panel else { return }
                preview.showStatus(.problem("Could not save image"))
                preview.setBusy(false)
            }
        }
    }

    // MARK: From the Activity tab

    /// Copies a screenshot that may no longer be previewed. Returns a short status line.
    func copyFromHistory(_ screenshot: ScreenshotInfo) async -> String {
        guard let client else { return "Phone not connected" }
        guard screenshot.sizeBytes <= UInt64(Self.maxImageBytes) else { return "Too large to copy. Save it instead." }
        let limit = Self.maxImageBytes
        do {
            let data = try await Task.detached(priority: .userInitiated) {
                try await client.vfsReadFile(remotePath: screenshot.vfsPath, maxBytes: limit)
            }.value
            return await clipboard.copyImageToPasteboard(data) ? "Copied" : "Could not copy image"
        } catch {
            return "Could not copy image"
        }
    }

    /// Copies the writing in it. Returns a short status line.
    func copyTextFromHistory(_ screenshot: ScreenshotInfo) async -> String {
        switch await textToPasteboard(screenshot) {
        case .working(let line), .done(let line), .problem(let line): return line
        }
    }

    /// Saves a screenshot to the Desktop and reveals it. Returns a short status line.
    func saveFromHistory(_ screenshot: ScreenshotInfo) async -> String {
        guard let client else { return "Phone not connected" }
        guard let destination = Self.desktopDestination(for: screenshot.name, mime: screenshot.mime) else {
            return "Desktop folder unavailable"
        }
        do {
            _ = try await Task.detached(priority: .userInitiated) {
                try await client.vfsDownloadFile(remotePath: screenshot.vfsPath, localPath: destination.path)
            }.value
            HandoffController.markDownloaded(destination)
            NSWorkspace.shared.activateFileViewerSelecting([destination])
            return "Saved to Desktop"
        } catch {
            return "Could not save image"
        }
    }

    /// `~/Desktop/<unique name>`, adding " (2)", " (3)"… rather than overwriting an existing file.
    /// Uses the handoff sanitiser and destination planner (F-58; audit 4.2 collapse).
    private static func desktopDestination(for name: String, mime: String) -> URL? {
        guard let desktop = FileManager.default.urls(for: .desktopDirectory, in: .userDomainMask).first else {
            return nil
        }
        return HandoffDestination.unique(in: desktop, name: HandoffFileNames.screenshotName(name, mime: mime)) {
            FileManager.default.fileExists(atPath: $0.path)
        }
    }
}

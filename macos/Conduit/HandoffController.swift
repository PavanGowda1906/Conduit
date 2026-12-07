import AppKit
import ConduitHelpers
import CoreServices

/// Owns wireless handoff in both directions over the encrypted tunnel (USB or Wi-Fi):
///  * phone -> Mac: Share Sheet links, text and files, plus the one-tap clipboard push;
///  * Mac -> phone: open a URL or send a file to the phone.
/// URLs, text, clipboard text, file names and file bytes are never logged.
@MainActor
final class HandoffController: ObservableObject {
    @Published private(set) var statusLine: String?
    @Published private(set) var isSending = false

    var onChange: (() -> Void)?

    private let clipboard: ClipboardController
    private var client: ConduitClient?
    private var subscription: ShareSubscription?
    private var connected = false
    /// The toast on screen. A replaced or closed toast is an orphan (F-26).
    private var panel = ToastSlot<HandoffToastPanel>()
    private var statusClear: Task<Void, Never>?

    /// Forwards Rust callbacks (background thread) to the main actor in FIFO order.
    private final class Bridge: ShareListener, @unchecked Sendable {
        let forward: @Sendable (ShareUpdate) -> Void
        init(_ forward: @escaping @Sendable (ShareUpdate) -> Void) { self.forward = forward }
        func onShare(update: ShareUpdate) { forward(update) }
    }

    init(clipboard: ClipboardController) {
        self.clipboard = clipboard
    }

    var canSend: Bool { connected && client != nil }

    func attach(_ client: ConduitClient) {
        subscription?.cancel()
        self.client = client
        subscription = client.subscribeShares(listener: Bridge { [weak self] update in
            DispatchQueue.main.async {
                MainActor.assumeIsolated { self?.received(update) }
            }
        })
    }

    func connectionChanged(active: Bool) {
        guard active != connected else { return }
        connected = active
        if !active { closePanel() }
        onChange?()
    }

    /// The client was shut down (R-01).
    func detach() {
        subscription?.cancel()
        subscription = nil
        client = nil
    }

    func shutdown() {
        subscription?.cancel()
        subscription = nil
        client = nil
        connected = false
        closePanel()
    }

    // MARK: Phone -> Mac

    private func received(_ update: ShareUpdate) {
        switch update {
        case .url(_, let url):
            guard let p = HandoffPlanner.present(.url(url)), let link = p.url else { return }
            showLink(p, url: link)
        case .text(_, let text):
            guard let p = HandoffPlanner.present(.text(text)) else { return }
            showText(p, text: text)
        case .clipboard(_, let text):
            guard let p = HandoffPlanner.present(.clipboard(text)) else { return }
            // The user tapped "Send clipboard" on the phone, so apply it immediately.
            let copied = clipboard.writeHandoffText(text, status: "Copied from phone")
            let toast = makeToast(icon: "content_paste", title: copied ? p.title : "Clipboard not copied", detail: p.detail)
            toast.setButtons([])
            toast.show(autoDismiss: 4)
        case .files(let shareId, let files):
            let incoming = files.map { IncomingFile(name: $0.name, mime: $0.mime, sizeBytes: $0.sizeBytes) }
            guard let p = HandoffPlanner.present(.files(incoming)) else { return }
            receiveFiles(shareId: shareId, infos: files, presentation: p)
        case .offline:
            closePanel()
        }
    }

    private func showLink(_ p: HandoffPresentation, url: URL) {
        let toast = makeToast(icon: "link", title: p.title, detail: p.detail)
        toast.setButtons([
            .init(title: "Open", style: .primary) { [weak self] in
                // Re-validated at the point of use; the toast never opens anything but http(s).
                if let safe = HandoffUrlPolicy.validated(url.absoluteString) { NSWorkspace.shared.open(safe) }
                self?.closePanel()
            },
            .init(title: "Copy", style: .tonal) { [weak self, weak toast] in
                let ok = self?.clipboard.writeHandoffText(url.absoluteString, status: "Copied link") ?? false
                toast?.showStatus(ok ? "Copied" : "Could not copy")
            },
        ])
        toast.show(autoDismiss: 15)
    }

    private func showText(_ p: HandoffPresentation, text: String) {
        let toast = makeToast(icon: "content_paste", title: p.title, detail: p.detail)
        toast.setButtons([
            .init(title: "Copy", style: .primary) { [weak self, weak toast] in
                let ok = self?.clipboard.writeHandoffText(text, status: "Copied from phone") ?? false
                toast?.showStatus(ok ? "Copied" : "Could not copy")
            },
        ])
        toast.show(autoDismiss: 15)
    }

    private func receiveFiles(shareId: UInt64, infos: [SharedFileInfo], presentation p: HandoffPresentation) {
        guard let client else { return }
        guard let root = Self.downloadsRoot() else {
            let t = makeToast(icon: "error", title: "Can't receive files", detail: "Downloads folder unavailable")
            t.show(autoDismiss: 6)
            return
        }
        let toast = makeToast(icon: "download", title: "Receiving from phone", detail: p.detail)
        toast.setButtons([])
        toast.setBusy(true)
        toast.show(autoDismiss: 60)
        let names = p.safeNames
        let sizes = infos.map(\.sizeBytes)
        Task { [weak self] in
            var saved: [URL] = []
            var failure: String?
            for index in names.indices {
                guard let dest = HandoffDestination.unique(in: root, name: names[index], exists: {
                    FileManager.default.fileExists(atPath: $0.path)
                }) else {
                    failure = "No free file name in Downloads/Conduit"
                    break
                }
                do {
                    _ = try await Task.detached(priority: .userInitiated) {
                        try await client.handoffDownloadShared(
                            shareId: shareId, index: UInt16(index), localPath: dest.path, expectedSize: sizes[index]
                        )
                    }.value
                    Self.markDownloaded(dest)
                    saved.append(dest)
                    toast.setContent(detail: "\(saved.count) of \(names.count) received")
                } catch {
                    failure = Self.message(for: error)
                    break
                }
            }
            // Always let the phone drop its staged copy.
            Task.detached(priority: .utility) { try? await client.handoffReleaseShared(shareId: shareId) }
            guard let self else { return }
            self.finishReceive(toast: toast, saved: saved, failure: failure, presentation: p)
        }
    }

    private func finishReceive(toast: HandoffToastPanel, saved: [URL], failure: String?, presentation p: HandoffPresentation) {
        toast.setBusy(false)
        // The tunnel dropped or a newer toast replaced this one: it was hidden then, and showing
        // it again would leave a toast nothing can dismiss (F-26).
        guard panel.isCurrent(toast) else {
            toast.hidePanel()
            return
        }
        guard !saved.isEmpty else {
            toast.setContent(icon: "error", title: "Couldn't receive from phone", detail: failure ?? "Transfer failed")
            toast.setButtons([])
            toast.show(autoDismiss: 8)
            return
        }
        toast.setContent(
            icon: "download_done",
            title: failure == nil ? "Saved to Downloads/Conduit" : "Partly saved to Downloads/Conduit",
            detail: failure.map { "\(saved.count) of \(p.safeNames.count) saved. \($0)" } ?? p.detail
        )
        var buttons: [HandoffToastPanel.Button] = []
        if p.actions.contains(.open) {
            buttons.append(.init(title: "Open", style: .primary) { [weak self] in
                saved.forEach { NSWorkspace.shared.open($0) }
                self?.closePanel()
            })
        }
        buttons.append(.init(title: "Reveal in Finder", style: p.actions.contains(.open) ? .tonal : .primary) {
            NSWorkspace.shared.activateFileViewerSelecting(saved)
        })
        buttons.append(.init(title: "Copy", style: .tonal) { [weak toast] in
            let pb = NSPasteboard.general
            pb.clearContents()
            pb.writeObjects(saved.map { $0 as NSURL })
            toast?.showStatus("Copied")
        })
        toast.setButtons(buttons)
        toast.show(autoDismiss: 20)
    }

    // MARK: Mac -> phone

    /// Opens an `http`/`https` URL on the phone. Returns false (with a status line) otherwise.
    @discardableResult
    func sendURL(_ raw: String) async -> Bool {
        guard let url = HandoffUrlPolicy.validated(raw) else {
            setStatus("Only http and https links can be sent to the phone")
            return false
        }
        guard let client, connected else {
            setStatus("Connect your phone first")
            return false
        }
        beginSending("Sending link…")
        defer { endSending() }
        do {
            try await Task.detached(priority: .userInitiated) {
                try await client.handoffOpenUrl(url: url.absoluteString)
            }.value
            setStatus("Link sent. Tap the notification on your phone to open it")
            return true
        } catch {
            setStatus(Self.message(for: error))
            return false
        }
    }

    /// Uploads a local file to the phone's `Download/Conduit` folder and asks the phone to open it.
    @discardableResult
    func sendFile(_ fileURL: URL) async -> Bool {
        guard fileURL.isFileURL else {
            setStatus("Drop a file or paste an http(s) link")
            return false
        }
        let values = try? fileURL.resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey])
        guard values?.isRegularFile == true else {
            setStatus("Only single files can be sent")
            return false
        }
        if let size = values?.fileSize, UInt64(size) > HandoffPlanner.maxFileBytes {
            setStatus("File is too large to send")
            return false
        }
        guard let client, connected else {
            setStatus("Connect your phone first")
            return false
        }
        let baseName = HandoffFileNames.sanitize(fileURL.lastPathComponent)
        let localPath = fileURL.path
        beginSending("Sending file…")
        defer { endSending() }
        do {
            let remote = try await Task.detached(priority: .userInitiated) { () -> String in
                // Both calls fail harmlessly when the folders already exist.
                try? await client.vfsMkdir(path: "/Download")
                try? await client.vfsMkdir(path: "/Download/Conduit")
                var candidate = baseName
                for attempt in 0..<4 {
                    let path = "/Download/Conduit/\(candidate)"
                    do {
                        _ = try await client.vfsUploadFile(localPath: localPath, remotePath: path, overwrite: false)
                        return path
                    } catch ConduitError.Conflict where attempt < 3 {
                        // Never replace a file already on the phone: add a short random suffix.
                        let ns = baseName as NSString
                        let tag = String(UInt32.random(in: 0..<0xFFFF), radix: 16)
                        let ext = ns.pathExtension
                        candidate = ext.isEmpty ? "\(ns.deletingPathExtension)-\(tag)" : "\(ns.deletingPathExtension)-\(tag).\(ext)"
                    }
                }
                throw ConduitError.Conflict
            }.value
            do {
                try await Task.detached(priority: .userInitiated) {
                    try await client.handoffOpenFile(vfsPath: remote)
                }.value
                setStatus("Sent. Tap the notification on your phone to open it")
            } catch {
                setStatus("Saved to Download/Conduit on the phone. \(Self.message(for: error))")
            }
            return true
        } catch {
            setStatus(Self.message(for: error))
            return false
        }
    }

    /// Accepts dropped files and links (or pasted text that is a link).
    func handleDrop(_ providers: [NSItemProvider]) -> Bool {
        var accepted = false
        for provider in providers {
            if provider.canLoadObject(ofClass: URL.self) {
                accepted = true
                _ = provider.loadObject(ofClass: URL.self) { [weak self] url, _ in
                    guard let url else { return }
                    Task { @MainActor [weak self] in
                        if url.isFileURL { await self?.sendFile(url) } else { await self?.sendURL(url.absoluteString) }
                    }
                }
            } else if provider.canLoadObject(ofClass: String.self) {
                accepted = true
                _ = provider.loadObject(ofClass: String.self) { [weak self] text, _ in
                    guard let text else { return }
                    Task { @MainActor [weak self] in await self?.sendURL(text) }
                }
            }
        }
        return accepted
    }

    // MARK: Helpers

    private func beginSending(_ line: String) {
        isSending = true
        setStatus(line)
    }

    private func endSending() {
        isSending = false
        onChange?()
    }

    private func setStatus(_ line: String) {
        statusLine = line
        statusClear?.cancel()
        statusClear = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 8_000_000_000)
            guard !Task.isCancelled else { return }
            self?.statusLine = nil
            self?.onChange?()
        }
        onChange?()
    }

    private func makeToast(icon: String, title: String, detail: String) -> HandoffToastPanel {
        closePanel()
        let toast = HandoffToastPanel(icon: icon, title: title, detail: detail)
        // Always hides the toast it belongs to, so an orphaned toast can still be dismissed;
        // only the current one clears the slot (F-26).
        toast.onDismiss = { [weak self, weak toast] in
            guard let toast else { return }
            toast.hidePanel()
            self?.panel.release(toast)
        }
        _ = panel.install(toast)
        return toast
    }

    private func closePanel() {
        panel.take()?.hidePanel()
    }

    /// `~/Downloads/Conduit`, created on demand.
    private static func downloadsRoot() -> URL? {
        guard let downloads = FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first else {
            return nil
        }
        let root = downloads.appendingPathComponent("Conduit", isDirectory: true)
        do {
            try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        } catch {
            return nil
        }
        return root
    }

    /// Marks a received file as downloaded so Gatekeeper treats it like a browser download.
    private static func markDownloaded(_ url: URL) {
        var values = URLResourceValues()
        values.quarantineProperties = [
            kLSQuarantineTypeKey as String: kLSQuarantineTypeOtherDownload as String,
            kLSQuarantineAgentNameKey as String: "Conduit",
        ]
        var target = url
        try? target.setResourceValues(values)
    }

    private static func message(for error: Error) -> String {
        guard let e = error as? ConduitError else { return "Could not complete the handoff" }
        switch e {
        case .NotConnected: return "Phone not connected"
        case .Timeout: return "The phone didn't answer in time"
        case .Remote(let status):
            switch status {
            case 503: return "Allow notifications for Conduit on the phone"
            case 404: return "The phone no longer has that file"
            case 403: return "The phone refused that path"
            case 507: return "The phone is out of storage"
            default: return "The phone answered with status \(status)"
            }
        case .PermissionDenied: return "Allow All Files Access for Conduit on the phone"
        case .Conflict: return "A file with that name already exists"
        case .InvalidArgument: return "That item can't be sent"
        default: return "Could not complete the handoff"
        }
    }
}

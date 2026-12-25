import AppKit
import ConduitHelpers

/// Quick Look of one phone file: a copy in a private temporary folder, deleted as soon as the
/// panel closes, shows something else, the phone changes or the app quits.
@MainActor
final class FileLook: ObservableObject {
    /// What the panel shows; it sets this to nil when it closes.
    @Published var url: URL? {
        didSet {
            if let oldValue, oldValue != url { Self.discard(oldValue) }
        }
    }

    private let jobs: FileJobs
    private var job: UUID?
    private var quitting: NSObjectProtocol?

    init(jobs: FileJobs) {
        self.jobs = jobs
    }

    /// Fetches `item` and shows it.
    func show(_ item: FileItem) {
        close()
        guard let link = jobs.currentLink else { return }
        guard let name = FilePreview.copyName(for: item) else {
            jobs.show(.init(text: item.size > FilePreview.maxBytes ? "\"\(item.name)\" is too large for Quick Look"
                                                                   : "\"\(item.name)\" can't be previewed", isError: true))
            return
        }
        cleanUpWhenQuitting()
        job = jobs.start(toPhone: false, title: item.name) { [weak self] progress in
            do {
                let copy = try await Self.fetch(item, as: name, from: link, progress: progress)
                guard let self, !Task.isCancelled, self.jobs.isCurrent(link) else { return Self.discard(copy) }
                self.url = copy
            } catch {
                if !Task.isCancelled { self?.jobs.show(.init(text: link.explain(error), isError: true)) }
            }
        }
    }

    /// Closes the panel, or stops what was on its way to it.
    func close() {
        if let job { jobs.cancel(job) }
        job = nil
        url = nil
    }

    // MARK: - The copy

    private nonisolated static var root: URL {
        FileManager.default.temporaryDirectory.appendingPathComponent("ConduitQuickLook", isDirectory: true)
    }

    /// One of these copies: not worth a place in the transfer history.
    nonisolated static func owns(_ path: String) -> Bool { path.contains("/ConduitQuickLook/") }

    private nonisolated static func fetch(_ item: FileItem, as name: String, from link: PhoneFilesLink, progress: BatchProgress) async throws -> URL {
        let folder = root.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        let copy = folder.appendingPathComponent(name)
        do {
            progress.update {
                $0.total = 1
                $0.current = item.name
            }
            if item.size <= FilePreview.smallBytes {
                let data = try await link.client.vfsReadFile(remotePath: item.path, maxBytes: UInt32(FilePreview.smallBytes))
                try data.write(to: copy)
            } else {
                try await link.download(item.path, to: copy)
            }
            HandoffController.markDownloaded(copy)
            return copy
        } catch {
            discard(copy)
            throw error
        }
    }

    private nonisolated static func discard(_ copy: URL) {
        try? FileManager.default.removeItem(at: copy.deletingLastPathComponent())
    }

    /// Before the first look: also what a crash may have left.
    private func cleanUpWhenQuitting() {
        guard quitting == nil else { return }
        try? FileManager.default.removeItem(at: Self.root)
        quitting = NotificationCenter.default.addObserver(forName: NSApplication.willTerminateNotification, object: nil, queue: nil) { _ in
            try? FileManager.default.removeItem(at: Self.root)
        }
    }
}

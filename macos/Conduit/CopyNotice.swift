import ConduitHelpers
import Foundation

/// Tells macOS how far a copy from the phone is, as a browser does for a download: Finder shows it on the icon, and
/// island apps that watch the Downloads folder show it too. Its name, its place and the numbers, nothing of what is in it.
@MainActor
final class CopyNotice {
    /// Privacy Blur is on: no name leaves Conduit either.
    static var hidesNames = false

    private let batch: BatchProgress
    private let client: ConduitClient
    /// Everything counts as this one folder: apps that watch Downloads don't look into Downloads/Conduit.
    private let folder: URL?
    private var shown: (part: CopyPart, progress: Progress)?
    private var loop: Task<Void, Never>?

    /// Begins at once. A copy that is done within a moment shows no progress.
    init(_ batch: BatchProgress, client: ConduitClient, folder: URL? = nil) {
        self.batch = batch
        self.client = client
        self.folder = folder
        loop = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .milliseconds(500))
                guard let client = self?.client else { return }
                let before = self?.shown?.part.place.path
                let (listed, isThere) = await Task.detached(priority: .utility) {
                    (client.vfsActiveTransfers(), before.map(FileManager.default.fileExists(atPath:)) ?? false)
                }.value
                if Task.isCancelled { return }
                self?.show(listed, previousArrived: isThere)
            }
        }
    }

    /// Always called at the end, with what is on this Mac now; a second call does nothing.
    func end(saved: [URL]) {
        guard let loop else { return }
        loop.cancel()
        self.loop = nil
        let place = shown?.part.place.path
        close(arrived: folder == nil ? saved.contains { $0.path == place } : !saved.isEmpty)
        guard let last = saved.last, folder != nil || !Self.hidesNames else { return }
        // What browsers post too: the Dock and island apps tell that something new is there. Once, however many came.
        DistributedNotificationCenter.default().postNotificationName(
            Notification.Name("com.apple.DownloadFileFinished"), object: (folder ?? last).path, userInfo: nil, deliverImmediately: true)
    }

    /// For the one thing copied to a place of its own.
    func end(arrived: Bool) { end(saved: arrived ? [batch.state.place].compactMap { $0 } : []) }

    private func show(_ listed: [ActiveTransferItem], previousArrived: Bool) {
        guard folder != nil || !Self.hidesNames else { return close(arrived: false) }
        let state = batch.state
        let file = state.file(in: listed, toPhone: false)
        guard let part = state.part(folder: folder, doneBytes: file?.doneBytes, totalBytes: file?.totalBytes) else { return }
        if let shown, shown.part.place != part.place || shown.part.isBytes != part.isBytes { close(arrived: previousArrived) }
        let progress = shown?.progress ?? Self.publish(part)
        shown = (part, progress)
        if progress.totalUnitCount != part.total { progress.totalUnitCount = part.total }
        if progress.completedUnitCount != part.done { progress.completedUnitCount = part.done }
    }

    private func close(arrived: Bool) {
        guard let (part, progress) = shown else { return }
        shown = nil
        if arrived { progress.completedUnitCount = part.total }
        progress.unpublish()
    }

    private static func publish(_ part: CopyPart) -> Progress {
        let progress = Progress(parent: nil, userInfo: nil)
        // With this kind the units are read as bytes.
        if part.isBytes { progress.kind = .file }
        progress.totalUnitCount = part.total
        progress.isCancellable = false
        progress.isPausable = false
        // Before `publish`: set later, they reach nobody.
        progress.setUserInfoObject(Progress.FileOperationKind.downloading.rawValue, forKey: .fileOperationKindKey)
        progress.setUserInfoObject(part.place as NSURL, forKey: .fileURLKey)
        progress.publish()
        return progress
    }
}

extension BatchProgress.State {
    /// The file being copied now, in the core's list.
    func file(in listed: [ActiveTransferItem], toPhone: Bool) -> ActiveTransferItem? {
        listed.first { $0.state == .running && $0.name == current && ($0.direction == .toPhone) == toPhone }
    }
}

extension ActiveTransferItem {
    /// 0 to 1.
    var part: Double { totalBytes == 0 ? 0 : Double(doneBytes) / Double(totalBytes) }
}

import ConduitHelpers
import Foundation

/// Tells macOS how far a copy from the phone is, as a browser does for a download: Finder shows it on the icon, and
/// island apps that watch the Downloads folder show it too. The place and the numbers only.
@MainActor
final class CopyNotice {
    private static let units: Int64 = 1000

    private let batch: BatchProgress
    private let client: ConduitClient
    private var place: URL?
    private var shown: Progress?
    private var loop: Task<Void, Never>?

    init(_ batch: BatchProgress, client: ConduitClient) {
        self.batch = batch
        self.client = client
    }

    /// `place` is the file it becomes, or the folder everything goes into. A copy that is done at once shows no progress.
    func begin(at place: URL) {
        self.place = place
        loop = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .milliseconds(500))
                guard let client = self?.client else { return }
                let listed = await Task.detached(priority: .utility) { client.vfsActiveTransfers() }.value
                if Task.isCancelled { return }
                self?.show(listed)
            }
        }
    }

    /// Always called at the end; a second call does nothing.
    func end(arrived: Bool) {
        loop?.cancel()
        loop = nil
        if arrived { shown?.completedUnitCount = Self.units }
        shown?.unpublish()
        shown = nil
        guard arrived, let place else { return }
        self.place = nil
        // What browsers post too: the Dock and island apps tell that something new is there.
        DistributedNotificationCenter.default().postNotificationName(
            Notification.Name("com.apple.DownloadFileFinished"), object: place.path, userInfo: nil, deliverImmediately: true)
    }

    private func show(_ listed: [ActiveTransferItem]) {
        let state = batch.state
        guard state.total > 0, let place else { return }
        let fraction = state.fraction(part: state.file(in: listed, toPhone: false)?.part ?? 0)
        let progress = shown ?? Self.publish(at: place)
        shown = progress
        // Complete only once it has its name.
        let done = min(Int64(fraction * Double(Self.units)), Self.units - 1)
        if progress.completedUnitCount != done { progress.completedUnitCount = done }
    }

    private static func publish(at place: URL) -> Progress {
        let progress = Progress(parent: nil, userInfo: nil)
        progress.kind = .file
        progress.totalUnitCount = units
        progress.isCancellable = false
        progress.isPausable = false
        // Before `publish`: set later, they reach nobody.
        progress.setUserInfoObject(Progress.FileOperationKind.downloading.rawValue, forKey: .fileOperationKindKey)
        progress.setUserInfoObject(place as NSURL, forKey: .fileURLKey)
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

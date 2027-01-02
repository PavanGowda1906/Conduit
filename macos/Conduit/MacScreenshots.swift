import AppKit
import ConduitHelpers

/// Notices screenshots taken on this Mac while a phone window is open (`FreshScreenshot`). Spotlight knows them, wherever
/// the user keeps them; the file itself is opened only by a ⌘V.
@MainActor
final class MacScreenshots {
    /// Whether ⌘V would send one now.
    var onChange: ((Bool) -> Void)?
    private var fresh: FreshScreenshot? {
        didSet { if (fresh == nil) != (oldValue == nil) { onChange?(fresh != nil) } }
    }
    private var query: NSMetadataQuery?
    private var observer: NSObjectProtocol?
    private var expiry: Task<Void, Never>?

    func watch(_ on: Bool) {
        guard on != (query != nil) else { return }
        guard on else {
            query?.stop()
            observer.map(NotificationCenter.default.removeObserver)
            (query, observer, fresh) = (nil, nil, nil)
            expiry?.cancel()
            return
        }
        let query = NSMetadataQuery()
        query.predicate = NSPredicate(format: "kMDItemIsScreenCapture == 1 AND %K >= %@", NSMetadataItemFSCreationDateKey, Date() as NSDate)
        query.searchScopes = [NSMetadataQueryUserHomeScope]
        observer = NotificationCenter.default.addObserver(forName: .NSMetadataQueryDidUpdate, object: query, queue: .main) { [weak self] note in
            let files = (note.userInfo?[NSMetadataQueryUpdateAddedItemsKey] as? [NSMetadataItem] ?? []).compactMap { item -> (URL, Date)? in
                guard let path = item.value(forAttribute: NSMetadataItemPathKey) as? String,
                      let taken = item.value(forAttribute: NSMetadataItemFSCreationDateKey) as? Date else { return nil }
                return (URL(fileURLWithPath: path), taken)
            }
            MainActor.assumeIsolated { self?.found(files) }
        }
        self.query = query
        query.start()
    }

    /// The one ⌘V sends now, if any. It is used up by that.
    func take() -> URL? {
        defer { fresh = nil }
        return fresh.flatMap { $0.counts(changeCount: NSPasteboard.general.changeCount) ? $0.file : nil }
    }

    private func found(_ files: [(URL, Date)]) {
        // A recording has the same mark.
        guard let (file, taken) = files.filter({ HandOver.isPicture($0.0.lastPathComponent) }).max(by: { $0.1 < $1.1 }) else { return }
        fresh = FreshScreenshot(file: file, taken: taken, changeCount: NSPasteboard.general.changeCount)
        expiry?.cancel()
        expiry = Task { [weak self] in
            // Often: until it is seen, a ⌘V for a text copied since then would find nothing.
            while let fresh = self?.fresh, fresh.counts(changeCount: NSPasteboard.general.changeCount) {
                do { try await Task.sleep(for: .milliseconds(80)) } catch { return }
            }
            self?.fresh = nil
        }
    }
}

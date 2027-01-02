import ConduitHelpers
import Foundation

/// "Save new photos and screenshots by itself": each one also goes into Pictures › Conduit, one after the other, in
/// its original file. Nothing there is replaced, and nothing is ever deleted, here or on the phone.
@MainActor
final class PictureKeeper {
    private struct Order {
        let picture: ScreenshotInfo
        let report: @MainActor (String) -> Void
    }

    private var queue: Task<Void, Never>?
    /// Cut off when the phone went away: fetched once it is back.
    private var waiting: [Order] = []
    private static let mostWaiting = 500

    /// `report` gets a few words on how it went.
    func keep(_ picture: ScreenshotInfo, from client: ConduitClient, isConnected: @escaping @MainActor () -> Bool,
              report: @escaping @MainActor (String) -> Void) {
        let before = queue
        queue = Task { [weak self] in
            await before?.value
            do {
                try await Task.detached(priority: .utility) { try await Self.save(picture, from: client) }.value
                report("Saved to Pictures")
            } catch {
                guard let self, (error as? ConduitError) == .NotConnected || !isConnected(), waiting.count < Self.mostWaiting else {
                    return report("Could not save it to Pictures")
                }
                waiting.append(Order(picture: picture, report: report))
                report("Saved once the phone is back")
            }
        }
    }

    func phoneIsBack(_ client: ConduitClient, isConnected: @escaping @MainActor () -> Bool) {
        let orders = waiting
        waiting = []
        for order in orders { keep(order.picture, from: client, isConnected: isConnected, report: order.report) }
    }

    /// Another phone: what waits is on the last one.
    func forget() { waiting = [] }

    private nonisolated static func save(_ picture: ScreenshotInfo, from client: ConduitClient) async throws {
        let files = FileManager.default
        let folder = try files.url(for: .picturesDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
            .appendingPathComponent(HandoffDestination.folderName, isDirectory: true)
        try files.createDirectory(at: folder, withIntermediateDirectories: true)
        let name = HandoffFileNames.screenshotName(picture.name, mime: picture.mime)
        let place = NewPicture.place(in: folder, name: name, bytes: picture.sizeBytes) { url in
            (try? files.attributesOfItem(atPath: url.path)[.size] as? NSNumber)?.uint64Value
        }
        switch place {
        case .alreadyThere: return
        case .none: throw CocoaError(.fileWriteFileExists)
        case .new(let file):
            _ = try await client.vfsDownloadQuietly(remotePath: picture.vfsPath, localPath: file.path)
            HandoffController.markDownloaded(file)
        }
    }
}

import AppKit
import ConduitHelpers
import ImageIO

/// Small pictures of photos and videos, asked for by the cells on screen only, a few at a time,
/// newest first. In memory only, up to `ThumbBudget.bytes`.
@MainActor
final class FileThumbs: ObservableObject {
    /// Changes when pictures that could not be had may be asked for again.
    @Published private(set) var epoch = 0

    private struct Held {
        let image: CGImage
        var used: UInt64
    }

    typealias Fetch = @Sendable (FileThumbKey, ConduitClient) async -> Result<CGImage, Error>

    private let fetch: Fetch
    private var client: ConduitClient?
    private var held: [FileThumbKey: Held] = [:]
    private var bytes = 0
    private var clock: UInt64 = 0
    private var failed: Set<FileThumbKey> = []
    private var queue = ThumbQueue<FileThumbKey>(limit: 4)
    private var waiting: [FileThumbKey: [UUID: CheckedContinuation<CGImage?, Never>]] = [:]

    init(fetch: @escaping Fetch = FileThumbs.fetch) {
        self.fetch = fetch
    }

    func attach(_ client: ConduitClient) {
        clear()
        self.client = client
    }

    func detach() {
        clear()
        client = nil
    }

    /// The phone is back: what failed may work now.
    func sessionStarted() {
        failed = []
        epoch += 1
    }

    private func clear() {
        held = [:]
        bytes = 0
        failed = []
        queue.clear()
        let all = waiting
        waiting = [:]
        all.values.forEach { $0.values.forEach { $0.resume(returning: nil) } }
        epoch += 1
    }

    /// What is in memory, without asking the phone.
    func ready(_ key: FileThumbKey) -> CGImage? { held[key]?.image }

    /// The picture, or nil when there is none or the cell went away (its task was cancelled).
    func image(for key: FileThumbKey) async -> CGImage? {
        if held[key] != nil {
            clock += 1
            held[key]?.used = clock
            return held[key]?.image
        }
        guard client != nil, !failed.contains(key), !Task.isCancelled else { return nil }
        let ticket = UUID()
        return await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                waiting[key, default: [:]][ticket] = continuation
                queue.want(key)
                pump()
            }
        } onCancel: {
            Task { @MainActor [weak self] in self?.gaveUp(key, ticket) }
        }
    }

    private func gaveUp(_ key: FileThumbKey, _ ticket: UUID) {
        guard let continuation = waiting[key]?.removeValue(forKey: ticket) else { return }
        if waiting[key]?.isEmpty == true { waiting[key] = nil }
        queue.drop(key)
        continuation.resume(returning: nil)
    }

    private func pump() {
        guard let client else { return }
        while let key = queue.next() {
            Task { [weak self, fetch] in
                let result = await fetch(key, client)
                self?.finished(key, result, from: client)
            }
        }
    }

    private func finished(_ key: FileThumbKey, _ result: Result<CGImage, Error>, from client: ConduitClient) {
        // Another phone since: `clear` already answered everybody.
        guard client === self.client else { return }
        queue.finished(key)
        switch result {
        case .success(let image):
            clock += 1
            if held.updateValue(Held(image: image, used: clock), forKey: key) == nil { bytes += Self.cost(image) }
            if bytes > ThumbBudget.bytes {
                for old in ThumbBudget.evict(held.map { (key: $0.key, used: $0.value.used, bytes: Self.cost($0.value.image)) }) {
                    if let gone = held.removeValue(forKey: old) { bytes -= Self.cost(gone.image) }
                }
            }
        case .failure(let error):
            // A lost link says nothing about the picture.
            switch error {
            case ConduitError.NotConnected, ConduitError.Timeout, ConduitError.Transport: break
            default: failed.insert(key)
            }
        }
        waiting.removeValue(forKey: key)?.values.forEach { $0.resume(returning: try? result.get()) }
        pump()
    }

    private static func cost(_ image: CGImage) -> Int { image.bytesPerRow * image.height }

    nonisolated static func fetch(_ key: FileThumbKey, from client: ConduitClient) async -> Result<CGImage, Error> {
        do {
            let thumb = try await client.mediaThumbnail(path: key.path, maxPx: key.px)
            guard let image = decode(thumb.bytes, px: Int(key.px)) else { return .failure(CocoaError(.fileReadCorruptFile)) }
            return .success(image)
        } catch {
            return .failure(error)
        }
    }

    /// Drawn now, off the main thread, and never larger than asked for.
    private nonisolated static func decode(_ data: Data, px: Int) -> CGImage? {
        guard let source = CGImageSourceCreateWithData(data as CFData, [kCGImageSourceShouldCache: false] as CFDictionary) else { return nil }
        return CGImageSourceCreateThumbnailAtIndex(source, 0, [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true,
            kCGImageSourceThumbnailMaxPixelSize: px,
        ] as CFDictionary)
    }
}

import AppKit
import ConduitHelpers
import ImageIO

/// Extracts a Monet seed from the Mac's desktop picture. Re-checks only on events that can come
/// with a wallpaper change (Space switch, display change, app activation, the desktop's own
/// change notification); there is no polling. Unchanged files are skipped by path + modification date.
@MainActor
final class WallpaperThemeSource: ObservableObject {
    enum Status: Equatable {
        case idle
        case reading
        case ready(fileName: String)
        case failed(String)
    }

    @Published private(set) var seed: MonetSeedExtractor.Seed?
    @Published private(set) var status: Status = .idle

    private var observers: [(NotificationCenter, NSObjectProtocol)] = []
    private var lastKey: String?
    private var task: Task<Void, Never>?

    var isRunning: Bool { !observers.isEmpty }

    func start() {
        guard observers.isEmpty else { return }
        let onEvent: @Sendable (Notification) -> Void = { [weak self] _ in
            MainActor.assumeIsolated { self?.refresh() }
        }
        let workspace = NSWorkspace.shared.notificationCenter
        observers.append((workspace, workspace.addObserver(
            forName: NSWorkspace.activeSpaceDidChangeNotification, object: nil, queue: .main, using: onEvent)))
        observers.append((NotificationCenter.default, NotificationCenter.default.addObserver(
            forName: NSApplication.didChangeScreenParametersNotification, object: nil, queue: .main, using: onEvent)))
        observers.append((NotificationCenter.default, NotificationCenter.default.addObserver(
            forName: NSApplication.didBecomeActiveNotification, object: nil, queue: .main, using: onEvent)))
        // Posted by the Dock when the desktop picture changes (undocumented, harmless if absent).
        let distributed = DistributedNotificationCenter.default()
        observers.append((distributed, distributed.addObserver(
            forName: Notification.Name("com.apple.desktop"), object: "BackgroundChanged", queue: .main, using: onEvent)))
        refresh()
    }

    func stop() {
        for (center, token) in observers { center.removeObserver(token) }
        observers.removeAll()
        task?.cancel()
        task = nil
        lastKey = nil
        status = .idle
    }

    /// Re-reads the wallpaper if its file or modification date changed.
    func refresh(force: Bool = false) {
        guard let screen = NSScreen.main ?? NSScreen.screens.first,
              let url = NSWorkspace.shared.desktopImageURL(for: screen) else {
            status = .failed("macOS didn't report a desktop picture")
            return
        }
        let modified = (try? url.resourceValues(forKeys: [.contentModificationDateKey]))?.contentModificationDate
        let key = "\(url.path)|\(modified?.timeIntervalSince1970 ?? 0)"
        guard force || key != lastKey else { return }
        lastKey = key
        if seed == nil { status = .reading }
        task?.cancel()
        task = Task.detached(priority: .utility) { [weak self] in
            let result = Self.extractSeed(from: url)
            await MainActor.run {
                guard let self, !Task.isCancelled else { return }
                switch result {
                case .success(let seed):
                    self.seed = seed
                    self.status = .ready(fileName: url.deletingPathExtension().lastPathComponent)
                case .failure(let message):
                    self.status = .failed(message.text)
                }
            }
        }
    }

    private struct Failure: Error { let text: String }

    nonisolated private static func extractSeed(from url: URL) -> Result<MonetSeedExtractor.Seed, Failure> {
        var isDir: ObjCBool = false
        guard FileManager.default.fileExists(atPath: url.path, isDirectory: &isDir) else {
            // macOS keeps showing a cached copy after the file is moved or deleted, but only the
            // original file is readable here.
            return .failure(Failure(text: "Your desktop picture (\(url.lastPathComponent)) was moved or deleted, so Conduit can't read its colors. Choose the wallpaper again in System Settings › Wallpaper, then tap Re-read"))
        }
        if isDir.boolValue {
            return .failure(Failure(text: "Rotating wallpaper folders aren't supported; pick a single picture"))
        }
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceThumbnailMaxPixelSize: 96,
            kCGImageSourceShouldCacheImmediately: true,
        ]
        guard let source = CGImageSourceCreateWithURL(url as CFURL, nil),
              let thumb = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary) else {
            return .failure(Failure(text: "Couldn't read the desktop picture"))
        }
        guard let seed = MonetSeedExtractor.seed(from: thumb) else {
            return .failure(Failure(text: "Wallpaper has too little color to pick a seed"))
        }
        return .success(seed)
    }
}

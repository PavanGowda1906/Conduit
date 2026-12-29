import AppKit
import ImageIO
import ConduitHelpers
import ConduitScrcpy

/// Phone app catalog with launcher icons cached on disk under
/// `~/Library/Application Support/Conduit/AppIcons/<device>/<package>.png`.
///
/// Each icon file's modification date is set to the app's `lastUpdateMs`, so an app update on the
/// phone invalidates exactly that icon. Device and package names are sanitized / validated before
/// they become path components. All disk I/O runs off the main actor.
@MainActor
final class AppCatalogStore {
    private(set) var apps: [AppInfo] = [] {
        didSet { appsVersion &+= 1 }
    }
    /// Bumped whenever `apps` is replaced; keys the Apps tab's filtered list (Task 12).
    private(set) var appsVersion: UInt64 = 0
    private(set) var icons: [String: NSImage] = [:]
    /// Of apps that send alerts and can't be opened, such as parts of the system. Memory only.
    private var otherIcons: [String: NSImage] = [:]
    private var askedFor: Set<String> = []
    private(set) var isLoading = false
    private(set) var lastError: String?
    /// `apps` came from a request that included preinstalled (system) apps.
    private(set) var includesSystemApps = false
    var onChange: (() -> Void)?

    static let iconBatchSize = 24

    private var client: ConduitClient?
    private var loadTask: Task<Void, Never>?
    /// Only the latest load may set `lastError` / `isLoading` (R-42).
    private var loads = LatestRequest()

    func attach(_ client: ConduitClient) {
        self.client = client
    }

    /// The client was shut down (R-01): cancel its subscriptions and let go of it.
    func detach() {
        if loadTask != nil {
            loads.invalidate()
            loadTask?.cancel()
            loadTask = nil
            isLoading = false
            onChange?()
        }
        client = nil
        // The next client may be another phone's.
        otherIcons = [:]
        askedFor = []
        guard !apps.isEmpty else { return }
        apps = []
        icons = [:]
        includesSystemApps = false
        onChange?()
    }

    /// Whether `package` can be opened on the phone, `nil` when it does not say. An app newer than the list
    /// is asked for, and then the list is loaded again.
    func lists(_ package: String, device: String?) async -> Bool? {
        if apps.contains(where: { $0.package == package }) { return true }
        guard let client, let now = try? await client.listApps(includeSystem: true), self.client === client else { return nil }
        let found = now.contains { $0.package == package }
        if found, !isLoading { refresh(device: device) }
        return found
    }

    func icon(of package: String) -> NSImage? { icons[package] ?? otherIcons[package] }

    /// Asks the phone for an icon that is not known, once for each app.
    func fetchIcon(of package: String) async -> NSImage? {
        guard AndroidName.isValidPackage(package), let client, askedFor.insert(package).inserted,
              let fetched = try? await client.fetchAppIcons(packages: [package]) else { return icon(of: package) }
        let decoded = await Self.decode(fetched.map { ($0.package, $0.pngBytes) })
        guard self.client === client else { return nil }
        for (name, image) in decoded where icons[name] == nil { otherIcons[name] = image.nsImage }
        return icon(of: package)
    }

    /// Loads the app list, then icons: disk cache first, missing or stale ones from the phone in
    /// batches of 24. A refresh already in flight is replaced. The list has every launchable app,
    /// user and system (Settings, File Manager, Camera, ...), unless `includeSystem` is false.
    func refresh(device: String?, includeSystem: Bool = true) {
        guard let client else { return }
        loadTask?.cancel()
        isLoading = true
        lastError = nil
        onChange?()
        let dir = Self.cacheDirectory(device: device)
        let token = loads.begin()
        loadTask = Task { [weak self] in
            do {
                let list = try await client.listApps(includeSystem: includeSystem)
                guard let self, !Task.isCancelled, self.loads.isCurrent(token) else { return }
                self.apps = list
                self.includesSystemApps = includeSystem
                let packages = Set(list.map(\.package))
                self.icons = self.icons.filter { key, _ in packages.contains(key) }
                self.onChange?()
                await self.loadIcons(for: list, client: client, dir: dir, token: token)
            } catch {
                // R-42: a replaced load's failure must not land over the new load's state.
                guard let self, !Task.isCancelled, self.loads.isCurrent(token) else { return }
                self.lastError = Self.message(for: error)
            }
            guard let self, !Task.isCancelled, self.loads.isCurrent(token) else { return }
            self.isLoading = false
            self.onChange?()
        }
    }

    private func loadIcons(for list: [AppInfo], client: ConduitClient, dir: URL?, token: UInt64) async {
        let valid = list.filter { AndroidName.isValidPackage($0.package) }
        // Read and decode off the main actor (Task 12); only the dictionary merge runs here.
        let cached = await Self.readCached(valid, dir: dir)
        guard !Task.isCancelled, loads.isCurrent(token) else { return }
        for (pkg, image) in cached.images { icons[pkg] = image.nsImage }
        if !cached.images.isEmpty { onChange?() }
        let missing = valid.filter { cached.packages.contains($0.package) == false }
        let stamps = Dictionary(valid.map { ($0.package, $0.lastUpdateMs) }, uniquingKeysWith: { a, _ in a })
        var start = 0
        while start < missing.count, !Task.isCancelled {
            let batch = missing[start..<min(start + Self.iconBatchSize, missing.count)].map(\.package)
            start += Self.iconBatchSize
            do {
                let fetched = try await client.fetchAppIcons(packages: batch)
                guard !Task.isCancelled else { return }
                let decoded = await Self.decode(fetched.map { ($0.package, $0.pngBytes) })
                guard !Task.isCancelled, loads.isCurrent(token) else { return }
                for (pkg, image) in decoded { icons[pkg] = image.nsImage }
                onChange?()
                await Self.writeCache(fetched, stamps: stamps, dir: dir)
            } catch {
                guard !Task.isCancelled, loads.isCurrent(token) else { return }
                lastError = Self.message(for: error)
                return
            }
        }
    }

    // MARK: Disk cache (nonisolated, off the main actor)

    /// `[A-Za-z0-9._-]` only, at most 64 characters; never `.` / `..` / empty.
    nonisolated static func sanitizedDeviceName(_ raw: String?) -> String {
        let allowed = Set("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789._-")
        let mapped = String((raw ?? "").map { allowed.contains($0) ? $0 : "_" }.prefix(64))
        let trimmed = mapped.trimmingCharacters(in: CharacterSet(charactersIn: "."))
        return trimmed.isEmpty ? "device" : trimmed
    }

    nonisolated static func cacheDirectory(device: String?) -> URL? {
        guard let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first else {
            return nil
        }
        return AppIconCache.root(appSupport: base)
            .appendingPathComponent(sanitizedDeviceName(device), isDirectory: true)
    }

    /// `nil` unless `package` passes the Android package grammar (no `/`, no `..`).
    nonisolated static func iconURL(package: String, in dir: URL) -> URL? {
        guard AndroidName.isValidPackage(package) else { return nil }
        let url = dir.appendingPathComponent(package + ".png", isDirectory: false)
        guard url.deletingLastPathComponent().standardizedFileURL == dir.standardizedFileURL else { return nil }
        return url
    }

    nonisolated static func isPNG(_ data: Data) -> Bool {
        let magic: [UInt8] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]
        return data.count >= magic.count && data.count <= 128 * 1024 && Array(data.prefix(magic.count)) == magic
    }

    nonisolated private static func stampDate(_ ms: Int64) -> Date {
        Date(timeIntervalSince1970: TimeInterval(ms) / 1000)
    }

    /// A launcher icon decoded off the main actor. `CGImage` is immutable and thread-safe; the
    /// `NSImage` wrapper is made on the main actor.
    struct DecodedIcon: @unchecked Sendable {
        let cgImage: CGImage
        @MainActor var nsImage: NSImage {
            NSImage(cgImage: cgImage, size: NSSize(width: cgImage.width, height: cgImage.height))
        }
    }

    /// Decodes PNG bytes into bitmaps now (not lazily at first draw), off the main actor.
    nonisolated static func decode(_ items: [(String, Data)]) async -> [String: DecodedIcon] {
        guard !items.isEmpty else { return [:] }
        return await Task.detached(priority: .utility) {
            var out: [String: DecodedIcon] = [:]
            for (pkg, data) in items {
                if let image = decodePNG(data) { out[pkg] = DecodedIcon(cgImage: image) }
            }
            return out
        }.value
    }

    nonisolated private static func decodePNG(_ data: Data) -> CGImage? {
        guard isPNG(data), let source = CGImageSourceCreateWithData(data as CFData, nil) else { return nil }
        let options = [kCGImageSourceShouldCacheImmediately: true] as CFDictionary
        return CGImageSourceCreateImageAtIndex(source, 0, options)
    }

    nonisolated private static func readCached(_ apps: [AppInfo], dir: URL?) async
        -> (images: [String: DecodedIcon], packages: Set<String>)
    {
        guard let dir else { return ([:], []) }
        return await Task.detached(priority: .utility) {
            var out: [String: DecodedIcon] = [:]
            var found: Set<String> = []
            let fm = FileManager.default
            for app in apps {
                guard let url = iconURL(package: app.package, in: dir),
                      let attrs = try? fm.attributesOfItem(atPath: url.path),
                      let mtime = attrs[.modificationDate] as? Date,
                      abs(mtime.timeIntervalSince(stampDate(app.lastUpdateMs))) < 1,
                      let data = try? Data(contentsOf: url), isPNG(data) else { continue }
                found.insert(app.package)
                if let image = decodePNG(data) { out[app.package] = DecodedIcon(cgImage: image) }
            }
            return (out, found)
        }.value
    }

    nonisolated private static func writeCache(_ icons: [AppIconData], stamps: [String: Int64], dir: URL?) async {
        guard let dir, !icons.isEmpty else { return }
        await Task.detached(priority: .utility) {
            let fm = FileManager.default
            do {
                try fm.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
            } catch {
                return
            }
            for icon in icons where isPNG(icon.pngBytes) {
                guard let url = iconURL(package: icon.package, in: dir), let stamp = stamps[icon.package] else { continue }
                do {
                    try icon.pngBytes.write(to: url, options: .atomic)
                    try fm.setAttributes([.modificationDate: stampDate(stamp)], ofItemAtPath: url.path)
                } catch {
                    // A cache write failure only means the icon is fetched again next time.
                    try? fm.removeItem(at: url)
                }
            }
        }.value
    }

    private static func message(for error: Error) -> String {
        guard let e = error as? ConduitError else { return error.localizedDescription }
        switch e {
        case .NotConnected: return "Phone not connected"
        case .Timeout: return "Phone did not answer"
        case .Remote(let status): return status == 404 ? "Update the Conduit app on the phone" : "Phone error \(status)"
        default: return "Could not load phone apps"
        }
    }
}

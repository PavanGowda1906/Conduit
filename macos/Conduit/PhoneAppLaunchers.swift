import AppKit
import ConduitHelpers
import ConduitScrcpy
import CoreServices

/// Phone apps among the Mac's own ones (`PhoneAppBundle`): makes and removes them, and opens the app's window when one is
/// clicked, also when Conduit was not running or the phone is not connected yet.
@MainActor
final class PhoneAppLaunchers {
    struct Surroundings {
        /// Nil while the Keychain is still being read, right after Conduit started.
        var isPaired: () -> Bool?
        /// Starts connecting when nothing does; true once the phone is there.
        var connect: () -> Bool
        /// The phone is there, and still no way to its screen will come by itself.
        var hasNoWay: () -> Bool
        /// What the phone calls the app; nil while its list is not there.
        var label: (_ package: String) -> String?
        var icon: (_ package: String) async -> NSImage?
        /// Without asking the phone.
        var knownIcon: (_ package: String) -> NSImage?
        /// Nil when the phone does not say.
        var isOnPhone: (_ package: String) async -> Bool?
        var say: (_ icon: String, _ title: String, _ detail: String, _ seconds: Double) -> Void
    }

    var surroundings: Surroundings?
    var onChange: (() -> Void)?
    /// Where each one is now.
    private(set) var places: [String: URL] = [:]
    private(set) var busy: Set<String> = []

    private let library: AppLibrary
    private let windows: AppWindowController
    private let folder: URL?
    private var waiting: [String: Task<Void, Never>] = [:]
    /// Opened by a click outside Conduit: nobody looks at the Apps page for what went wrong.
    private var fromOutside: Set<String> = []

    /// How long a click waits for a phone that is on its way.
    private static let patience: TimeInterval = 25

    init(library: AppLibrary, windows: AppWindowController,
         applications: URL? = FileManager.default.urls(for: .applicationDirectory, in: .userDomainMask).first) {
        self.library = library
        self.windows = windows
        folder = applications.map(PhoneAppBundle.folder)
        windows.onProblem = { [weak self] in self?.problem($0, $1) }
        library.onMacAppsGone = { [weak self] in self?.delete($0) }
    }

    func isOnMac(_ package: String) -> Bool { places[package] != nil && library.isOnMac(package) }

    // MARK: Making and removing

    /// Looks where they are, and tells them where Conduit is now. The user may have moved one, or put it in the Trash.
    func refresh() {
        guard let folder else { return }
        let (known, conduit) = (library.allMacApps, Self.conduit)
        guard !known.isEmpty else { return }
        Task {
            let found = await Task.detached(priority: .utility) {
                var found = PhoneAppBundle.all(in: folder)
                for package in known where found[package] == nil {
                    guard let place = NSWorkspace.shared.urlForApplication(withBundleIdentifier: PhoneAppBundle.bundleId(package)),
                          !place.pathComponents.contains(".Trash"), PhoneAppBundle.read(place)?.package == package else { continue }
                    found[package] = place
                }
                if let conduit { for (_, place) in found { try? PhoneAppBundle.refresh(place, conduit: conduit) } }
                return found
            }.value
            guard busy.isEmpty else { return }
            library.keepMacApps(Set(found.keys), of: known)
            guard found != places else { return }
            places = found
            onChange?()
        }
    }

    /// Nil when it worked, else what went wrong.
    func add(package: String, label: String) async -> String? {
        guard let folder, AndroidName.isValidPackage(package), busy.insert(package).inserted else { return nil }
        onChange?()
        defer {
            busy.remove(package)
            onChange?()
        }
        let picture = await surroundings?.icon(package)
        let icon = picture?.cgImage(forProposedRect: nil, context: nil, hints: nil).map(AppCatalogStore.DecodedIcon.init)
        let conduit = Self.conduit ?? ""
        _ = await windowIcon(package)
        let made = await Task.detached(priority: .userInitiated) { () -> Result<URL, any Error> in
            Result {
                let place = try PhoneAppBundle.write(.init(package: package, label: label), icns: icon.flatMap { PhoneAppIconTile.icns($0.cgImage) },
                                                     conduit: conduit, into: folder)
                LSRegisterURL(place as CFURL, true)
                return place
            }
        }.value
        switch made {
        case .success(let place):
            places[package] = place
            library.setOnMac(package, true)
            return nil
        case .failure(let error):
            return "\(label) couldn't be added to this Mac's apps: \(error.localizedDescription)"
        }
    }

    func remove(package: String) {
        library.setOnMac(package, false)
        // It stays while another phone of yours has it here too.
        if !library.allMacApps.contains(package) { delete([package]) }
    }

    func showInFinder(package: String) {
        guard let place = places[package] else { return }
        NSWorkspace.shared.activateFileViewerSelecting([place])
    }

    private func delete(_ packages: Set<String>) {
        guard let folder else { return }
        let known = places.filter { packages.contains($0.key) }
        for package in packages { places[package] = nil }
        onChange?()
        Task.detached(priority: .utility) {
            let found = PhoneAppBundle.all(in: folder).filter { packages.contains($0.key) }
            for (package, place) in found.merging(known, uniquingKeysWith: { a, _ in a }) {
                try? PhoneAppBundle.remove(place, package: package)
            }
            PhoneAppBundle.tidy(folder)
        }
    }

    /// Nil while macOS runs it from a hidden copy (just downloaded, not moved yet): that place is gone the next time.
    private static var conduit: String? {
        let path = Bundle.main.bundlePath
        return path.hasSuffix(".app") && !path.contains("/AppTranslocation/") ? path : nil
    }

    /// A folder with the icon that the app's window gets in the Dock, instead of scrcpy's own for every app. The window waits
    /// for it, so the phone is not asked: what is at hand now, else the last one.
    func windowIcon(_ package: String) async -> URL? {
        let icon = surroundings?.knownIcon(package)?.cgImage(forProposedRect: nil, context: nil, hints: nil).map(AppCatalogStore.DecodedIcon.init)
        return await Task.detached(priority: .userInitiated) { () -> URL? in
            guard let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first,
                  let folder = AppIconCache.windowIcon(appSupport: support, package: package) else { return nil }
            guard let icon, let png = PhoneAppIconTile.png(icon.cgImage, side: 256) else {
                return FileManager.default.fileExists(atPath: folder.appendingPathComponent("scrcpy.png").path) ? folder : nil
            }
            do {
                try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
                // scrcpy shows the second one when the phone goes away.
                for name in ["scrcpy.png", "disconnected.png"] { try png.write(to: folder.appendingPathComponent(name), options: .atomic) }
                return folder
            } catch { return nil }
        }.value
    }

    // MARK: Opening

    /// Files handed to Conduit; any that is not one of these apps' own does nothing.
    func open(_ files: [URL]) {
        for file in files.prefix(20) {
            Task {
                guard let app = await Task.detached(operation: { PhoneAppBundle.opened(by: file) }).value else { return }
                guard library.allMacApps.contains(app.package) else {
                    return say("\(app.label) didn't open", "This icon belongs to a phone that is no longer paired. Add the app again on Conduit's Apps page.")
                }
                open(app)
            }
        }
    }

    private func open(_ app: PhoneAppBundle.Note) {
        let package = app.package
        if windows.isOpen(package) { return windows.bringToFront(package) }
        guard waiting[package] == nil else { return }
        waiting[package] = Task {
            defer { waiting[package] = nil }
            let name = surroundings?.label(package) ?? app.label
            guard await phoneIsThere(for: name) else { return }
            if await surroundings?.isOnPhone(package) == false {
                return say("\(name) isn't on this phone", "It may have been removed, or it is on another phone of yours.")
            }
            library.noteOpened(package)
            fromOutside.insert(package)
            windows.open(package: package, label: surroundings?.label(package) ?? name)
        }
    }

    private func phoneIsThere(for name: String) async -> Bool {
        let start = Date()
        var connected: Date?
        var told = false
        while AdbTarget.shared.streamingSerial == nil {
            guard let surroundings else { return false }
            let isPaired = surroundings.isPaired()
            if isPaired == false {
                say("\(name) didn't open", "Pair your phone with Conduit first.")
                return false
            }
            let isConnected = isPaired == true && surroundings.connect()
            let waited = Date().timeIntervalSince(start)
            connected = isConnected ? connected ?? Date() : nil
            // The cable may show a moment after the phone.
            if let connected, Date().timeIntervalSince(connected) > 4, surroundings.hasNoWay() {
                say("\(name) didn't open", "Plug in the cable, or turn on Screen over Wi-Fi in Settings.")
                return false
            }
            if waited > Self.patience {
                say("\(name) didn't open", isConnected ? "The way to the phone's screen isn't ready. Plug in the cable, or try again in a moment."
                    : "Your phone isn't connected. Plug in the cable, or bring it to the same Wi-Fi.")
                return false
            }
            if waited > 1.2, !told {
                told = true
                surroundings.say("open_in_new", "Opening \(name)…", "Waiting for your phone", Self.patience)
            }
            try? await Task.sleep(for: .milliseconds(250))
        }
        if told { surroundings?.say("open_in_new", "Opening \(name)…", "", 2) }
        return true
    }

    private func problem(_ package: String, _ message: String) {
        guard fromOutside.remove(package) != nil else { return }
        surroundings?.say("warning", "Something went wrong", message, 8)
    }

    private func say(_ title: String, _ detail: String) { surroundings?.say("warning", title, detail, 8) }
}

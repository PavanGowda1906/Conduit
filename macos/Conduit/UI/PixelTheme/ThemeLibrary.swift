import AppKit
import ConduitHelpers
import Foundation

// MARK: - Bundled terminal themes

/// The ~800 terminal themes bundled from Ghostty (`Resources/Themes/terminal-themes.json`).
/// Loaded once, off the main thread, the first time anything asks for it.
@MainActor
final class TerminalThemeCatalog: ObservableObject {
    static let shared = TerminalThemeCatalog()

    @Published private(set) var themes: [TerminalTheme] = [] {
        didSet { version &+= 1 }
    }
    /// Bumped whenever `themes` changes; keys the theme browser's search (Task 12).
    private(set) var version = 0
    @Published private(set) var isLoaded = false
    private var byName: [String: TerminalTheme] = [:]
    private var loading = false

    private init() {}

    func loadIfNeeded() {
        guard !isLoaded, !loading else { return }
        loading = true
        Task.detached(priority: .userInitiated) {
            let loaded = Self.loadBundled()
            await MainActor.run {
                TerminalThemeCatalog.shared.install(loaded)
            }
        }
    }

    /// Loads synchronously (≈10 ms). Used at launch when a terminal theme is the saved choice,
    /// so the first frame already has the right colors.
    func loadNow() {
        guard !isLoaded else { return }
        install(Self.loadBundled())
    }

    private func install(_ loaded: [TerminalTheme]) {
        guard !isLoaded else { return }
        themes = loaded
        byName = Dictionary(loaded.map { ($0.name, $0) }, uniquingKeysWith: { first, _ in first })
        isLoaded = true
        loading = false
    }

    func theme(named name: String) -> TerminalTheme? {
        loadIfNeeded()
        return byName[name]
    }

    private struct File: Decodable {
        struct Entry: Decodable {
            let n: String
            let bg: String
            let fg: String
            let c: String?
            let sb: String?
            let p: [String]
        }
        let themes: [Entry]
    }

    nonisolated private static func loadBundled() -> [TerminalTheme] {
        guard let url = bundledURL(), let data = try? Data(contentsOf: url),
              let file = try? JSONDecoder().decode(File.self, from: data) else { return [] }
        return file.themes.compactMap { e in
            guard let bg = ThemeRGB(hex: e.bg), let fg = ThemeRGB(hex: e.fg) else { return nil }
            return TerminalTheme(
                name: e.n,
                background: bg,
                foreground: fg,
                cursor: e.c.flatMap(ThemeRGB.init(hex:)),
                selectionBackground: e.sb.flatMap(ThemeRGB.init(hex:)),
                ansi: e.p.compactMap(ThemeRGB.init(hex:))
            )
        }
    }

    nonisolated private static func bundledURL() -> URL? {
        #if SWIFT_PACKAGE
        let bundles = [Bundle.main, Bundle.module]
        #else
        let bundles = [Bundle.main]
        #endif
        for bundle in bundles {
            for sub in [nil, "Themes", "Resources/Themes"] as [String?] {
                if let url = bundle.url(forResource: "terminal-themes", withExtension: "json", subdirectory: sub) {
                    return url
                }
            }
        }
        return nil
    }
}

// MARK: - User themes (ricing)

/// One theme file found in a user theme folder, or the live pywal cache.
struct UserThemeEntry: Identifiable, Hashable {
    /// Absolute file path; also the persisted selection id.
    let id: String
    let fileName: String
    let theme: TerminalTheme?
    let format: TerminalThemeFormat?
    let error: String?
    /// Rewritten by another tool (pywal); changes re-apply immediately.
    let isLive: Bool
    let sourceLabel: String

    var displayName: String { theme?.name ?? fileName }
}

/// Watches the user's theme folders and the pywal cache, re-parsing files when they change, so
/// tools like `wal` or a dotfiles script can re-theme Conduit live. Uses kernel file events only:
/// nothing runs while the files are untouched.
@MainActor
final class UserThemeLibrary: ObservableObject {
    @Published private(set) var entries: [UserThemeEntry] = []

    /// `~/.config/conduit/themes`, the folder users drop theme files into.
    static var themesFolder: URL {
        FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent(".config/conduit/themes", isDirectory: true)
    }

    /// Ghostty user themes are read too, so a riced Ghostty setup carries over.
    static var ghosttyThemesFolder: URL {
        FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent(".config/ghostty/themes", isDirectory: true)
    }

    /// pywal writes the current scheme here every time `wal` runs.
    static var pywalFile: URL {
        FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".cache/wal/colors.json")
    }

    private var watchers: [FileEventWatcher] = []
    /// One watcher per theme file: in-place writes (pywal, many editors) don't touch the folder.
    private var fileWatchers: [FileEventWatcher] = []
    private var rescanTask: Task<Void, Never>?

    init() {
        // First scan is synchronous so a saved user theme applies on the first frame.
        entries = Self.scan(folders: Self.folders, pywal: Self.pywalFile)
        rewatch()
        rewatchFiles()
    }

    private static var folders: [(URL, String)] {
        [(themesFolder, "Conduit themes folder"), (ghosttyThemesFolder, "Ghostty themes")]
    }

    func entry(id: String) -> UserThemeEntry? {
        entries.first { $0.id == id }
    }

    /// Re-reads every folder now.
    func rescan() {
        rescanTask?.cancel()
        let folders = Self.folders
        let pywal = Self.pywalFile
        rescanTask = Task.detached(priority: .utility) {
            let found = Self.scan(folders: folders, pywal: pywal)
            await MainActor.run { [weak self] in
                guard let self, !Task.isCancelled else { return }
                if found != self.entries { self.entries = found }
                self.rewatchFiles()
            }
        }
    }

    /// Validates and copies a theme file into the themes folder. Returns the new entry id.
    func importTheme(from source: URL) throws -> String {
        let data = try Data(contentsOf: source)
        _ = try TerminalThemeParser.parse(data: data, fallbackName: source.deletingPathExtension().lastPathComponent)
        let folder = Self.themesFolder
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let destination = Self.uniqueDestination(in: folder, for: source.lastPathComponent)
        try data.write(to: destination, options: .atomic)
        rewatch()
        rescan()
        return destination.path
    }

    func revealThemesFolder() {
        let folder = Self.themesFolder
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        rewatch()
        NSWorkspace.shared.activateFileViewerSelecting([folder])
    }

    private func rewatch() {
        watchers.forEach { $0.cancel() }
        let dirs = [Self.themesFolder, Self.ghosttyThemesFolder, Self.pywalFile.deletingLastPathComponent()]
        watchers = dirs.compactMap { dir in
            FileEventWatcher(url: dir) { [weak self] in
                // Editors save in bursts (temp file, rename, attribute change): coalesce.
                self?.scheduleRescan()
            }
        }
    }

    private func rewatchFiles() {
        fileWatchers.forEach { $0.cancel() }
        fileWatchers = entries.compactMap { entry in
            FileEventWatcher(url: URL(fileURLWithPath: entry.id)) { [weak self] in
                self?.scheduleRescan()
            }
        }
    }

    private var pendingRescan: Task<Void, Never>?

    private func scheduleRescan() {
        pendingRescan?.cancel()
        pendingRescan = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 250_000_000)
            guard !Task.isCancelled else { return }
            self?.rescan()
        }
    }

    nonisolated private static func scan(folders: [(URL, String)], pywal: URL) -> [UserThemeEntry] {
        var out: [UserThemeEntry] = []
        let fm = FileManager.default
        if fm.fileExists(atPath: pywal.path) {
            out.append(entry(for: pywal, label: "pywal (live)", live: true, name: "pywal"))
        }
        for (folder, label) in folders {
            guard let names = try? fm.contentsOfDirectory(atPath: folder.path) else { continue }
            for name in names.sorted(by: { $0.localizedStandardCompare($1) == .orderedAscending }) where !name.hasPrefix(".") {
                let url = folder.appendingPathComponent(name)
                var isDir: ObjCBool = false
                guard fm.fileExists(atPath: url.path, isDirectory: &isDir), !isDir.boolValue else { continue }
                out.append(entry(for: url, label: label, live: false, name: nil))
            }
        }
        return out
    }

    nonisolated private static func entry(for url: URL, label: String, live: Bool, name: String?) -> UserThemeEntry {
        let fallback = name ?? url.deletingPathExtension().lastPathComponent
        do {
            let attrs = try FileManager.default.attributesOfItem(atPath: url.path)
            if let size = attrs[.size] as? NSNumber, size.intValue > TerminalThemeParser.maxBytes {
                throw TerminalThemeParseError.tooLarge
            }
            let parsed = try TerminalThemeParser.parse(data: try Data(contentsOf: url), fallbackName: fallback)
            var theme = parsed.theme
            if let name { theme.name = name }
            return UserThemeEntry(id: url.path, fileName: url.lastPathComponent, theme: theme, format: parsed.format,
                                  error: nil, isLive: live, sourceLabel: label)
        } catch {
            return UserThemeEntry(id: url.path, fileName: url.lastPathComponent, theme: nil, format: nil,
                                  error: error.localizedDescription, isLive: live, sourceLabel: label)
        }
    }

    nonisolated private static func uniqueDestination(in folder: URL, for fileName: String) -> URL {
        let base = (fileName as NSString).deletingPathExtension
        let ext = (fileName as NSString).pathExtension
        var candidate = folder.appendingPathComponent(fileName)
        var n = 2
        while FileManager.default.fileExists(atPath: candidate.path) {
            let next = ext.isEmpty ? "\(base) \(n)" : "\(base) \(n).\(ext)"
            candidate = folder.appendingPathComponent(next)
            n += 1
        }
        return candidate
    }
}

/// Kernel vnode watcher on one directory (entries created / deleted / renamed) or one file
/// (written / replaced). Returns `nil` when the path does not exist yet.
@MainActor
final class FileEventWatcher {
    private let source: DispatchSourceFileSystemObject

    init?(url: URL, onChange: @escaping @MainActor () -> Void) {
        let fd = open(url.path, O_EVTONLY)
        guard fd >= 0 else { return nil }
        source = DispatchSource.makeFileSystemObjectSource(
            fileDescriptor: fd,
            eventMask: [.write, .rename, .delete, .extend, .attrib],
            queue: .main
        )
        source.setEventHandler {
            MainActor.assumeIsolated { onChange() }
        }
        source.setCancelHandler { close(fd) }
        source.resume()
    }

    func cancel() {
        source.cancel()
    }
}

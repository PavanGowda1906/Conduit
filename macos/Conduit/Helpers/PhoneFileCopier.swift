import Foundation

// Copying whole batches between this Mac and the phone (the Linux app's `phonefs/copy.rs`). The
// phone is behind `PhoneFileStore`, so the rules run in `swift test` against one in memory.

/// The calls a batch needs. The app's one is the Rust core, which jails every path itself.
public protocol PhoneFileStore: Sendable {
    associatedtype Item: PhoneFile

    func list(_ dir: String, offset: UInt32, limit: UInt32) async throws -> (entries: [Item], hasMore: Bool)
    func makeFolder(_ path: String) async throws
    func upload(_ local: URL, to remote: String, overwrite: Bool) async throws
    /// Replaces `local`; nothing half-written is left behind.
    func download(_ remote: String, to local: URL) async throws
    func rename(_ from: String, to: String) async throws
    func delete(_ path: String, recursive: Bool) async throws
    /// The error says that the name is taken.
    func isConflict(_ error: Error) -> Bool
    /// A sentence for the user.
    func explain(_ error: Error) -> String
}

/// What a batch did.
public struct BatchOutcome: Equatable, Sendable {
    public var done = 0
    public var skipped = 0
    public var failed = 0
    /// Why the first one failed, or what was left out.
    public var error: String?
    /// Top-level results on this Mac (downloads).
    public var saved: [URL] = []

    public init() {}

    public mutating func fail(_ why: String) {
        failed += 1
        if error == nil { error = why }
    }

    /// `12 files uploaded`, `10 of 12 files uploaded: Not enough free space`.
    public func text(_ verb: String) -> String {
        let total = done + failed
        let why = error.map { ": \($0)" } ?? ""
        if total == 0 { return skipped > 0 ? "\(PhoneFiles.filesText(skipped)) skipped" : "Nothing to copy" }
        let main: String
        if failed == 0 {
            // Copied, but not all there was.
            main = "\(PhoneFiles.filesText(done)) \(verb)\(error.map { ". \($0)" } ?? "")"
        } else if done == 0 {
            main = "\(PhoneFiles.filesText(total)) not \(verb)\(why)"
        } else {
            main = "\(PhoneFiles.grouped(done)) of \(PhoneFiles.filesText(total)) \(verb)\(why)"
        }
        return skipped > 0 ? "\(main) · \(PhoneFiles.grouped(skipped)) skipped" : main
    }
}

/// How far a batch is. Written by the batch, read by the page.
public final class BatchProgress: @unchecked Sendable {
    public struct State: Equatable, Sendable {
        /// 0 while the folders are still being read.
        public var total = 0
        public var done = 0
        /// The file being copied now.
        public var current = ""

        public init(total: Int = 0, done: Int = 0, current: String = "") {
            self.total = total
            self.done = done
            self.current = current
        }

        /// 0 to 1, with `part` of the current file.
        public func fraction(part: Double) -> Double {
            total == 0 ? 0 : min(1, max(0, (Double(done) + part) / Double(total)))
        }

        /// `Preparing…`, `60 MB of 96 MB`, `3 of 12 files`.
        public func detail(doneBytes: UInt64?, totalBytes: UInt64?) -> String {
            if total == 0 { return "Preparing…" }
            if total > 1 { return "\(PhoneFiles.grouped(min(done + 1, total))) of \(PhoneFiles.filesText(total))" }
            guard let doneBytes, let totalBytes else { return "" }
            return "\(FormatHelpers.formatBytes(doneBytes)) of \(FormatHelpers.formatBytes(totalBytes))"
        }
    }

    private let lock = NSLock()
    private var value = State()

    public init() {}

    public var state: State { lock.withLock { value } }
    public func update(_ change: (inout State) -> Void) { lock.withLock { change(&value) } }
}

public enum UploadConflict: Sendable, CaseIterable {
    case skip, replace, keepBoth
}

/// One thing the user dropped or chose.
public struct UploadSource: Equatable, Sendable {
    public let url: URL
    public let name: String
    public let isDir: Bool

    public init(url: URL, name: String, isDir: Bool) {
        self.url = url
        self.name = name
        self.isDir = isDir
    }
}

/// Destinations being written right now: two downloads of one name must not pick one path.
public final class Destinations: @unchecked Sendable {
    private let lock = NSLock()
    private var held: Set<String> = []

    public init() {}

    public var isEmpty: Bool { lock.withLock { held.isEmpty } }

    /// A free path for `name` directly below `root`; give it back with `release`.
    public func reserve(in root: URL, name: String) -> URL? {
        lock.withLock {
            // This Mac's disk ignores case.
            let url = HandoffDestination.unique(in: root, name: name) {
                held.contains($0.path.lowercased()) || FileManager.default.fileExists(atPath: $0.path)
            }
            if let url { held.insert(url.path.lowercased()) }
            return url
        }
    }

    public func release(_ urls: [URL]) {
        lock.withLock { urls.forEach { held.remove($0.path.lowercased()) } }
    }
}

public enum PhoneFileCopier {
    /// Files that fail in a row before a batch gives up (the phone is gone, or full).
    public static let maxFailures = 3
    /// The most files and folders one batch takes on.
    public static let maxEntries = 20_000
    static let page: UInt32 = 500

    static let tooMany = "Only the first \(PhoneFiles.grouped(maxEntries)) items fit in one go"
    static let unread = "A folder in it can't be read on this Mac"
    static let linksLeft = "Links in it are not copied"

    // MARK: To the phone

    /// Names in `dir` on the phone, lower-cased.
    public static func names<S: PhoneFileStore>(in dir: String, of phone: S) async throws -> Set<String> {
        var out: Set<String> = []
        var offset: UInt32 = 0
        while true {
            let page = try await phone.list(dir, offset: offset, limit: page)
            out.formUnion(page.entries.map { $0.name.lowercased() })
            offset += UInt32(clamping: page.entries.count)
            if !page.hasMore || page.entries.isEmpty || out.count >= maxEntries { return out }
        }
    }

    /// The files and folders among `urls`; anything else is left out.
    public static func sources(_ urls: [URL]) -> [UploadSource] {
        urls.compactMap { url in
            guard url.isFileURL, PhoneFiles.isPlain(url.lastPathComponent) else { return nil }
            var isDir: ObjCBool = false
            guard FileManager.default.fileExists(atPath: url.path, isDirectory: &isDir) else { return nil }
            if !isDir.boolValue {
                let real = url.resolvingSymlinksInPath()
                guard (try? real.resourceValues(forKeys: [.isRegularFileKey]))?.isRegularFile == true else { return nil }
            }
            return UploadSource(url: url, name: url.lastPathComponent, isDir: isDir.boolValue)
        }
    }

    struct Tree: Equatable {
        /// Folders to make, parents first.
        var folders: [String]
        var files: [(url: URL, remote: String)]
        /// What is missing from it, when something is.
        var gap: String?

        static func == (a: Tree, b: Tree) -> Bool {
            a.folders == b.folders && a.gap == b.gap && a.files.elementsEqual(b.files) { $0.url == $1.url && $0.remote == $1.remote }
        }
    }

    /// Everything in one local folder. Links are not followed, and Finder's own notes stay here.
    static func walk(_ root: URL, remote: String) -> Tree {
        var tree = Tree(folders: [remote], files: [])
        var todo = [(root.resolvingSymlinksInPath(), remote)]
        let keys: [URLResourceKey] = [.isDirectoryKey, .isRegularFileKey, .isSymbolicLinkKey]
        while let (folder, to) = todo.popLast() {
            guard let found = try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: keys) else {
                tree.gap = unread
                continue
            }
            for url in found where url.lastPathComponent != ".DS_Store" {
                guard let kind = try? url.resourceValues(forKeys: Set(keys)), kind.isSymbolicLink != true else {
                    if tree.gap == nil { tree.gap = linksLeft }
                    continue
                }
                let path = PhoneFiles.join(to, url.lastPathComponent)
                if kind.isDirectory == true {
                    tree.folders.append(path)
                    todo.append((url, path))
                } else if kind.isRegularFile == true {
                    tree.files.append((url, path))
                }
                if tree.files.count + tree.folders.count >= maxEntries {
                    tree.gap = tooMany
                    return tree
                }
            }
        }
        return tree
    }

    /// Copies `sources` into `dir`. One failure does not stop the rest; an existing folder is
    /// merged into. nil when it was cancelled.
    public static func upload<S: PhoneFileStore>(_ sources: [UploadSource], into dir: String, of phone: S, taken: Set<String>,
                                                 onConflict: UploadConflict, progress: BatchProgress) async -> BatchOutcome? {
        var out = BatchOutcome()
        var taken = taken
        // Two things of one name in the same batch: neither was asked about, and both are wanted.
        var ours: Set<String> = []
        var folders: [String] = []
        var files: [(url: URL, remote: String)] = []
        for source in sources {
            if Task.isCancelled { return nil }
            let twin = ours.contains(source.name.lowercased())
            if !twin, onConflict == .skip, taken.contains(source.name.lowercased()) {
                out.skipped += 1
                continue
            }
            let name = twin || onConflict == .keepBoth ? PhoneFiles.freeName(source.name, taken: taken) : source.name
            taken.insert(name.lowercased())
            ours.insert(name.lowercased())
            let remote = PhoneFiles.join(dir, name)
            if source.isDir {
                let tree = walk(source.url, remote: remote)
                folders += tree.folders
                files += tree.files
                if let gap = tree.gap, out.error == nil { out.error = gap }
            } else {
                files.append((source.url, remote))
            }
        }
        progress.update { $0.total = files.count }
        for folder in folders {
            if Task.isCancelled { return nil }
            do {
                try await phone.makeFolder(folder)
            } catch where phone.isConflict(error) {
                continue
            } catch {
                if Task.isCancelled { return nil }
                out.fail(phone.explain(error))
                return out
            }
        }
        let overwrite = onConflict == .replace
        return await each(files, name: { PhoneFiles.folderName($0.remote) }, outcome: out, phone: phone, progress: progress) {
            try await phone.upload($0.url, to: $0.remote, overwrite: overwrite)
        }
    }

    // MARK: To this Mac

    /// Copies `items` (folders with everything in them) into `root` under free names. `onSaved`
    /// gets each finished file.
    public static func download<S: PhoneFileStore>(_ items: [S.Item], into root: URL, from phone: S, destinations: Destinations,
                                                   progress: BatchProgress,
                                                   onSaved: @escaping @Sendable (URL) -> Void = { _ in }) async -> BatchOutcome? {
        var out = BatchOutcome()
        var top: [(item: S.Item, url: URL)] = []
        for item in items {
            guard let url = destinations.reserve(in: root, name: item.name) else {
                out.fail("No free name in \(root.lastPathComponent)")
                continue
            }
            top.append((item, url))
        }
        defer { destinations.release(top.map(\.url)) }
        let result = await fetch(top, from: phone, destinations: destinations, outcome: out, progress: progress, onSaved: onSaved)
        guard var result else { return nil }
        result.saved = top.map(\.url).filter { FileManager.default.fileExists(atPath: $0.path) }
        return result
    }

    /// Copies one item to `url`. `replacing`: the user agreed to that in a panel. Without it (a drop) the
    /// copy gets a free name beside what is there, as the second of two dropped files of one name does.
    public static func copy<S: PhoneFileStore>(_ item: S.Item, to url: URL, replacing: Bool, from phone: S, progress: BatchProgress,
                                               onSaved: @escaping @Sendable (URL) -> Void = { _ in }) async -> BatchOutcome? {
        let destinations = Destinations()
        var target = url
        if !replacing, FileManager.default.fileExists(atPath: url.path) {
            guard let free = destinations.reserve(in: url.deletingLastPathComponent(), name: url.lastPathComponent) else {
                var out = BatchOutcome()
                out.fail("No free name in \(url.deletingLastPathComponent().lastPathComponent)")
                return out
            }
            target = free
        }
        return await fetch([(item, target)], from: phone, destinations: destinations, outcome: BatchOutcome(), progress: progress, onSaved: onSaved)
    }

    private static func fetch<S: PhoneFileStore>(_ top: [(item: S.Item, url: URL)], from phone: S, destinations: Destinations,
                                                 outcome: BatchOutcome, progress: BatchProgress,
                                                 onSaved: @escaping @Sendable (URL) -> Void) async -> BatchOutcome? {
        var out = outcome
        var files: [(remote: String, url: URL)] = []
        var todo: [(remote: String, url: URL)] = []
        var held: [URL] = []
        defer { destinations.release(held) }
        // Parents first. Cancelled: those that only just began are not left behind empty.
        var made: [URL] = []
        func cancelled() -> BatchOutcome? {
            made.reversed().forEach(removeIfEmpty)
            return nil
        }
        for (item, url) in top {
            if item.isDir { todo.append((item.path, url)) } else { files.append((item.path, url)) }
        }
        while let (remote, folder) = todo.popLast() {
            if Task.isCancelled { return cancelled() }
            do {
                let isNew = !FileManager.default.fileExists(atPath: folder.path)
                try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
                if isNew { made.append(folder) }
            } catch {
                out.fail("The folder could not be made on this Mac")
                continue
            }
            var offset: UInt32 = 0
            while true {
                do {
                    let page = try await phone.list(remote, offset: offset, limit: page)
                    for entry in page.entries {
                        guard let url = destinations.reserve(in: folder, name: entry.name) else {
                            out.fail("No free name in \(folder.lastPathComponent)")
                            continue
                        }
                        held.append(url)
                        if entry.isDir { todo.append((entry.path, url)) } else { files.append((entry.path, url)) }
                    }
                    offset += UInt32(clamping: page.entries.count)
                    if held.count >= maxEntries {
                        if out.error == nil { out.error = tooMany }
                        todo = []
                    }
                    if !page.hasMore || page.entries.isEmpty || held.count >= maxEntries { break }
                } catch {
                    if Task.isCancelled { return cancelled() }
                    out.fail(phone.explain(error))
                    break
                }
            }
        }
        progress.update { $0.total += files.count }
        let result = await each(files, name: { PhoneFiles.folderName($0.remote) }, outcome: out, phone: phone, progress: progress) {
            try await phone.download($0.remote, to: $0.url)
            onSaved($0.url)
        }
        return result ?? cancelled()
    }

    // MARK: On the phone

    /// Renames one after another, never over an existing file; the ones that worked, and why the
    /// first other one did not.
    public static func move<S: PhoneFileStore>(_ moves: [PhoneFiles.Move], on phone: S) async -> (done: [PhoneFiles.Move], error: String?) {
        var done: [PhoneFiles.Move] = []
        var problem: String?
        for m in moves {
            guard !FormatHelpers.isProtectedRoot(m.from), !FormatHelpers.isProtectedRoot(m.to) else { continue }
            do {
                try await phone.rename(m.from, to: m.to)
                done.append(m)
            } catch {
                if problem == nil { problem = phone.explain(error) }
            }
        }
        return (done, problem)
    }

    /// Deletes one after another; with a storage root among them, none.
    public static func delete<S: PhoneFileStore>(_ items: [S.Item], on phone: S) async -> String? {
        guard PhoneFiles.mayDelete(items) else { return "The phone's storage folders can't be deleted" }
        var problem: String?
        for item in items {
            do {
                try await phone.delete(item.path, recursive: item.isDir)
            } catch {
                if problem == nil { problem = phone.explain(error) }
            }
        }
        return problem
    }

    // MARK: Parts

    /// One file after another, until all are done, too many fail in a row, or it is cancelled (nil).
    private static func each<S: PhoneFileStore, File>(_ files: [File], name: (File) -> String, outcome: BatchOutcome, phone: S,
                                                      progress: BatchProgress, copy: (File) async throws -> Void) async -> BatchOutcome? {
        var out = outcome
        var streak = 0
        for (index, file) in files.enumerated() {
            if Task.isCancelled { return nil }
            let current = name(file)
            progress.update { $0.current = current }
            do {
                try await copy(file)
                out.done += 1
                streak = 0
            } catch {
                if Task.isCancelled { return nil }
                out.fail(phone.explain(error))
                streak += 1
            }
            progress.update { $0.done += 1 }
            if streak >= maxFailures {
                // The rest was never tried, and is not here either.
                out.failed += files.count - index - 1
                break
            }
        }
        return out
    }

    private static func removeIfEmpty(_ folder: URL) {
        // `rmdir` refuses a folder with anything in it.
        _ = folder.withUnsafeFileSystemRepresentation { path in path.map { rmdir($0) } }
    }
}

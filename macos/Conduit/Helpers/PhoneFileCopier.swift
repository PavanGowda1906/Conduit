import Foundation

// Copying whole batches between this Mac and the phone (the Linux app's `phonefs/copy.rs`). The
// phone is behind `PhoneFileStore`, so the rules run in `swift test` against one in memory.

/// Whose fault it is that a file did not get through.
public enum CopyFault: Equatable, Sendable {
    /// The link broke, or the phone did not answer in time.
    case link
    /// There is no space left.
    case full
    /// This file's own; the next one may be fine.
    case file
}

public enum LinkState: Equatable, Sendable {
    case up
    case away
    /// Another phone is in use now, or this one was unpaired: it will not come back.
    case gone
}

/// The link a batch runs over.
public protocol CopyLink: Sendable {
    var linkWaits: LinkWaits { get }
    func linkState() async -> LinkState
    func fault(_ error: Error) -> CopyFault
    /// A sentence for the user.
    func explain(_ error: Error) -> String
    /// The link broke the copy of this file, and it is tried again: until `settled` its row in the list of transfers
    /// waits instead of having failed.
    func waits(_ file: CopiedFile)
    func settled(_ file: CopiedFile, arrived: Bool)
}

extension CopyLink {
    public var linkWaits: LinkWaits { LinkWaits() }
    public func waits(_ file: CopiedFile) {}
    public func settled(_ file: CopiedFile, arrived: Bool) {}
}

/// A file as the list of transfers knows it.
public struct CopiedFile: Equatable, Sendable {
    public let name: String
    public let toPhone: Bool

    public init(name: String, toPhone: Bool) {
        self.name = name
        self.toPhone = toPhone
    }
}

/// How long a batch waits for a lost link.
public struct LinkWaits: Sendable {
    /// Between two looks, and before every repeat.
    let pause: Duration
    let limit: Duration

    public init(pause: Duration = .seconds(1), limit: Duration = .seconds(60)) {
        self.pause = pause
        self.limit = limit
    }
}

/// The calls a batch needs. The app's one is the Rust core, which jails every path itself.
public protocol PhoneFileStore: CopyLink {
    associatedtype Item: PhoneFile

    func list(_ dir: String, offset: UInt32, limit: UInt32) async throws -> (entries: [Item], hasMore: Bool)
    func makeFolder(_ path: String) async throws
    func upload(_ local: URL, to remote: String, overwrite: Bool) async throws
    /// Replaces `local`; nothing half-written is left behind.
    func download(_ remote: String, to local: URL) async throws
    func rename(_ from: String, to: String) async throws
    func delete(_ path: String, recursive: Bool) async throws
    func size(of path: String) async throws -> UInt64
    /// The error says that the name is taken.
    func isConflict(_ error: Error) -> Bool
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

/// One thing on its way to this Mac, as other apps are told of it.
public struct CopyPart: Equatable, Sendable {
    public let place: URL
    public let done: Int64
    public let total: Int64
    /// `done` and `total` are bytes; otherwise a share of 1000.
    public let isBytes: Bool
}

/// How far a batch is. Written by the batch, read by the page.
public final class BatchProgress: @unchecked Sendable {
    public struct State: Equatable, Sendable {
        /// 0 while the folders are still being read.
        public var total = 0
        public var done = 0
        /// The file being copied now.
        public var current = ""
        /// What that file is on this Mac, or the whole folder it is part of; nil on the way to the phone.
        public var place: URL?
        /// `place` is that folder: how much is in it is not known.
        public var isInFolder = false
        /// The link is away; the batch goes on when it is back.
        public var isWaiting = false
        /// Waited in vain. Until something works again, nothing more is waited for.
        var gaveUp = false

        public init(total: Int = 0, done: Int = 0, current: String = "") {
            self.total = total
            self.done = done
            self.current = current
        }

        /// 0 to 1, with `part` of the current file.
        public func fraction(part: Double) -> Double {
            total == 0 ? 0 : min(1, max(0, (Double(done) + part) / Double(total)))
        }

        /// `Preparing…`, `60 MB of 96 MB`, `3 of 12 files`, `Waiting for the phone…`.
        public func detail(doneBytes: UInt64?, totalBytes: UInt64?) -> String {
            if isWaiting { return "Waiting for the phone…" }
            if total == 0 { return "Preparing…" }
            if total > 1 { return "\(PhoneFiles.grouped(min(done + 1, total))) of \(PhoneFiles.filesText(total))" }
            guard let doneBytes, let totalBytes else { return "" }
            return "\(FormatHelpers.formatBytes(doneBytes)) of \(FormatHelpers.formatBytes(totalBytes))"
        }

        /// What other apps are told about the copy to this Mac. `folder`: all of it counts as that one folder.
        public func part(folder: URL?, doneBytes: UInt64?, totalBytes: UInt64?) -> CopyPart? {
            guard total > 0, let place = folder ?? place else { return nil }
            let size = Int64(clamping: totalBytes ?? 0), done = Int64(clamping: doneBytes ?? 0)
            // Never complete before the file has its name.
            if total == 1 || (folder == nil && !isInFolder) {
                return size == 0 ? nil : CopyPart(place: place, done: min(done, size - 1), total: size, isBytes: true)
            }
            let share = fraction(part: size == 0 ? 0 : Double(done) / Double(size))
            return CopyPart(place: place, done: min(Int64(share * 1000), 999), total: 1000, isBytes: false)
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
    /// Files in a row that the link or a full disk stopped before a batch gives up. A file's own fault never counts.
    public static let maxFailures = 3
    /// How often one file is begun. The link may break each time because of it.
    static let maxTries = 5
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
        var refused: [String] = []
        for folder in folders where !refused.contains(where: folder.hasPrefix) {
            if Task.isCancelled { return nil }
            do {
                try await patiently(phone, progress) { _ in try await phone.makeFolder(folder) }
            } catch where phone.isConflict(error) {
                continue
            } catch {
                if Task.isCancelled { return nil }
                out.fail(phone.explain(error))
                guard phone.fault(error) == .file else {
                    out.failed += max(0, files.count - 1)
                    return out
                }
                // Only what belongs into it stays here.
                let inside = folder + "/"
                let before = files.count
                files.removeAll { $0.remote.hasPrefix(inside) }
                out.failed += max(0, before - files.count - 1)
                refused.append(inside)
                progress.update { $0.total = files.count }
            }
        }
        let overwrite = onConflict == .replace
        return await each(files, toPhone: true, name: { PhoneFiles.folderName($0.remote) }, outcome: out, phone: phone, progress: progress) { file, isRepeat in
            do {
                try await phone.upload(file.url, to: file.remote, overwrite: overwrite)
            } catch where isRepeat && phone.isConflict(error) {
                // The name was free. The link broke after the file had arrived, before the phone could say so.
                guard try await phone.size(of: file.remote) == size(of: file.url) else { throw error }
            }
        }
    }

    private static func size(of file: URL) -> UInt64? {
        let path = file.resolvingSymlinksInPath().path
        return (try? FileManager.default.attributesOfItem(atPath: path))?[.size] as? UInt64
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
        // `top` is the folder that was asked for, when the file is in one.
        var files: [(remote: String, url: URL, top: URL?)] = []
        var todo: [(remote: String, url: URL, top: URL)] = []
        var held: [URL] = []
        defer { destinations.release(held) }
        // Parents first. Cancelled: those that only just began are not left behind empty.
        var made: [URL] = []
        func cancelled() -> BatchOutcome? {
            made.reversed().forEach(removeIfEmpty)
            return nil
        }
        for (item, url) in top {
            if item.isDir { todo.append((item.path, url, url)) } else { files.append((item.path, url, nil)) }
        }
        while let (remote, folder, top) = todo.popLast() {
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
                    let part = try await patiently(phone, progress) { _ in try await phone.list(remote, offset: offset, limit: page) }
                    for entry in part.entries {
                        guard let url = destinations.reserve(in: folder, name: entry.name) else {
                            out.fail("No free name in \(folder.lastPathComponent)")
                            continue
                        }
                        held.append(url)
                        if entry.isDir { todo.append((entry.path, url, top)) } else { files.append((entry.path, url, top)) }
                    }
                    offset += UInt32(clamping: part.entries.count)
                    if held.count >= maxEntries {
                        if out.error == nil { out.error = tooMany }
                        todo = []
                    }
                    if !part.hasMore || part.entries.isEmpty || held.count >= maxEntries { break }
                } catch {
                    if Task.isCancelled { return cancelled() }
                    out.fail(phone.explain(error))
                    break
                }
            }
        }
        progress.update { $0.total += files.count }
        let result = await each(files, toPhone: false, name: { PhoneFiles.folderName($0.remote) }, outcome: out, phone: phone, progress: progress) { file, _ in
            progress.update {
                $0.place = file.top ?? file.url
                $0.isInFolder = file.top != nil
            }
            try await phone.download(file.remote, to: file.url)
            onSaved(file.url)
        }
        return result ?? cancelled()
    }

    // MARK: Shared from the phone

    /// No free name is left in the folder.
    public struct NoFreeName: Error {}

    /// Takes the files of one share, `names` in their order, into `root` under free names. `take` gets a file by
    /// its place in the share, and leaves nothing half-written behind.
    public static func receive<L: CopyLink>(_ names: [String], into root: URL, over link: L, destinations: Destinations,
                                             progress: BatchProgress = BatchProgress(),
                                             take: @Sendable (_ index: Int, _ url: URL) async throws -> Void) async -> BatchOutcome {
        var saved: [URL] = []
        progress.update { $0.total = names.count }
        let result = await each(Array(names.indices), toPhone: false, name: { names[$0] }, outcome: BatchOutcome(), phone: link,
                                progress: progress) { index, _ in
            guard let url = destinations.reserve(in: root, name: names[index]) else { throw NoFreeName() }
            defer { destinations.release([url]) }
            // The core lists it under the name it gets here.
            progress.update {
                $0.current = url.lastPathComponent
                $0.place = url
            }
            try await take(index, url)
            saved.append(url)
        }
        var out = result ?? BatchOutcome()
        out.saved = saved
        out.done = saved.count
        out.failed = names.count - saved.count
        return out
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

    /// One file after another, until all are done, the phone stays away, or it is cancelled (nil).
    private static func each<L: CopyLink, File>(_ files: [File], toPhone: Bool, name: (File) -> String, outcome: BatchOutcome, phone: L,
                                                 progress: BatchProgress,
                                                 copy: (File, _ isRepeat: Bool) async throws -> Void) async -> BatchOutcome? {
        var out = outcome
        var streak = 0
        var isOver = false
        for (index, file) in files.enumerated() {
            if Task.isCancelled { return nil }
            let current = name(file)
            progress.update {
                $0.current = current
                $0.place = nil
            }
            do {
                try await patiently(phone, progress, file: CopiedFile(name: current, toPhone: toPhone)) { try await copy(file, $0) }
                out.done += 1
                streak = 0
            } catch {
                if Task.isCancelled { return nil }
                out.fail(phone.explain(error))
                let fault = phone.fault(error)
                if fault != .file { streak += 1 }
                isOver = streak >= maxFailures || (fault == .link && progress.state.gaveUp)
            }
            progress.update { $0.done += 1 }
            if isOver {
                // The rest was never tried, and is not here either.
                out.failed += files.count - index - 1
                break
            }
        }
        return out
    }

    /// Runs one step, and again when the link broke in it, once the phone is back.
    private static func patiently<L: CopyLink, Value>(_ phone: L, _ progress: BatchProgress, file: CopiedFile? = nil,
                                                       _ step: (_ isRepeat: Bool) async throws -> Value) async throws -> Value {
        var tries = 0
        var hasWaited = false
        var arrived = false
        // However it ends, also cancelled in the middle of a wait: the row does not stay.
        defer { if hasWaited, let file { phone.settled(file, arrived: arrived) } }
        while true {
            do {
                let value = try await step(tries > 0)
                progress.update { $0.gaveUp = false }
                arrived = true
                return value
            } catch where phone.fault(error) == .link {
                tries += 1
                guard !Task.isCancelled, tries < maxTries, !progress.state.gaveUp else { throw error }
                if let file {
                    phone.waits(file)
                    hasWaited = true
                }
                guard await waited(for: phone, progress) else { throw error }
            }
        }
    }

    /// Whether the phone came back in time. Always pauses first: a link that says it is up and breaks at once
    /// must not be tried without end.
    private static func waited<L: CopyLink>(for phone: L, _ progress: BatchProgress) async -> Bool {
        progress.update { $0.isWaiting = true }
        defer { progress.update { $0.isWaiting = false } }
        // Stands still while this Mac sleeps.
        let clock = SuspendingClock()
        let end = clock.now + phone.linkWaits.limit
        repeat {
            do { try await Task.sleep(for: phone.linkWaits.pause) } catch { return false }
            switch await phone.linkState() {
            case .up: return true
            case .away: continue
            case .gone: progress.update { $0.gaveUp = true }; return false
            }
        } while clock.now < end
        progress.update { $0.gaveUp = true }
        return false
    }

    private static func removeIfEmpty(_ folder: URL) {
        // `rmdir` refuses a folder with anything in it.
        _ = folder.withUnsafeFileSystemRepresentation { path in path.map { rmdir($0) } }
    }
}

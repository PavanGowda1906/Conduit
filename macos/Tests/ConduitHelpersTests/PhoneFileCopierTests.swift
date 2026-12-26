import Foundation
import Testing
@testable import ConduitHelpers

/// A phone in memory.
private final class FakePhone: PhoneFileStore, @unchecked Sendable {
    enum Problem: Error { case conflict, gone, full, offline }

    private let lock = NSLock()
    private var files: [String: Data] = [:]
    private var folders: Set<String> = ["/"]
    /// Every call fails from now on.
    var isOffline = false
    var isFull = false
    /// Runs before each file is copied.
    var onCopy: (@Sendable () async -> Void)?
    private(set) var calls = 0

    init(_ seed: [String: String] = [:]) {
        for (path, text) in seed { put(path, text) }
    }

    func put(_ path: String, _ text: String) {
        lock.withLock {
            files[path] = Data(text.utf8)
            var parent = FormatHelpers.parentPath(of: path)
            while parent != "/" {
                folders.insert(parent)
                parent = FormatHelpers.parentPath(of: parent)
            }
        }
    }

    func text(_ path: String) -> String? { lock.withLock { files[path].map { String(decoding: $0, as: UTF8.self) } } }
    func hasFolder(_ path: String) -> Bool { lock.withLock { folders.contains(path) } }

    func item(_ path: String) -> TestFile { TestFile(PhoneFiles.folderName(path), dir: hasFolder(path), path: path) }

    private func check() throws {
        lock.withLock { calls += 1 }
        if isOffline { throw Problem.offline }
    }

    func list(_ dir: String, offset: UInt32, limit: UInt32) async throws -> (entries: [TestFile], hasMore: Bool) {
        try check()
        return try lock.withLock {
            guard folders.contains(dir) else { throw Problem.gone }
            let here = (files.keys.map { ($0, false) } + folders.filter { $0 != "/" }.map { ($0, true) })
                .filter { FormatHelpers.parentPath(of: $0.0) == dir }.sorted { $0.0 < $1.0 }
            // Two at a time, so paging is always part of it.
            let page = here.dropFirst(Int(offset)).prefix(2)
            return (page.map { TestFile(PhoneFiles.folderName($0.0), dir: $0.1, path: $0.0) }, Int(offset) + page.count < here.count)
        }
    }

    func makeFolder(_ path: String) async throws {
        try check()
        guard lock.withLock({ folders.insert(path).inserted }) else { throw Problem.conflict }
    }

    func upload(_ local: URL, to remote: String, overwrite: Bool) async throws {
        await onCopy?()
        try check()
        if isFull { throw Problem.full }
        let data = try Data(contentsOf: local)
        try lock.withLock {
            if files[remote] != nil, !overwrite { throw Problem.conflict }
            files[remote] = data
        }
    }

    func download(_ remote: String, to local: URL) async throws {
        await onCopy?()
        try check()
        guard let data = lock.withLock({ files[remote] }) else { throw Problem.gone }
        try data.write(to: local)
    }

    func rename(_ from: String, to: String) async throws {
        try check()
        try lock.withLock {
            guard let data = files[from] else { throw Problem.gone }
            if files[to] != nil { throw Problem.conflict }
            files[from] = nil
            files[to] = data
        }
    }

    func delete(_ path: String, recursive: Bool) async throws {
        try check()
        lock.withLock {
            files = files.filter { $0.key != path && !(recursive && $0.key.hasPrefix(path + "/")) }
            folders.remove(path)
        }
    }

    func isConflict(_ error: Error) -> Bool { error as? Problem == .conflict }

    func explain(_ error: Error) -> String {
        switch error as? Problem {
        case .conflict: return "A file or folder with that name already exists"
        case .gone: return "File or folder not found"
        case .full: return "Not enough free space"
        default: return "Phone not connected"
        }
    }
}

private func scratch() throws -> URL {
    let url = FileManager.default.temporaryDirectory.appendingPathComponent("conduit-files-test-\(UUID().uuidString)", isDirectory: true)
    try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
    return url
}

private func write(_ text: String, to url: URL) throws {
    try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
    try Data(text.utf8).write(to: url)
}

@Suite struct PhoneFileCopierTests {
    /// The Linux app's `transfers_with_a_mock_phone`: one refused name does not stop the rest, a
    /// clash is answered as asked, folders arrive whole.
    @Test func filesGoUpAsAskedAndFoldersArriveWhole() async throws {
        let phone = FakePhone(["/Download/a.txt": "old"])
        let local = try scratch()
        defer { try? FileManager.default.removeItem(at: local) }
        try write("new", to: local.appendingPathComponent("a.txt"))
        try write("bee", to: local.appendingPathComponent("b.txt"))
        try write("sea", to: local.appendingPathComponent("trip/day/c.txt"))
        let urls = ["a.txt", "gone.txt", "b.txt", "trip"].map(local.appendingPathComponent)

        func upload(_ on: UploadConflict) async throws -> BatchOutcome? {
            let taken = try await PhoneFileCopier.names(in: "/Download", of: phone)
            return await PhoneFileCopier.upload(PhoneFileCopier.sources(urls), into: "/Download", of: phone, taken: taken,
                                                onConflict: on, progress: BatchProgress())
        }
        var o = try #require(try await upload(.skip))
        #expect(o.skipped == 1 && o.failed == 0 && o.done == 2)
        #expect(phone.text("/Download/a.txt") == "old", "skipped means untouched")
        #expect(phone.text("/Download/b.txt") == "bee")
        #expect(phone.text("/Download/trip/day/c.txt") == "sea")

        o = try #require(try await upload(.keepBoth))
        #expect(o.skipped == 0 && o.failed == 0 && o.done == 3)
        #expect(phone.text("/Download/a.txt") == "old", "keep both never replaces")
        #expect(phone.text("/Download/a (2).txt") == "new")
        #expect(phone.text("/Download/trip (2)/day/c.txt") == "sea")

        o = try #require(try await upload(.replace))
        #expect(o.failed == 0)
        #expect(phone.text("/Download/a.txt") == "new")
        #expect(phone.text("/Download/trip/day/c.txt") == "sea", "an existing folder is merged into")
    }

    @Test func downloadsReportWhatIsMissingAndBringTheRest() async throws {
        let phone = FakePhone(["/Download/a.txt": "new", "/Download/trip/day/c.txt": "sea", "/Download/trip/x": "1", "/Download/trip/y": "2"])
        let down = try scratch()
        defer { try? FileManager.default.removeItem(at: down) }
        try write("mine", to: down.appendingPathComponent("a.txt"))
        let held = Destinations()
        let progress = BatchProgress()
        let saved = Destinations()
        let items = [TestFile("gone.txt", path: "/Download/gone.txt"), phone.item("/Download/a.txt"), phone.item("/Download/trip")]
        let o = try #require(await PhoneFileCopier.download(items, into: down, from: phone, destinations: held, progress: progress) {
            _ = saved.reserve(in: down, name: $0.lastPathComponent)
        })
        #expect(o.failed == 1 && o.error == "File or folder not found", "the missing file is reported")
        #expect(o.done == 4)
        #expect(o.saved.map(\.lastPathComponent) == ["a (2).txt", "trip"])
        #expect(try String(contentsOf: down.appendingPathComponent("a.txt"), encoding: .utf8) == "mine", "nothing here is replaced")
        #expect(try String(contentsOf: down.appendingPathComponent("a (2).txt"), encoding: .utf8) == "new")
        #expect(try String(contentsOf: down.appendingPathComponent("trip/day/c.txt"), encoding: .utf8) == "sea")
        #expect(held.isEmpty, "every name is given back")
        #expect(progress.state.done == 5 && progress.state.total == 5)
    }

    @Test func twoDownloadsNeverShareAPath() throws {
        let set = Destinations()
        let root = try scratch()
        defer { try? FileManager.default.removeItem(at: root) }
        let a = try #require(set.reserve(in: root, name: "a.txt"))
        let b = try #require(set.reserve(in: root, name: "A.txt"))
        #expect(a.path.lowercased() != b.path.lowercased(), "this Mac's disk ignores case")
        set.release([a])
        #expect(set.reserve(in: root, name: "a.txt") == a, "given back when done")
        #expect(set.reserve(in: root, name: "../../etc/x")?.deletingLastPathComponent().path == root.standardizedFileURL.path)
    }

    @Test func aLostPhoneEndsTheBatchSoon() async throws {
        let phone = FakePhone()
        let local = try scratch()
        defer { try? FileManager.default.removeItem(at: local) }
        let urls = (0..<10).map { local.appendingPathComponent("\($0).txt") }
        for url in urls { try write("x", to: url) }
        phone.isFull = true
        let o = try #require(await PhoneFileCopier.upload(PhoneFileCopier.sources(urls), into: "/", of: phone, taken: [],
                                                          onConflict: .skip, progress: BatchProgress()))
        #expect(phone.calls == PhoneFileCopier.maxFailures)
        #expect(o.text("uploaded") == "10 files not uploaded: Not enough free space")
    }

    @Test func cancelStopsBeforeTheNextFile() async throws {
        let phone = FakePhone()
        let local = try scratch()
        defer { try? FileManager.default.removeItem(at: local) }
        let urls = (0..<5).map { local.appendingPathComponent("\($0).txt") }
        for url in urls { try write("x", to: url) }
        let progress = BatchProgress()
        // The batch cancels itself from inside its second file.
        phone.onCopy = { if progress.state.done == 1 { withUnsafeCurrentTask { $0?.cancel() } } }
        let sources = PhoneFileCopier.sources(urls)
        let result = await Task {
            await PhoneFileCopier.upload(sources, into: "/", of: phone, taken: [], onConflict: .skip, progress: progress)
        }.value
        #expect(result == nil)
        #expect(phone.calls == 2)
    }

    @Test func localFoldersAreWalkedWhole() throws {
        let root = try scratch()
        defer { try? FileManager.default.removeItem(at: root) }
        try write("x", to: root.appendingPathComponent("a.txt"))
        try write("x", to: root.appendingPathComponent(".DS_Store"))
        try write("x", to: root.appendingPathComponent("sub/deep/b.txt"))
        try FileManager.default.createSymbolicLink(at: root.appendingPathComponent("loop"), withDestinationURL: root)
        let tree = PhoneFileCopier.walk(root, remote: "/Download/x")
        #expect(tree.folders == ["/Download/x", "/Download/x/sub", "/Download/x/sub/deep"])
        #expect(tree.files.map(\.remote).sorted() == ["/Download/x/a.txt", "/Download/x/sub/deep/b.txt"])
        #expect(tree.gap == PhoneFileCopier.linksLeft)
        let closed = root.appendingPathComponent("sub/deep")
        try FileManager.default.setAttributes([.posixPermissions: 0], ofItemAtPath: closed.path)
        defer { try? FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: closed.path) }
        #expect(PhoneFileCopier.walk(root, remote: "/Download/x").gap == PhoneFileCopier.unread)
    }

    @Test func twoOfOneNameInOneBatchBothArrive() async throws {
        for on in UploadConflict.allCases {
            let phone = FakePhone(["/Download/other.txt": "x"])
            let local = try scratch()
            defer { try? FileManager.default.removeItem(at: local) }
            for dir in ["a", "b"] { try write(dir, to: local.appendingPathComponent("\(dir)/photo.jpg")) }
            let sources = PhoneFileCopier.sources(["a/photo.jpg", "b/photo.jpg"].map(local.appendingPathComponent))
            let taken = try await PhoneFileCopier.names(in: "/Download", of: phone)
            let o = await PhoneFileCopier.upload(sources, into: "/Download", of: phone, taken: taken, onConflict: on, progress: BatchProgress())
            #expect(o?.done == 2 && o?.skipped == 0)
            #expect(phone.text("/Download/photo.jpg") == "a")
            #expect(phone.text("/Download/photo (2).jpg") == "b")
        }
    }

    @Test func aFolderThatCouldNotBeReadIsNamed() async throws {
        let phone = FakePhone()
        let local = try scratch()
        try write("x", to: local.appendingPathComponent("trip/a.txt"))
        let closed = local.appendingPathComponent("trip/closed")
        try FileManager.default.createDirectory(at: closed, withIntermediateDirectories: true)
        try FileManager.default.setAttributes([.posixPermissions: 0], ofItemAtPath: closed.path)
        defer {
            try? FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: closed.path)
            try? FileManager.default.removeItem(at: local)
        }
        let o = await PhoneFileCopier.upload(PhoneFileCopier.sources([local.appendingPathComponent("trip")]), into: "/", of: phone, taken: [],
                                             onConflict: .skip, progress: BatchProgress())
        #expect(o?.text("uploaded") == "1 file uploaded. A folder in it can't be read on this Mac")
    }

    @Test func aDropNeverReplacesWhatIsThere() async throws {
        let phone = FakePhone(["/a/photo.jpg": "one", "/b/photo.jpg": "two"])
        let down = try scratch()
        defer { try? FileManager.default.removeItem(at: down) }
        let url = down.appendingPathComponent("photo.jpg")
        for path in ["/a/photo.jpg", "/b/photo.jpg"] {
            let o = await PhoneFileCopier.copy(phone.item(path), to: url, replacing: false, from: phone, progress: BatchProgress())
            #expect(o?.done == 1)
        }
        #expect(try String(contentsOf: url, encoding: .utf8) == "one")
        #expect(try String(contentsOf: down.appendingPathComponent("photo (2).jpg"), encoding: .utf8) == "two")
        // The save panel asked.
        _ = await PhoneFileCopier.copy(phone.item("/b/photo.jpg"), to: url, replacing: true, from: phone, progress: BatchProgress())
        #expect(try String(contentsOf: url, encoding: .utf8) == "two")
    }

    @Test func aCancelledFolderLeavesNoEmptyFolders() async throws {
        let phone = FakePhone(["/trip/a/b/c.txt": "x", "/trip/d/e.txt": "y"])
        let down = try scratch()
        defer { try? FileManager.default.removeItem(at: down) }
        // Cancelled inside the first file, which then does not arrive.
        phone.onCopy = { [unowned phone] in
            withUnsafeCurrentTask { $0?.cancel() }
            phone.isOffline = true
        }
        let items = [phone.item("/trip")]
        let result = await Task {
            await PhoneFileCopier.download(items, into: down, from: phone, destinations: Destinations(), progress: BatchProgress())
        }.value
        #expect(result == nil)
        #expect(try FileManager.default.contentsOfDirectory(atPath: down.path).isEmpty)
    }

    @Test func movesSkipTakenNamesAndRoots() async {
        let phone = FakePhone(["/a.txt": "1", "/b.txt": "2", "/Music/b.txt": "3"])
        let moves = PhoneFiles.moves([phone.item("/a.txt"), phone.item("/b.txt")], into: "/Music")
        let r = await PhoneFileCopier.move(moves, on: phone)
        #expect(r.done == [.init(from: "/a.txt", to: "/Music/a.txt")])
        #expect(r.error == "A file or folder with that name already exists")
        #expect(phone.text("/Music/b.txt") == "3", "never over an existing file")
        let undo = await PhoneFileCopier.move(r.done.map(\.undone), on: phone)
        #expect(undo.error == nil && phone.text("/a.txt") == "1")
        let root = await PhoneFileCopier.move([.init(from: "/sdcard", to: "/x")], on: phone)
        #expect(root.done.isEmpty)
    }

    @Test func aRootAmongThemDeletesNothing() async {
        let phone = FakePhone(["/a.txt": "1", "/trip/b.txt": "2"])
        let refused = await PhoneFileCopier.delete([phone.item("/a.txt"), TestFile("x", dir: true, path: "/storage")], on: phone)
        #expect(refused != nil && phone.calls == 0)
        let done = await PhoneFileCopier.delete([phone.item("/a.txt"), phone.item("/trip")], on: phone)
        #expect(done == nil && phone.text("/a.txt") == nil && phone.text("/trip/b.txt") == nil)
    }

    @Test func progressReadsPlainly() {
        var s = BatchProgress.State()
        #expect(s.detail(doneBytes: nil, totalBytes: nil) == "Preparing…")
        #expect(s.fraction(part: 0.5) == 0)
        s.total = 1
        #expect(s.detail(doneBytes: 60 << 20, totalBytes: 96 << 20) == "60.0 MB of 96.0 MB")
        #expect(s.detail(doneBytes: nil, totalBytes: nil) == "")
        s.total = 12
        s.done = 2
        #expect(s.detail(doneBytes: 1, totalBytes: 2) == "3 of 12 files")
        #expect(abs(s.fraction(part: 0.4) - 0.2) < 1e-9)
        s.done = 12
        #expect(s.detail(doneBytes: nil, totalBytes: nil) == "12 of 12 files")
        #expect(s.fraction(part: 1) == 1)
    }
}

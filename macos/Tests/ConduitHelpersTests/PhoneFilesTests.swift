import Foundation
import Testing
@testable import ConduitHelpers

struct TestFile: PhoneFile, Equatable {
    var path: String
    var name: String
    var isDir = false
    var size: UInt64 = 1
    var mtimeMs: Int64 = 0
    var mime = ""

    init(_ name: String, dir: Bool = false, path: String? = nil, size: UInt64 = 1, mime: String = "") {
        self.name = name
        self.path = path ?? "/\(name)"
        isDir = dir
        self.size = size
        self.mime = mime
    }
}

/// The Linux app's `ui/phonefs/tests.rs`, with this app's wording.
@Suite struct PhoneFilesTests {
    @Test func aReplacedPictureGetsANewThumbnail() {
        var i = TestFile("a.jpg")
        #expect(FileThumbKey(i, px: 96) == nil, "no picture, no request")
        i.mime = "image/jpeg"
        let before = FileThumbKey(i, px: 96)
        #expect(before != nil)
        i.mtimeMs = 7
        #expect(FileThumbKey(i, px: 96) != before)
        #expect(FileThumbKey(i, px: 96) != FileThumbKey(i, px: 256))
        i.isDir = true
        #expect(FileThumbKey(i, px: 96) == nil)
    }

    @Test func thumbnailsStayInsideTheBudget() {
        let held: [(key: String, used: UInt64, bytes: Int)] = [("new", 9, 40), ("old", 1, 40), ("mid", 5, 40)]
        #expect(ThumbBudget.evict(held, budget: 100) == ["old"])
        #expect(ThumbBudget.evict(held, budget: 40) == ["old", "mid"])
        #expect(ThumbBudget.evict(held, budget: 120).isEmpty)
    }

    @Test func theNewestWishGoesFirstAFewAtATime() {
        var q = ThumbQueue<String>(limit: 2)
        for k in ["a", "b", "c", "d"] { q.want(k) }
        q.want("b")
        q.drop("d")
        #expect(q.next() == "c", "d scrolled away")
        #expect(q.next() == "b")
        #expect(q.next() == nil, "two are on their way")
        q.finished("c")
        #expect(q.next() == "a")
        q.finished("b")
        #expect(q.next() == nil)
        q.want("b")
        #expect(q.next() == "b", "asked again later")
        var twice = ThumbQueue<String>(limit: 1)
        twice.want("x")
        twice.want("x")
        twice.drop("x")
        #expect(twice.next() == "x", "the other cell still wants it")
        twice.clear()
        #expect(twice.next() == nil)
    }

    @Test func keepBothFindsAFreeName() {
        let taken: Set<String> = ["photo.jpg", "photo (2).jpg", "notes", ".env"]
        #expect(PhoneFiles.freeName("Photo.JPG", taken: taken) == "Photo (3).JPG", "the phone's storage ignores case")
        #expect(PhoneFiles.freeName("notes", taken: taken) == "notes (2)")
        #expect(PhoneFiles.freeName(".env", taken: taken) == ".env (2)")
        #expect(PhoneFiles.freeName("other.txt", taken: taken) == "other.txt")
    }

    @Test func onlySensibleMovesAreOffered() {
        let items = [TestFile("DCIM", dir: true, path: "/Pictures/DCIM"), TestFile("a.txt", path: "/Download/a.txt")]
        #expect(PhoneFiles.moves(items, into: "/Music").count == 2)
        #expect(PhoneFiles.moves(items, into: "/Download") == [.init(from: "/Pictures/DCIM", to: "/Download/DCIM")])
        #expect(PhoneFiles.moves(items, into: "/Pictures/DCIM/sub").count == 1, "never a folder into itself")
        #expect(PhoneFiles.moves(items, into: "/").map(\.to) == ["/DCIM", "/a.txt"])
        for root in ["/", "/sdcard", "/storage", "/storage/emulated/0"] {
            #expect(PhoneFiles.moves([TestFile("x", dir: true, path: root)], into: "/Music").isEmpty, "storage roots stay")
        }
        #expect(PhoneFiles.moves([TestFile("../up", path: "/Download/x")], into: "/Music").isEmpty, "a name is one name")
        let move = PhoneFiles.Move(from: "/a", to: "/b/a")
        #expect(move.undone == .init(from: "/b/a", to: "/a"))
    }

    @Test func storageRootsAreNeverDeletedNotEvenAmongOthers() {
        #expect(PhoneFiles.mayDelete([TestFile("a.txt")]))
        #expect(!PhoneFiles.mayDelete([TestFile]()))
        for root in ["/", "/sdcard", "/sdcard/", "/storage", "/storage/emulated/0"] {
            #expect(!PhoneFiles.mayDelete([TestFile("a.txt"), TestFile("x", dir: true, path: root)]))
        }
    }

    @Test func batchesSayWhatHappened() {
        var o = BatchOutcome()
        o.done = 12
        #expect(o.text("uploaded") == "12 files uploaded")
        o.skipped = 2
        #expect(o.text("uploaded") == "12 files uploaded · 2 skipped")
        o = BatchOutcome()
        o.done = 1
        o.fail("Not enough free space")
        o.fail("Something else")
        #expect(o.text("uploaded") == "1 of 3 files uploaded: Not enough free space")
        o = BatchOutcome()
        o.skipped = 1
        #expect(o.text("uploaded") == "1 file skipped")
        o = BatchOutcome()
        o.fail("Phone not connected")
        #expect(o.text("downloaded") == "1 file not downloaded: Phone not connected")
        #expect(BatchOutcome().text("uploaded") == "Nothing to copy")
        o = BatchOutcome()
        o.done = 2
        o.error = PhoneFileCopier.tooMany
        #expect(o.text("uploaded") == "2 files uploaded. Only the first 20,000 items fit in one go")
    }

    @Test func deletingSaysWhatGoes() {
        #expect(PhoneFiles.deleteQuestion([TestFile("a.txt")]) == "Delete \"a.txt\"? This cannot be undone.")
        #expect(PhoneFiles.deleteQuestion([TestFile("d", dir: true)]).contains("everything in it"))
        let two = PhoneFiles.deleteQuestion([TestFile("a"), TestFile("b")])
        #expect(two == "Delete 2 items? This cannot be undone.")
        #expect(PhoneFiles.deleteQuestion([TestFile("a"), TestFile("d", dir: true)]).contains("Folders go"))
    }

    @Test func theSelectionSumsFilesOnly() {
        let big = TestFile("a", size: 2 * 1024 * 1024)
        #expect(PhoneFiles.selectionText([TestFile("d", dir: true)]) == "d")
        #expect(PhoneFiles.selectionText([big]) == "a · 2.0 MB")
        #expect(PhoneFiles.selectionText([big, TestFile("d", dir: true, size: 4096)]) == "2 selected · 2.0 MB")
        #expect(PhoneFiles.selectionText([TestFile("c", dir: true), TestFile("d", dir: true)]) == "2 selected")
    }

    @Test func digitsAreGrouped() {
        #expect(PhoneFiles.grouped(0) == "0")
        #expect(PhoneFiles.grouped(4812) == "4,812")
        #expect(PhoneFiles.grouped(1_234_567) == "1,234,567")
        #expect(PhoneFiles.itemsText(1) == "1 item")
        #expect(PhoneFiles.title(count: 1, first: "a.txt") == "a.txt")
        #expect(PhoneFiles.title(count: 1200, first: "a.txt") == "1,200 items")
    }

    @Test func foldersHaveNamesInTexts() {
        #expect(PhoneFiles.folderName("/DCIM/Camera/") == "Camera")
        #expect(PhoneFiles.folderName("/").contains("top"))
        #expect(PhoneFiles.join("/", "a") == "/a")
        #expect(PhoneFiles.join("/Download", "a") == "/Download/a")
    }

    @Test func aMountedFileStaysInsideTheMount() {
        let mount = URL(fileURLWithPath: "/Volumes/Phone")
        #expect(PhoneFiles.url(of: "/DCIM/Camera/a b.jpg", below: mount)?.path == "/Volumes/Phone/DCIM/Camera/a b.jpg")
        #expect(PhoneFiles.url(of: "/../../etc/hosts", below: mount) == nil)
        #expect(PhoneFiles.url(of: "/", below: mount) == nil)
    }

    @Test func aTakenNameIsAskedAboutOnce() {
        let one = PhoneFiles.conflictQuestion(names: ["a.txt"], folder: "/Download")
        #expect(one.title == "\"a.txt\" is already there")
        #expect(one.message == "Download has something with this name.")
        let many = PhoneFiles.conflictQuestion(names: ["a", "b", "c", "d"], folder: "/")
        #expect(many.title == "4 items are already there")
        #expect(many.message == "The phone's storage has things named \"a\", \"b\", \"c\" and more.")
    }

    @Test func storageReadsPlainly() {
        #expect(PhoneFiles.usedText(used: 168 << 30, total: 256 << 30) == "168 GB used of 256 GB")
    }

    @Test func theLayoutIsRemembered() throws {
        let suite = "conduit.test.files.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        #expect(FilesLayout.stored(.filesLayout, in: defaults, fallback: .list) == .list)
        FilesLayout.tiles.store(.filesLayout, in: defaults)
        #expect(FilesLayout.stored(.filesLayout, in: defaults, fallback: .list) == .tiles)
        #expect(FilesLayout.stored(.filesMediaLayout, in: defaults, fallback: .tiles) == .tiles)
        defaults.set("columns", forKey: DefaultsKey.filesLayout.rawValue)
        #expect(FilesLayout.stored(.filesLayout, in: defaults, fallback: .list) == .list, "an unknown one is ignored")
        #expect(FilesLayout.list.other == .tiles)
    }
}

@Suite struct FileSelectionTests {
    private let order = ["a", "b", "c", "d", "e"]

    @Test func aClickSelectsOneAndCommandAddsOrTakesAway() {
        var s = FileSelection()
        s.click("b", in: order)
        s.click("d", command: true, in: order)
        #expect(s.paths == ["b", "d"])
        s.click("b", command: true, in: order)
        #expect(s.paths == ["d"])
        s.click("a", in: order)
        #expect(s.paths == ["a"])
    }

    @Test func shiftSelectsUpToTheClickInEitherDirection() {
        var s = FileSelection()
        s.click("c", in: order)
        s.click("e", shift: true, in: order)
        #expect(s.paths == ["c", "d", "e"])
        s.click("a", shift: true, in: order)
        #expect(s.paths == ["a", "b", "c"], "counted from the first click, not the last")
        s.click("e", command: true, in: order)
        s.click("d", command: true, shift: true, in: order)
        #expect(s.paths == ["a", "b", "c", "d", "e"], "⇧⌘ adds the range")
    }

    @Test func shiftWithoutAStartSelectsJustOne() {
        var s = FileSelection()
        s.click("d", shift: true, in: order)
        #expect(s.paths == ["d"])
        s.click("d", command: true, in: order)
        #expect(s.isEmpty)
        s.click("b", shift: true, in: order)
        #expect(s.paths == ["b"])
    }

    @Test func allAndNone() {
        var s = FileSelection()
        s.selectAll(order)
        #expect(s.count == 5)
        s.click("b", shift: true, in: order)
        #expect(s.paths == ["a", "b"])
        s.clear()
        #expect(s.isEmpty)
        s.selectAll([])
        #expect(s.isEmpty)
    }

    @Test func aRefreshKeepsWhatIsStillThere() {
        var s = FileSelection()
        s.click("b", in: order)
        s.click("d", command: true, in: order)
        s.keep(only: ["a", "b", "x"])
        #expect(s.paths == ["b"])
        s.click("x", shift: true, in: ["a", "b", "x"])
        #expect(s.paths == ["x"], "its start is gone")
        s.keep(only: [])
        #expect(s.isEmpty)
    }

    @Test func aPressSelectsAtOnceUnlessADragMayFollow() {
        func press(_ selected: Bool, command: Bool = false, shift: Bool = false, clicks: Int = 1) -> FilePress {
            FilePress(isSelected: selected, command: command, shift: shift, clicks: clicks)
        }
        #expect(press(false).selectsOnDown)
        #expect(!press(true).selectsOnDown, "the whole selection may be dragged")
        #expect(!press(true, command: true).selectsOnDown)
        #expect(press(true, shift: true).selectsOnDown)
        #expect(!press(true).opensOnUp)
        #expect(press(true, clicks: 2).opensOnUp)
        #expect(!press(true, clicks: 3).opensOnUp, "once per double-click")
        #expect(!press(true, command: true, clicks: 2).opensOnUp)
    }

    @Test func keysActOnlyWhenTheListHasThem() {
        func key(_ code: UInt16, _ c: String? = nil, command: Bool = false, other: Bool = false, on context: FilesKey.Context) -> FilesKey? {
            FilesKey.action(keyCode: code, character: c, command: command, otherModifiers: other, in: context)
        }
        let list = FilesKey.Context(hasItems: true)
        let picked = FilesKey.Context(hasItems: true, hasSelection: true)
        #expect(key(0, "a", command: true, on: list) == .selectAll)
        #expect(key(0, "a", on: list) == nil, "typing is typing")
        #expect(key(0, "a", command: true, other: true, on: list) == nil)
        #expect(key(0, "a", command: true, on: FilesKey.Context()) == nil)
        #expect(key(0x35, on: picked) == .clearSelection)
        #expect(key(0x35, on: list) == nil, "nothing to clear: Esc goes on")
        #expect(key(0x31, " ", on: picked) == .quickLook)
        #expect(key(0x33, command: true, on: picked) == .delete)
        #expect(key(0x33, on: picked) == nil, "⌫ alone deletes nothing")
        #expect(key(0x33, command: true, on: list) == nil)
        let walking = FilesKey.Context(isKeyboardNavigating: true, hasItems: true, hasSelection: true)
        #expect(key(0x31, " ", on: walking) == nil, "Space presses the control in focus")
        let typing = FilesKey.Context(isBusyElsewhere: true, hasItems: true, hasSelection: true)
        for (code, c, command) in [(UInt16(0), "a", true), (0x35, "", false), (0x31, " ", false), (0x33, "", true)] {
            #expect(key(code, c, command: command, on: typing) == nil, "the search field and questions keep their keys")
        }
    }
}

@Suite struct FilePreviewTests {
    @Test func whatIsShownKeepsItsNameAndNothingRuns() {
        #expect(FilePreview.copyName(for: TestFile("a.JPG", size: 9, mime: "image/jpeg")) == "a.JPG")
        #expect(FilePreview.copyName(for: TestFile("a.pdf", size: 9)) == "a.pdf")
        #expect(FilePreview.copyName(for: TestFile("clip.mp4", size: 200 << 20)) == "clip.mp4")
        #expect(FilePreview.copyName(for: TestFile("notes.txt", size: 9)) == "notes.txt")
        #expect(FilePreview.copyName(for: TestFile("index.html", size: 9)) == "index.html.txt", "a page is read, not run")
        #expect(FilePreview.copyName(for: TestFile("run.sh", size: 9)) == "run.sh.txt")
        #expect(FilePreview.copyName(for: TestFile("README", size: 9, mime: "text/plain")) == "README.txt")
    }

    @Test func theNameDecidesNotWhatThePhoneSaysItIs() {
        #expect(FilePreview.copyName(for: TestFile("evil.html", size: 9, mime: "image/png")) == "evil.html.txt")
        #expect(FilePreview.copyName(for: TestFile("evil.app", size: 9, mime: "image/png")) == nil)
        #expect(FilePreview.copyName(for: TestFile("../../a.png", size: 9, mime: "image/png")) == "a.png")
    }

    @Test func nothingToShow() {
        for name in ["a.svg", "a.apk", "a.zip", "a.m3u8", "a.webarchive", "a.webloc", "blob", "a.dmg"] {
            #expect(FilePreview.copyName(for: TestFile(name, size: 9)) == nil, "\(name)")
        }
        #expect(FilePreview.copyName(for: TestFile("d.jpg", dir: true, size: 9)) == nil)
        #expect(FilePreview.copyName(for: TestFile("a.jpg", size: 0)) == nil)
        #expect(FilePreview.copyName(for: TestFile("a.log", size: 9_000_000)) == nil)
        #expect(FilePreview.copyName(for: TestFile("film.mp4", size: 5 << 30)) == nil, "too much to fetch for a look")
    }
}

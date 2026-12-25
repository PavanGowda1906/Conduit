import Testing
@testable import ConduitHelpers

/// F-57: overlapping transfers, stale loads and endless paging.
@Suite struct FileBrowserCoreTests {
    @Test func pagingStopsAtTheCeilingAndOnAnEmptyPage() {
        var p = DirectoryPaging()
        let more = p.accept(pageCount: 500, hasMore: true)
        #expect(more)
        #expect(p.offset == 500)
        let again = p.accept(pageCount: 0, hasMore: true)
        #expect(!again, "an empty page never loops")
        var endless = DirectoryPaging()
        var pages = 0
        while endless.accept(pageCount: 500, hasMore: true) { pages += 1 }
        #expect(endless.truncated)
        #expect(endless.total == DirectoryPaging.maxEntries)
        #expect(pages < 1000)
        var done = DirectoryPaging()
        let last = done.accept(pageCount: 12, hasMore: false)
        #expect(!last)
        #expect(!done.truncated)
    }

    @Test func overlappingTransfersKeepTheIndicatorUntilTheLastEnds() {
        var c = TransferCounter()
        c.begin()
        c.begin()
        c.end()
        #expect(c.isBusy, "the second transfer is still running")
        c.end()
        #expect(!c.isBusy)
        c.end()
        #expect(c.active == 0, "never negative")
    }

    @Test func onlyTheNewestLoadPublishes() {
        var g = LoadGeneration()
        let first = g.next()
        let second = g.next()
        #expect(!g.isCurrent(first))
        #expect(g.isCurrent(second))
    }
}

@Suite struct FileSortTests {
    private struct Item { let name: String; var size: UInt64 = 0; var date: Int64 = 0; var isDir = false }

    private func names(_ items: [Item], _ key: FileSort.Key, _ order: FileSort.Order) -> [String] {
        FileSort.sorted(items, by: key, order, isDir: \.isDir, name: \.name, size: \.size, date: \.date).map(\.name)
    }

    @Test func theFirstClickShowsTheNewestAndTheLargest() {
        #expect(FileSort.Key.name.firstOrder == .ascending)
        #expect(FileSort.Key.size.firstOrder == .descending && FileSort.Key.date.firstOrder == .descending)
        #expect(FileSort.Order.descending.reversed == .ascending)
    }

    @Test func foldersFirstThenTheKeyThenTheName() {
        let items = [Item(name: "b", size: 5, date: 3), Item(name: "a10", size: 9, date: 1), Item(name: "a2", size: 5, date: 3),
                     Item(name: "Music", date: 2, isDir: true), Item(name: "DCIM", date: 2, isDir: true)]
        #expect(names(items, .name, .ascending) == ["DCIM", "Music", "a2", "a10", "b"])
        #expect(names(items, .name, .descending) == ["Music", "DCIM", "b", "a10", "a2"])
        // Equal ones keep the order of their names whichever way it goes.
        #expect(names(items, .size, .descending) == ["DCIM", "Music", "a10", "a2", "b"])
        #expect(names(items, .size, .ascending) == ["DCIM", "Music", "a2", "b", "a10"])
        #expect(names(items, .date, .descending) == ["DCIM", "Music", "a2", "b", "a10"])
    }

    @Test func manyEqualFilesAreNoTrouble() {
        let items = (0..<500).map { Item(name: "f\($0)", size: 1) }
        #expect(names(items, .size, .descending) == items.map(\.name))
    }
}

@Suite struct MediaPagingTests {
    @Test func pagesFollowWhileThereAreMore() {
        var p = MediaPaging()
        #expect(p.begin(shown: 0, total: 0) == nil)
        #expect(p.begin(shown: 200, total: 450) == 200)
        #expect(p.isLoading && p.begin(shown: 200, total: 450) == nil, "one at a time")
        #expect(p.accept(["c", "d"], shown: ["a", "b"], path: { $0 }) == ["c", "d"])
        #expect(p.begin(shown: 450, total: 450) == nil, "all there")
        #expect(p.begin(shown: MediaPaging.maxEntries, total: 90_000) == nil)
    }

    @Test func aFileIsNeverListedTwice() {
        var p = MediaPaging()
        _ = p.begin(shown: 2, total: 9)
        #expect(p.accept(["b", "c", "c"], shown: ["a", "b"], path: { $0 }) == ["c"])
        _ = p.begin(shown: 3, total: 9)
        #expect(p.accept(["b", "c"], shown: ["a", "b", "c"], path: { $0 }).isEmpty)
        #expect(!p.isLoading && p.begin(shown: 3, total: 9) == nil, "a wrong count does not ask for ever")
    }

    @Test func aFailedPageIsAskedForAgain() {
        var p = MediaPaging()
        _ = p.begin(shown: 200, total: 300)
        p.failed()
        #expect(p.begin(shown: 200, total: 300) == 200)
    }
}

/// Port of the Linux app's `on_session` test.
@Suite struct MountStepTests {
    @Test func theVolumeComesBackAfterADropOnly() {
        func step(_ active: Bool, _ mounted: Bool, _ pending: Bool, _ resume: Bool) -> MountStep {
            .next(isActive: active, isMounted: mounted, isEjectPending: pending, resume: resume)
        }
        #expect(step(false, true, false, false) == .ejectSoon)
        #expect(step(false, true, true, false) == .none)
        #expect(step(true, true, true, false) == .keep)
        #expect(step(true, false, false, true) == .mountAgain)
        #expect(step(true, false, false, false) == .none, "the user ejected it")
        #expect(step(false, false, false, true) == .none)
    }
}

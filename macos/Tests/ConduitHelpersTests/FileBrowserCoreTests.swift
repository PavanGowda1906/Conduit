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

import ConduitHelpers
import Foundation
import Testing

@Suite struct FileSearchTests {
    private struct Item: Equatable {
        let path: String
        var name: String { String(path.split(separator: "/").last ?? "") }
    }

    @Test func queryNormalizationAndMinimumLength() {
        #expect(FileSearch.normalizedQuery("  img \n") == "img")
        #expect(FileSearch.normalizedQuery("   ") == nil)
        #expect(!FileSearch.isPhoneQuery("a"))
        #expect(!FileSearch.isPhoneQuery(" a "))
        #expect(FileSearch.isPhoneQuery("ab"))
    }

    @Test func matchRankPrefersExactThenPrefixThenWordStart() {
        #expect(FileSearch.matchRank(name: "Invoice", query: "invoice") == 0)
        #expect(FileSearch.matchRank(name: "invoice.pdf", query: "INVOICE") == 1)
        #expect(FileSearch.matchRank(name: "invoices-2019.zip", query: "invoice") == 2)
        #expect(FileSearch.matchRank(name: "old-invoices.zip", query: "invoice") == 3)
        #expect(FileSearch.matchRank(name: "my invoice", query: "invoice") == 3)
        #expect(FileSearch.matchRank(name: "reinvoice.txt", query: "invoice") == 4)
        #expect(FileSearch.matchRank(name: "receipt.pdf", query: "invoice") == nil)
        #expect(FileSearch.matchRank(name: "anything", query: "") == nil)
    }

    @Test func rankedOrdersByMatchThenDepthAndDropsStaleResults() {
        let items = [
            Item(path: "/Documents/Archive/2019/invoice"),
            Item(path: "/Download/old-invoices.zip"),
            Item(path: "/invoice.pdf"),
            Item(path: "/Documents/invoices"),
            Item(path: "/Download/receipt.pdf"), // left over from a shorter query
        ]
        let ranked = FileSearch.ranked(items, query: " invoice ", name: \.name, path: \.path)
        #expect(ranked.map(\.path) == [
            "/Documents/Archive/2019/invoice",
            "/invoice.pdf",
            "/Documents/invoices",
            "/Download/old-invoices.zip",
        ])
        #expect(FileSearch.ranked(items, query: "  ", name: \.name, path: \.path).isEmpty)
    }

    @Test func locationLabelNamesTheParentFolders() {
        #expect(FileSearch.locationLabel(forPath: "/DCIM/Camera/a.jpg") == "Phone storage › DCIM › Camera")
        #expect(FileSearch.locationLabel(forPath: "/a.jpg") == "Phone storage")
    }

    @Test func torchRouteFollowsWhoHoldsTheCamera() {
        #expect(PhoneTorchRoute.choose(wirelessCameraActive: true, scrcpyCameraRunning: false, tunnelActive: true) == .wirelessCamera)
        #expect(PhoneTorchRoute.choose(wirelessCameraActive: false, scrcpyCameraRunning: true, tunnelActive: false) == .scrcpyCamera)
        #expect(PhoneTorchRoute.choose(wirelessCameraActive: false, scrcpyCameraRunning: false, tunnelActive: true) == .flashlight)
        #expect(PhoneTorchRoute.choose(wirelessCameraActive: false, scrcpyCameraRunning: false, tunnelActive: false) == .unavailable)
    }
}

@Suite struct FlashlightRestoreTests {
    @Test func relightsOnlyAfterABriefDropOfALitLight() {
        let t0 = Date(timeIntervalSince1970: 1000)
        var r = FlashlightRestore()
        r.disconnected(wasOn: true, at: t0)
        let brief = r.reconnected(at: t0.addingTimeInterval(1))
        let again = r.reconnected(at: t0.addingTimeInterval(2))
        #expect(brief)
        #expect(!again, "one-shot")

        r.disconnected(wasOn: true, at: t0)
        let late = r.reconnected(at: t0.addingTimeInterval(FlashlightRestore.window + 1))
        #expect(!late, "gone too long")

        r.disconnected(wasOn: false, at: t0)
        let wasOff = r.reconnected(at: t0.addingTimeInterval(1))
        #expect(!wasOff, "was off")

        r.disconnected(wasOn: true, at: t0)
        r.cancel()
        let cancelled = r.reconnected(at: t0.addingTimeInterval(1))
        #expect(!cancelled, "cancelled")
    }
}

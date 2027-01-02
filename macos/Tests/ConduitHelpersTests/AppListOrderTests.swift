import Testing
@testable import ConduitHelpers

/// Ported from the Linux app (`ui/apps/catalog.rs`, `ui/apps.rs`).
@Suite struct AppListOrderTests {
    private func app(_ package: String, _ label: String, _ updated: Int64) -> AppSortKey {
        AppSortKey(package: package, label: label, lastUpdateMs: updated)
    }

    private var apps: [AppSortKey] {
        [app("com.b.zebra", "zebra", 100), app("com.a.alpha", "Alpha", 300), app("com.c.mid", "Mid", 200)]
    }

    private func sort(_ mode: AppSort, recents: [String] = [], totals: [String: UInt64] = [:], pinned: [String] = []) -> [String] {
        AppListOrder.sorted(apps, by: mode, recents: recents, totals: totals, pinned: pinned, key: { $0 }).map(\.package)
    }

    @Test func eachOrder() {
        #expect(sort(.name) == ["com.a.alpha", "com.c.mid", "com.b.zebra"])
        #expect(sort(.recent) == ["com.a.alpha", "com.c.mid", "com.b.zebra"])
        #expect(sort(.recent, recents: ["com.b.zebra"]).first == "com.b.zebra")
        #expect(sort(.recent, recents: ["com.c.mid", "com.b.zebra"]) == ["com.c.mid", "com.b.zebra", "com.a.alpha"])
        // Largest first, unmeasured last.
        #expect(sort(.size, totals: ["com.c.mid": 100, "com.b.zebra": 50]) == ["com.c.mid", "com.b.zebra", "com.a.alpha"])
        #expect(sort(.size) == sort(.name))
    }

    @Test func pinnedAppsStandFirstInTheChosenOrder() {
        #expect(sort(.name, pinned: ["com.b.zebra"]) == ["com.b.zebra", "com.a.alpha", "com.c.mid"])
        #expect(sort(.name, pinned: ["com.b.zebra", "com.c.mid"]) == ["com.c.mid", "com.b.zebra", "com.a.alpha"])
        #expect(sort(.size, totals: ["com.a.alpha": 9], pinned: ["com.c.mid"]) == ["com.c.mid", "com.a.alpha", "com.b.zebra"])
        #expect(sort(.name, pinned: ["com.gone.app"]) == sort(.name))
    }

    @Test func tiesGoByNameThenPackage() {
        let same = [app("com.z.one", "Notes", 5), app("com.a.one", "notes", 5), app("com.m.blank", "  ", 5)]
        #expect(AppListOrder.sorted(same, by: .recent, key: { $0 }).map(\.package) == ["com.m.blank", "com.a.one", "com.z.one"])
    }

    @Test func theChoiceIsRememberedByKey() {
        for mode in AppSort.allCases { #expect(AppSort(stored: mode.rawValue) == mode) }
        #expect(AppSort(stored: "bogus") == .name)
        #expect(AppSort(stored: nil) == .name)
    }

    @Test func pinsParseValidateAndToggle() {
        let stored: [String: Any] = ["phone": ["com.a.b", "../evil", 3, "com.a.b", "com.c.d"] as [Any]]
        #expect(PackagesByPhone(stored: stored, max: 8).packages(for: "phone") == ["com.a.b", "com.c.d"])
        #expect(PackagesByPhone(stored: ["phone": "com.a.b"], max: 8).packages(for: "phone").isEmpty)
        #expect(PackagesByPhone(stored: nil, max: 8).packages(for: "phone").isEmpty)
        let pins = ["com.a.b"]
        #expect(PackageList.toggled("com.c.d", in: pins, max: 8) == ["com.a.b", "com.c.d"])
        #expect(PackageList.toggled("com.a.b", in: pins, max: 8).isEmpty)
        #expect(PackageList.toggled("com.c.d", in: pins, max: 1) == pins)
        #expect(PackageList.toggled("bad name", in: pins, max: 8) == pins)
    }

    @Test func recentsDedupeAndCap() {
        var list = PackageList.pushed("com.a.b", onto: [], max: 3)
        list = PackageList.pushed("com.c.d", onto: list, max: 3)
        list = PackageList.pushed("com.a.b", onto: list, max: 3)
        #expect(list == ["com.a.b", "com.c.d"])
        list = PackageList.pushed("com.e.f", onto: list, max: 2)
        #expect(list == ["com.e.f", "com.a.b"])
        #expect(PackageList.pushed("bad name", onto: list, max: 2) == list)
        #expect(PackageList.clean(["../x", "com.a.b", "com.a.b", "com.z.z"], max: 12) == ["com.a.b", "com.z.z"])
    }

    @Test func aPhonePairedAgainKeepsItsLists() {
        let all = PackagesByPhone().setting(["com.a.b"], for: "old")
        #expect(all.moving("old", to: "new").phones == ["new": ["com.a.b"]])
        #expect(all.setting(["com.c.d"], for: "new").moving("old", to: "new").phones == ["new": ["com.c.d"]], "the newer list stays")
        #expect(all.moving("else", to: "new") == all)
    }

    @Test func eachPhoneKeepsItsOwnList() {
        var all = PackagesByPhone().setting(["com.a.b"], for: "one").setting(["com.c.d"], for: "two")
        #expect(all.packages(for: "one") == ["com.a.b"])
        #expect(all.packages(for: "two") == ["com.c.d"])
        #expect(all.packages(for: nil).isEmpty)
        #expect(all.packages(for: "three").isEmpty)
        #expect(all.keeping(["two"]).phones == ["two": ["com.c.d"]])
        all = all.setting([], for: "one")
        #expect(all.phones == ["two": ["com.c.d"]])
    }

    @Test("apps among the Mac's own: gone from every phone's list at once, and all of them together")
    func withoutAndAll() {
        let lists = PackagesByPhone(["one": ["com.a", "com.b"], "two": ["com.b"]])
        #expect(lists.all == ["com.a", "com.b"])
        #expect(lists.without(["com.b"]) == PackagesByPhone(["one": ["com.a"]]))
        #expect(lists.without([]) == lists)
        #expect(lists.keeping(["two"]).all == ["com.b"])
    }
}

import ConduitHelpers
import CoreGraphics
import Foundation
import Testing

@Suite struct PinnedAppsTests {
    @Test func dedupesCapsAndDropsInvalidNames() {
        let names = ["com.android.settings", "com.android.settings", "com.a;b", "com", "org.mozilla.firefox"]
            + (1...20).map { "com.example.app\($0)" }
        let pinned = PinnedApps(names)
        #expect(pinned.packages.count == PinnedApps.maxCount)
        #expect(pinned.packages.prefix(2) == ["com.android.settings", "org.mozilla.firefox"])
        #expect(pinned.isFull)
        #expect(!pinned.contains("com.a;b"))
    }

    @Test func pinUnpinAndToggle() {
        var pinned = PinnedApps()
        var ok = pinned.pin("com.android.settings")
        #expect(ok)
        ok = pinned.pin("com.android.settings")
        #expect(ok)
        #expect(pinned.packages == ["com.android.settings"])
        ok = pinned.pin("com.a b")
        #expect(!ok)
        ok = pinned.toggle("org.mozilla.firefox")
        #expect(ok)
        #expect(pinned.packages == ["com.android.settings", "org.mozilla.firefox"])
        ok = pinned.toggle("com.android.settings")
        #expect(!ok)
        #expect(pinned.packages == ["org.mozilla.firefox"])
        pinned.unpin("org.mozilla.firefox")
        #expect(pinned.packages.isEmpty)
    }

    @Test func pinReturnsFalseWhenFull() {
        var pinned = PinnedApps((1...12).map { "com.example.app\($0)" })
        #expect(pinned.isFull)
        var ok = pinned.pin("com.example.extra")
        #expect(!ok)
        ok = pinned.toggle("com.example.extra")
        #expect(!ok)
        #expect(pinned.packages.count == 12 && !pinned.contains("com.example.extra"))
        // Already pinned still reports pinned.
        ok = pinned.pin("com.example.app3")
        #expect(ok)
    }

    @Test func roundTripsAsAJsonStringArray() throws {
        let pinned = PinnedApps(["com.android.settings", "org.mozilla.firefox"])
        let data = pinned.encoded()
        #expect(try JSONSerialization.jsonObject(with: data) as? [String] == ["com.android.settings", "org.mozilla.firefox"])
        #expect(PinnedApps.decode(data) == pinned)
        #expect(PinnedApps.defaultsKey == "conduit.pcMode.pinnedPackages")
    }

    @Test func decodeDropsTamperedEntries() {
        let json = #"["com.android.settings", 42, "com.a/.B", "$(reboot)", "com.android.settings", null, "org.mozilla.firefox"]"#
        #expect(PinnedApps.decode(Data(json.utf8)).packages == ["com.android.settings", "org.mozilla.firefox"])
        #expect(PinnedApps.decode(Data(#"{"a": "com.android.settings"}"#.utf8)).packages.isEmpty)
        #expect(PinnedApps.decode(Data("not json".utf8)).packages.isEmpty)
        #expect(PinnedApps.decode(nil).packages.isEmpty)
    }
}

@Suite struct TaskbarItemsTests {
    private func window(_ id: Int, _ component: String, zOrder: Int, visible: Bool = true) -> PhoneTask {
        PhoneTask(taskId: id, rootTaskId: id, displayId: 91, component: component,
                  bounds: PixelRect(left: 0, top: 0, right: 800, bottom: 600)!, isVisible: visible, zOrder: zOrder)
    }

    @Test func pinnedFirstThenRunningByAge() {
        let pinned = PinnedApps(["com.android.settings", "org.mozilla.firefox", "com.example.notes"])
        let windows = [
            window(12, "com.example.chat/.Main", zOrder: 0),
            window(11, "org.mozilla.firefox/org.mozilla.fenix.HomeActivity", zOrder: 1),
            window(14, "com.android.filemanager/.FileManagerActivity", zOrder: 2),
            window(13, "org.mozilla.firefox/org.mozilla.fenix.HomeActivity", zOrder: 3),
        ]
        let items = TaskbarItems.make(pinned: pinned, windows: windows)
        #expect(items.map(\.package) == [
            "com.android.settings", "org.mozilla.firefox", "com.example.notes", "com.example.chat", "com.android.filemanager",
        ])
        #expect(items.map(\.isPinned) == [true, true, true, false, false])
        #expect(items[0].taskIds.isEmpty && !items[0].isRunning)
        #expect(items[1].taskIds == [11, 13])
        #expect(items.map(\.isFocused) == [false, false, false, true, false])
    }

    @Test func buttonsStayWhereTheyAreWhenTheFocusMoves() {
        func order(_ top: Int) -> [String] {
            let ids = [top] + [7, 3, 9].filter { $0 != top }
            let windows = ids.enumerated().map { window($1, "com.example.app\($1)/.Main", zOrder: $0) }
            return TaskbarItems.make(pinned: PinnedApps(), windows: windows).map(\.package)
        }
        for top in [3, 7, 9] { #expect(order(top) == ["com.example.app3", "com.example.app7", "com.example.app9"]) }
    }

    /// The Linux app's `dock_click`.
    @Test func whatAClickDoes() {
        func click(_ ids: [Int], focused: Bool = false, minimized: Bool = false) -> TaskbarClick {
            TaskbarItem(package: "com.example.chat", isPinned: true, taskIds: ids, isFocused: focused, isMinimized: minimized).click
        }
        #expect(click([]) == .launch)
        #expect(click([5]) == .focus(5))
        #expect(click([5], minimized: true) == .focus(5))
        #expect(click([5], focused: true) == .minimize(5))
        #expect(click([5, 6], focused: true) == .choose && click([5, 6]) == .choose)
    }

    @Test func focusNeedsAVisibleTopWindow() {
        // After "show desktop" the desktop is on top and every window is hidden.
        let hidden = [window(5, "com.example.chat/.Main", zOrder: 1, visible: false),
                      window(6, "com.android.settings/.Settings", zOrder: 2, visible: false)]
        #expect(TaskbarItems.focusedWindow(in: hidden) == nil)
        #expect(TaskbarItems.make(pinned: PinnedApps(), windows: hidden).allSatisfy { !$0.isFocused })
        let shown = [window(6, "com.android.settings/.Settings", zOrder: 0)] + hidden
        #expect(TaskbarItems.focusedWindow(in: shown)?.taskId == 6)
    }

    @Test func explicitFocusOverridesThePoll() {
        let windows = [window(5, "com.example.chat/.Main", zOrder: 0), window(6, "com.android.settings/.Settings", zOrder: 1)]
        let items = TaskbarItems.make(pinned: PinnedApps(), windows: windows, focusedTaskId: 6)
        #expect(items.map(\.isFocused) == [false, true])
        #expect(TaskbarItems.make(pinned: PinnedApps(), windows: windows, focusedTaskId: nil).allSatisfy { !$0.isFocused })
    }
}

@Suite struct TaskbarFitTests {
    @Test func showsEverythingThatFits() {
        #expect(TaskbarFit.visibleCount(count: 5, available: 196, itemWidth: 36, spacing: 4, overflowWidth: 40) == 5)
        #expect(TaskbarFit.visibleCount(count: 0, available: 500, itemWidth: 36, spacing: 4, overflowWidth: 40) == 0)
    }

    @Test func keepsRoomForTheOverflowButton() {
        // 5 items need 196 pt; 195 pt holds 3 items (116) next to a 40 pt overflow button.
        #expect(TaskbarFit.visibleCount(count: 5, available: 195, itemWidth: 36, spacing: 4, overflowWidth: 40) == 3)
        #expect(TaskbarFit.visibleCount(count: 5, available: 60, itemWidth: 36, spacing: 4, overflowWidth: 40) == 0)
        #expect(TaskbarFit.visibleCount(count: 12, available: 1000, itemWidth: 36, spacing: 4, overflowWidth: 40) == 12)
        #expect(TaskbarFit.visibleCount(count: 3, available: -20, itemWidth: 36, spacing: 4, overflowWidth: 40) == 0)
    }
}

@Suite struct ScrcpyWindowPickTests {
    private func candidate(_ id: UInt32, pid: Int32, layer: Int = 0, w: CGFloat, h: CGFloat, onScreen: Bool = true) -> ScrcpyWindowCandidate {
        ScrcpyWindowCandidate(windowID: id, ownerPID: pid, layer: layer, bounds: CGRect(x: 10, y: 40, width: w, height: h),
                              isOnScreen: onScreen)
    }

    @Test func picksTheLargestNormalWindowOfThePid() {
        let list = [
            candidate(1, pid: 300, w: 2000, h: 1200),
            candidate(2, pid: 400, w: 1280, h: 800),
            candidate(3, pid: 400, w: 1600, h: 1000),
            candidate(4, pid: 400, layer: 25, w: 3000, h: 2000),
            candidate(5, pid: 400, w: 2400, h: 1400, onScreen: false),
        ]
        #expect(ScrcpyWindowPick.pick(list, pid: 400)?.windowID == 3)
    }

    @Test func returnsNilForOtherPidsOrHiddenWindows() {
        let list = [candidate(1, pid: 300, w: 2000, h: 1200), candidate(5, pid: 400, w: 2400, h: 1400, onScreen: false),
                    candidate(6, pid: 400, w: 0, h: 900)]
        #expect(ScrcpyWindowPick.pick(list, pid: 400) == nil)
        #expect(ScrcpyWindowPick.pick(list, pid: 999) == nil)
        #expect(ScrcpyWindowPick.pick([], pid: 300) == nil)
    }
}

@Suite struct TaskbarPlacementTests {
    @Test func convertsCGToAppKitCoordinates() {
        // A 1512x982 pt primary screen; a window 40 pt below its top edge.
        let cg = CGRect(x: 100, y: 40, width: 1200, height: 800)
        #expect(TaskbarPlacement.appKitRect(fromCG: cg, primaryScreenHeight: 982) == CGRect(x: 100, y: 142, width: 1200, height: 800))
    }

    @Test func stripSitsUnderTheWindowInsideTheScreen() {
        let visible = CGRect(x: 0, y: 0, width: 1512, height: 944)
        let window = CGRect(x: 156, y: 48, width: 1200, height: 868)
        #expect(TaskbarPlacement.strip(under: window, height: 48, visibleFrame: visible) == CGRect(x: 156, y: 0, width: 1200, height: 48))
        let low = CGRect(x: 156, y: 20, width: 1200, height: 868)
        #expect(TaskbarPlacement.strip(under: low, height: 48, visibleFrame: visible).minY == 0)
        #expect(TaskbarPlacement.strip(under: low, height: 48, visibleFrame: nil).minY == -28)
    }
}

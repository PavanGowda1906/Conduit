import Testing
@testable import ConduitHelpers

/// Ported from the Linux app (`ui/alerts.rs`, `features/notifications.rs`).
@Suite struct AlertsListTests {
    private struct Alert: Equatable {
        let key: String
        let fields: AlertFields
    }

    private func alert(_ key: String, _ package: String, _ app: String, _ title: String = "", _ text: String = "",
                       hidden: Bool = false) -> Alert {
        Alert(key: key, fields: AlertFields(package: package, appLabel: app, title: title, text: text, isHidden: hidden))
    }

    private var three: [Alert] {
        [alert("1", "a.chat", "Chat", "x"), alert("2", "b.mail", "Mail", "y"), alert("3", "a.chat", "Chat", "z")]
    }

    @Test func theListIsOneBlockOrOnePerApp() {
        func keys(_ byApp: Bool, _ items: [Alert]) -> [[String]] {
            AlertsList.blocks(items, byApp: byApp, package: \.fields.package).map { $0.map(\.key) }
        }
        #expect(keys(false, three) == [["1", "2", "3"]])
        #expect(keys(true, three) == [["1", "3"], ["2"]])
        #expect(keys(false, []).isEmpty)
        #expect(keys(true, []).isEmpty)
    }

    @Test func theFilterListsEachAppOnceByName() {
        #expect(AlertsList.apps(three.map(\.fields)) == [.init(package: "a.chat", name: "Chat"), .init(package: "b.mail", name: "Mail")])
        let odd = [alert("1", "z.app", "beta"), alert("2", "y.app", "Alpha"), alert("3", "x.noname", " ")]
        #expect(AlertsList.apps(odd.map(\.fields)).map(\.name) == ["Alpha", "beta", "x.noname"])
    }

    @Test func searchMatchesAppTitleTextButNotHiddenContent() {
        let i = alert("1", "com.example.chat", "Chat", "Ana", "Lunch at noon?").fields
        #expect(AlertsList.matches(i, query: ""))
        #expect(AlertsList.matches(i, query: "chat"))
        #expect(AlertsList.matches(i, query: "ANA"))
        #expect(AlertsList.matches(i, query: " noon "))
        #expect(AlertsList.matches(i, query: "noon chat"))
        #expect(!AlertsList.matches(i, query: "dinner"))
        // Even if content ever came along with a hidden alert, the search must not tell.
        let hidden = alert("2", "com.bank", "Bank", "secret", "secret", hidden: true).fields
        #expect(!AlertsList.matches(hidden, query: "secret"))
        #expect(AlertsList.matches(hidden, query: "bank"))
    }

    @Test func rowsSayWhenAnAlertLeft() {
        #expect(AlertsList.leftLine(removedMs: 0, nowMs: 1_000) == "Left just now")
        #expect(AlertsList.leftLine(removedMs: 60_000, nowMs: 3 * 60_000) == "Left 2 min ago")
        #expect(AlertsList.leftLine(removedMs: 0, nowMs: 3 * 3_600_000) == "Left 3 h ago")
        #expect(AlertsList.leftLine(removedMs: 0, nowMs: 50 * 3_600_000) == "Left 2 d ago")
        #expect(AlertsList.leftLine(removedMs: 9_000, nowMs: 0) == "Left just now")
    }

    @Test func mutedListRoundTripsAndValidates() {
        var muted = MutedApps()
        #expect(muted.packages.isEmpty)
        muted = muted.setting("com.whatsapp", muted: true)
        muted = muted.setting("com.example.chat", muted: true)
        muted = muted.setting("com.whatsapp", muted: true)
        muted = muted.setting("../bad", muted: true)
        #expect(muted.packages == ["com.example.chat", "com.whatsapp"])
        #expect(MutedApps(muted.packages) == muted)
        #expect(muted.contains("com.whatsapp"))
        muted = muted.setting("com.whatsapp", muted: false).setting("com.example.chat", muted: false)
        #expect(muted.packages.isEmpty)
        #expect(MutedApps(["../bad", "com.a.b", "com.a.b"]).packages == ["com.a.b"])
    }

    @Test func historyIsCappedNewestFirstAndUnique() {
        var earlier = EarlierAlerts<Int>()
        for n in 0..<(EarlierAlerts<Int>.maxCount + 5) {
            earlier.remember(n, key: "k\(n)", removedMs: Int64(n), isChecked: true)
        }
        #expect(earlier.entries.count == EarlierAlerts<Int>.maxCount)
        #expect(earlier.entries.first?.key == "k104")
        earlier.remember(7, key: "k50", removedMs: 999, isChecked: true)
        #expect(earlier.entries.count == EarlierAlerts<Int>.maxCount)
        #expect(earlier.entries.filter { $0.key == "k50" }.count == 1)
        #expect(earlier.entries.first?.removedMs == 999)
        earlier.forgetAll()
        #expect(earlier.entries.isEmpty)
    }

    /// Switched on later, "Hide Sensitive Apps" also covers what came in while it was off.
    @Test func hidingSensitiveAppsForgetsWhatWasNeverChecked() {
        var earlier = EarlierAlerts<String>()
        earlier.remember("while off", key: "1", removedMs: 1, isChecked: false)
        earlier.remember("while on", key: "2", removedMs: 2, isChecked: true)
        earlier.forgetUnchecked()
        #expect(earlier.entries.map(\.key) == ["2"])
    }

    @Test func longAppNamesAreCutOnTheButton() {
        #expect(AlertsList.short("Chat") == "Chat")
        #expect(AlertsList.short(String(repeating: "a", count: 22)).count == 22)
        #expect(AlertsList.short(String(repeating: "a", count: 40)) == String(repeating: "a", count: 21) + "…")
    }
}

@Suite struct AlertShelfTests {
    private struct Alert: ListedAlert, Equatable {
        var key: String
        var postTimeMs: Int64 = 0
        var isOngoing = false
        var isRunning = false
        var redacted = false
        var isTest = false
        var text = "content"
        var covered: Alert { Alert(key: key, postTimeMs: postTimeMs, isOngoing: isOngoing, redacted: true, isTest: isTest, text: "") }
    }

    @Test func anAlertThatLeavesThePhoneIsKeptUnderEarlier() {
        var shelf = AlertShelf<Alert>()
        shelf.keep(Alert(key: "a"), hiding: true)
        shelf.keep(Alert(key: "b"), hiding: true)
        shelf.retire("a", nowMs: 5)
        shelf.retire("a", nowMs: 6)
        #expect(shelf.active.keys.sorted() == ["b"])
        #expect(shelf.earlier.entries.map(\.key) == ["a"])
        #expect(shelf.earlier.entries.first?.removedMs == 5)
    }

    @Test func ongoingRowsAndTestAlertsLeaveNoTrace() {
        var shelf = AlertShelf<Alert>()
        shelf.keep(Alert(key: "music", isOngoing: true), hiding: true)
        shelf.keep(Alert(key: "test", isTest: true), hiding: true)
        shelf.keep(Alert(key: "gone"), hiding: true)
        shelf.keep(Alert(key: "download", isRunning: true), hiding: true)
        shelf.retire("music", nowMs: 1)
        shelf.sync([], hiding: true, nowMs: 2)
        #expect(shelf.active.isEmpty)
        #expect(shelf.earlier.entries.map(\.key) == ["gone"])
        shelf.keep(Alert(key: "dropped"), hiding: true)
        shelf.drop("dropped")
        #expect(shelf.earlier.entries.map(\.key) == ["gone"])
    }

    @Test func aSyncKeepsWhatLeftMeanwhileNewestFirst() {
        var shelf = AlertShelf<Alert>()
        for (key, time) in [("old", Int64(1)), ("new", 9), ("mid", 5), ("stays", 7)] {
            shelf.keep(Alert(key: key, postTimeMs: time), hiding: true)
        }
        shelf.sync([Alert(key: "stays", postTimeMs: 7), Alert(key: "fresh", postTimeMs: 10)], hiding: true, nowMs: 20)
        #expect(shelf.active.keys.sorted() == ["fresh", "stays"])
        #expect(shelf.earlier.entries.map(\.key) == ["new", "mid", "old"])
    }

    /// Switched on, "Hide Sensitive Apps" also holds for what came in while it was off, on the list
    /// and under Earlier, even when the phone does not answer.
    @Test func hidingCoversWhatCameInOpen() {
        var shelf = AlertShelf<Alert>()
        shelf.keep(Alert(key: "open, left"), hiding: false)
        shelf.retire("open, left", nowMs: 1)
        shelf.keep(Alert(key: "checked, left"), hiding: true)
        shelf.retire("checked, left", nowMs: 2)
        shelf.keep(Alert(key: "open"), hiding: false)
        shelf.keep(Alert(key: "checked"), hiding: true)
        shelf.keep(Alert(key: "test", isTest: true), hiding: false)
        #expect(shelf.coverUnchecked() == ["open"])
        #expect(shelf.active["open"]?.redacted == true)
        #expect(shelf.active["open"]?.text == "")
        #expect(shelf.active["checked"]?.text == "content")
        #expect(shelf.active["test"]?.text == "content")
        #expect(shelf.earlier.entries.map(\.key) == ["checked, left"])
    }

    @Test func readingAgainBringsBackWhatNeedNotBeHidden() {
        var shelf = AlertShelf<Alert>()
        shelf.keep(Alert(key: "chat", postTimeMs: 1), hiding: false)
        shelf.keep(Alert(key: "bank", postTimeMs: 1), hiding: false)
        shelf.keep(Alert(key: "newer", postTimeMs: 9, text: "second"), hiding: false)
        _ = shelf.coverUnchecked()
        shelf.show(again: [Alert(key: "chat", postTimeMs: 1), Alert(key: "bank", postTimeMs: 1).covered,
                           Alert(key: "newer", postTimeMs: 3, text: "first"), Alert(key: "unknown")], hiding: true)
        #expect(shelf.active["chat"]?.text == "content")
        #expect(shelf.active["bank"]?.redacted == true)
        #expect(shelf.active["newer"]?.redacted == true)
        #expect(shelf.active["unknown"] == nil)
        // Read under the switch: nothing is left to cover, and it may stay under Earlier.
        shelf.retire("chat", nowMs: 5)
        #expect(shelf.coverUnchecked() == ["newer"])
        #expect(shelf.earlier.entries.map(\.key) == ["chat"])
    }

    /// "Clear all" can be undone: until then the phone's alerts are only out of sight.
    @Test func whatIsBeingClearedIsOutOfSightAndCanComeBack() {
        var shelf = AlertShelf<Alert>()
        shelf.keep(Alert(key: "chat", postTimeMs: 1), hiding: true)
        shelf.keep(Alert(key: "mail", postTimeMs: 1), hiding: true)
        shelf.keep(Alert(key: "music", isOngoing: true), hiding: true)
        shelf.startClearing()
        #expect(shelf.shown.keys.sorted() == ["music"] && shelf.clearing == ["chat", "mail"])
        #expect(shelf.active.count == 3 && shelf.earlier.entries.isEmpty)
        shelf.bringBackAll()
        #expect(shelf.shown.count == 3)
    }

    @Test func nothingIsClearedThatNobodyHasSeen() {
        var shelf = AlertShelf<Alert>()
        shelf.keep(Alert(key: "chat", postTimeMs: 1), hiding: true)
        shelf.keep(Alert(key: "mail", postTimeMs: 1), hiding: true)
        shelf.keep(Alert(key: "gone", postTimeMs: 1), hiding: true)
        shelf.startClearing()
        // The same list once more, a new message in the chat, another alert, and one that left by itself.
        shelf.sync([Alert(key: "chat", postTimeMs: 1), Alert(key: "mail", postTimeMs: 1)], hiding: true, nowMs: 2)
        #expect(shelf.clearing == ["chat", "mail"])
        shelf.keep(Alert(key: "chat", postTimeMs: 3, text: "second"), hiding: true)
        shelf.keep(Alert(key: "new", postTimeMs: 4), hiding: true)
        #expect(shelf.clearing == ["mail"] && shelf.shown.keys.sorted() == ["chat", "new"])
        // The phone said yes to one, and no to the other.
        shelf.startClearing()
        shelf.retire("mail", nowMs: 5)
        shelf.bringBack("new")
        #expect(shelf.clearing == ["chat"] && shelf.shown.keys.sorted() == ["new"])
        shelf.drop("chat")
        #expect(shelf.clearing.isEmpty)
    }

    @Test func aFreshShelfHoldsNothingOfTheOldPhone() {
        var shelf = AlertShelf<Alert>()
        shelf.keep(Alert(key: "a"), hiding: true)
        shelf.keep(Alert(key: "b"), hiding: true)
        shelf.retire("a", nowMs: 1)
        shelf = AlertShelf()
        shelf.sync([Alert(key: "c")], hiding: true, nowMs: 2)
        #expect(shelf.active.keys.sorted() == ["c"])
        #expect(shelf.earlier.entries.isEmpty)
    }
}

@Suite struct AlertCountTests {
    /// Home, the Alerts page and its status line say the same thing in the same words.
    @Test func alertsAndQuietOnesAreCountedApart() {
        #expect(AlertsList.count(alerts: 0, quiet: 0) == "No alerts")
        #expect(AlertsList.count(alerts: 1, quiet: 0) == "1 alert")
        #expect(AlertsList.count(alerts: 3, quiet: 1) == "3 alerts · 1 ongoing or silent")
        #expect(AlertsList.count(alerts: 0, quiet: 4) == "No alerts · 4 ongoing or silent")
    }

    /// The phone's own "Screenshot saved" would lie on top of the picture Conduit shows.
    @Test func thePhonesOwnScreenshotNoteStaysBehindThePreview() {
        #expect(AlertsList.repeatsScreenshot(package: "com.vivo.smartshot"))
        #expect(AlertsList.repeatsScreenshot(package: "com.samsung.android.app.smartcapture"))
        #expect(!AlertsList.repeatsScreenshot(package: "com.whatsapp"))
        // Everything else the system says must not get lost.
        #expect(!AlertsList.repeatsScreenshot(package: "com.android.systemui"))
    }
}

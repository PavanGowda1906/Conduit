import Foundation
import Testing
@testable import ConduitHelpers

/// Which Home shows when, and what it says.
@Suite struct HomePageTests {
    private func page(paired: Bool? = true, connected: Bool = false, stopped: Bool = false, lost: TimeInterval? = nil) -> HomePage {
        HomePage(isPaired: paired, isConnected: connected, isStopped: stopped, lostFor: lost)
    }

    @Test func thePageFollowsThePhone() {
        #expect(page(paired: nil) == .loading && page(paired: false) == .guide)
        #expect(page(connected: true) == .connected && page() == .away && page(stopped: true) == .away)
    }

    /// Unplugging the cable breaks the link for a second or two: Home must not jump.
    @Test func aShortLossChangesNothing() {
        #expect(page(lost: 0) == .connected && page(lost: 3.9) == .connected)
        #expect(page(lost: 4) == .away && page(lost: 3600) == .away)
        #expect(page(stopped: true, lost: 1) == .away, "the user's own Disconnect shows at once")
        #expect(page(paired: false, lost: 1) == .guide, "so does unpairing")
    }

    @Test func theLinkHasEverydayWords() {
        #expect(LinkWay(nil) == .cable && LinkWay(.usbTether) == .cable && LinkWay(.wifi) == .wifi)
        #expect(LinkWay(.ethernet).name == "Ethernet" && LinkWay(.unknown).connected == "Connected over the network")
        #expect(PhoneLine.connected(.cable, battery: 82, isCharging: true) == "Connected by cable · 82%, charging")
        #expect(PhoneLine.connected(.wifi, battery: 82, isCharging: false) == "Connected over Wi-Fi · 82%")
        #expect(PhoneLine.connected(.wifi, battery: nil, isCharging: false) == "Connected over Wi-Fi")
    }

    @Test func lastSeenIsLeftOutWhenNobodyKnows() {
        let now = Date(timeIntervalSince1970: 1_800_000_000)
        #expect(PhoneLine.away(lastSeen: now.addingTimeInterval(-3700), now: now) == "Not connected · last seen 1 h ago")
        #expect(PhoneLine.away(lastSeen: nil, now: now) == "Not connected")
    }

    @Test func thePanelHasTheNumbers() {
        #expect(PhoneLine.details(delay: 3, temperature: "31.2°C", android: "Android 16") == "3 ms · 31.2°C · Android 16")
        #expect(PhoneLine.details(delay: nil, temperature: nil, android: "Android 16") == "Android 16")
    }
}

@Suite struct AwayCardTests {
    private func card(_ trouble: HomeStep.Trouble = .none, ways: AwayCard.Ways = .any, here: Bool = false, stopped: Bool = false,
                      problem: String? = nil, phones: Int = 1) -> AwayCard {
        let step = HomeStep.next(isConnected: false, isPaired: true, pairedPhones: phones, isStopped: stopped, trouble: trouble)
        return AwayCard(name: "Pixel", step: step, trouble: trouble, ways: ways, isHere: here, isStopped: stopped, problem: problem)
    }

    @Test func itLooksForThePhoneAndSaysWhatHelps() {
        #expect(card().title == "Looking for Pixel…" && card().isSearching)
        #expect(card().text == "Plug in the cable, or bring the phone onto the same Wi-Fi with Conduit open. It connects by itself.")
        #expect(!card(ways: .cableOnly).text.contains("bring the phone") && !card(ways: .wifiOnly).text.contains("Plug in"))
        // "Your phone isn't answering" is what the title says.
        #expect(card(.notThere, problem: "No answer").problem == nil)
        #expect(card(.other, problem: "It broke off").problem == "It broke off")
    }

    @Test func aPhoneThatIsHereIsNotLookedFor() {
        #expect(card(here: true).title == "Connecting to Pixel…" && !card(here: true).text.contains("Plug in the cable"))
    }

    @Test func afterDisconnectNothingLooksForIt() {
        let stopped = card(stopped: true)
        #expect(stopped.title == "Pixel is disconnected" && !stopped.isSearching && stopped.text.contains("Click Connect"))
        #expect(!card(ways: .wifiOnly, stopped: true).text.contains("cable"))
    }

    @Test func whatOnlyTheUserCanDoIsTheWholeCard() {
        let refused = card(.keyRefused, problem: "Rejected")
        #expect(refused.title == "Pixel doesn't know this Mac any more" && refused.problem == nil && !refused.isSearching)
        // With several phones the "no" can be another one's.
        #expect(card(.keyRefused, problem: "Rejected", phones: 2).title == "Looking for Pixel…")
        #expect(card(.endsOnThePhone, problem: "Tap Reconnect").text == "Tap Reconnect")
        #expect(card(.blockedByMacos, problem: "Allow it").text == "Allow it" && !card(.blockedByMacos).text.isEmpty)
    }
}

@Suite struct ScreenNeedTests {
    private func need(scrcpy: Bool = true, itself: Bool = true, _ change: (inout WirelessScrcpyStatus) -> Void = { _ in }) -> ScreenNeed? {
        var s = WirelessScrcpyStatus()
        s.tunnelActive = true
        s.supported = true
        s.peerKnown = true
        s.onWifi = true
        change(&s)
        return .now(route: .unavailable("x"), hasScrcpy: scrcpy, wireless: s, turnsOnByItself: itself)
    }

    @Test func whatIsPossibleNeedsNothing() {
        let off = WirelessScrcpyStatus()
        for route in [PhoneStreamRoute.usbScrcpy, .bridgeScrcpy, .wirelessH264] {
            #expect(ScreenNeed.now(route: route, hasScrcpy: true, wireless: off, turnsOnByItself: true) == nil)
        }
    }

    @Test func theNextStepIsNamed() {
        #expect(need()?.step == "Switch on Wireless debugging")
        #expect(need { $0.cableOnly = true }?.step == "Plug in the cable once", "Android 9 and 10 have no Wireless debugging")
        #expect(need { $0.onWifi = false }?.step == "Plug in the cable once")
        #expect(need { $0.supported = false }?.step == "Update Conduit on the phone")
        #expect(need(scrcpy: false)?.explained == .tools)
        #expect(need(itself: false)?.step == "Turn it on in Settings" && need { $0.userDisarmed = true }?.step == "Turn it on in Settings")
        // After a restart of the phone the user's own "off" isn't what is in the way.
        #expect(need { $0.enabled = true; $0.rememberedPort = 5555; $0.cableOnly = true }?.sentence?.contains("was restarted") == true)
    }

    @Test func whatPassesByItselfAsksForNothing() {
        let passing = [need { $0.busy = "…" }, need { $0.armedPort = 5555 }, need { $0.tunnelActive = false }, need { $0.supported = false; $0.peerKnown = false }]
        #expect(passing.allSatisfy { $0 != nil && $0?.sentence == nil && $0?.explained == nil })
    }

    /// The words on a tile are few; the sentence above says it all, once.
    @Test func stepsAreShortAndTheNoticeSaysTheRest() {
        let all = [need(), need(scrcpy: false), need(itself: false), need { $0.cableOnly = true }, need { $0.supported = false }, .cable].compactMap { $0 }
        #expect(all.count == 6 && all.allSatisfy { $0.step.split(separator: " ").count <= 5 })
        let notices = HomeNotice.all(isConnected: true, cable: .absent, alertsBlocked: true, allFilesAccess: nil, screen: need())
        #expect(notices.map(\.id) == ["alertsOff", "screen"] && notices[1].explained == .wirelessMirroring)
        #expect(HomeNotice.all(isConnected: false, cable: .absent, alertsBlocked: false, allFilesAccess: nil, screen: need()).isEmpty)
        #expect(HomeNotice.all(isConnected: true, cable: .absent, alertsBlocked: false, allFilesAccess: nil, screen: need { $0.busy = "…" }).isEmpty)
    }
}

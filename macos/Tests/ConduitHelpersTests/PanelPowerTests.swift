import ConduitHelpers
import Testing

@Suite struct PanelPowerTests {
    /// Feeds `events` in order and returns every effect.
    private func run(_ p: inout PanelPower, _ events: PanelPower.Event...) -> [PanelPower.Effect] {
        events.flatMap { p.handle($0) }
    }

    private func darkPanel() -> PanelPower {
        var p = PanelPower()
        _ = p.handle(.reported(on: false))
        return p
    }

    // The user's bug: the mirror started with "Turn Screen Off", then the shortcut sent "off" again.
    @Test func firstToggleAfterStartingDarkTurnsThePanelOn() {
        var p = PanelPower()
        #expect(run(&p, .reported(on: false)) == [.rememberDark])
        #expect(p.isOff)
        #expect(run(&p, .request(off: !p.isOff)) == [.signal(on: true), .relight])
        #expect(!p.isOff)
    }

    @Test func offIsConfirmedByThePhoneNotAssumed() {
        var p = PanelPower()
        #expect(run(&p, .request(off: true)) == [.rememberDark, .signal(on: false), .awaitConfirmation(token: 1)])
        #expect(p.phase == .turningOff)
        #expect(run(&p, .reported(on: false)) == [.announce(.turnedOff)])
        #expect(p.phase == .off)
        // The deadline of a confirmed request does nothing.
        #expect(run(&p, .confirmationTimedOut(token: 1)).isEmpty)
        #expect(p.phase == .off)
    }

    // scrcpy says "on" while the glass stays black (V2437), so only the relight settles it.
    @Test func onIsDoneOnlyWhenTheRelightIsDone() {
        var p = darkPanel()
        _ = p.handle(.request(off: false))
        #expect(run(&p, .reported(on: true)).isEmpty)
        #expect(p.phase == .turningOn)
        #expect(run(&p, .relit(true)) == [.announce(.turnedOn)])
        #expect(p.phase == .on)
    }

    @Test func aFailedRelightStaysOffAndSaysSo() {
        var p = darkPanel()
        _ = p.handle(.request(off: false))
        #expect(run(&p, .relit(false)) == [.announce(.onFailed)])
        #expect(p.isOff)
    }

    @Test func anUnconfirmedOffRetriesOnceThenLightsThePanel() {
        var p = PanelPower()
        _ = p.handle(.request(off: true))
        #expect(run(&p, .confirmationTimedOut(token: 1)) == [.signal(on: false), .awaitConfirmation(token: 2)])
        #expect(run(&p, .confirmationTimedOut(token: 1)).isEmpty)
        #expect(run(&p, .confirmationTimedOut(token: 2)) == [.announce(.offFailed), .signal(on: true), .relight])
        #expect(run(&p, .relit(true)).isEmpty)
        #expect(p.phase == .on)
    }

    // An "off" must never land between the relight's two halves.
    @Test func aPressDuringTheRelightWaitsForIt() {
        var p = darkPanel()
        _ = p.handle(.request(off: false))
        #expect(run(&p, .request(off: true)).isEmpty)
        #expect(p.isOff)
        #expect(run(&p, .relit(true)) == [.rememberDark, .signal(on: false), .awaitConfirmation(token: 1)])
    }

    @Test func aDoublePressEndsWhereItStarted() {
        var p = PanelPower()
        _ = p.handle(.request(off: true))
        #expect(run(&p, .request(off: false)).isEmpty)
        #expect(!p.isOff)
        #expect(run(&p, .reported(on: false)) == [.signal(on: true), .relight])
        _ = p.handle(.relit(true))
        #expect(p.phase == .on)

        var q = darkPanel()
        _ = run(&q, .request(off: false), .request(off: true), .request(off: false))
        #expect(run(&q, .relit(true)) == [.announce(.turnedOn)])
    }

    // scrcpy's own keys in its window (MOD+O, MOD+Shift+O).
    @Test func scrcpysOwnKeysKeepTheStateRight() {
        var p = PanelPower()
        #expect(run(&p, .reported(on: false)) == [.rememberDark])
        #expect(run(&p, .reported(on: true)) == [.relight])
        #expect(p.phase == .turningOn)
    }

    @Test func endingTheMirrorDarkRelightsThePanel() {
        for start in [[PanelPower.Event.reported(on: false)], [.request(off: true)]] {
            var p = PanelPower()
            start.forEach { _ = p.handle($0) }
            #expect(run(&p, .sessionEnded) == [.relight])
            #expect(!p.isOff)
            #expect(run(&p, .relit(true)).isEmpty)
            #expect(p.phase == .on)
        }
        // Lit as far as Conduit knows, but the phone may be asleep: it is still looked after.
        var lit = PanelPower()
        #expect(run(&lit, .sessionEnded) == [.relight])
        #expect(run(&lit, .relit(true)).isEmpty)
    }

    // The link dropped: nothing owns the panel any more, the journal restores it on reconnect.
    @Test func anUnreachablePhoneAtTheEndLeavesItToTheJournal() {
        var p = darkPanel()
        #expect(run(&p, .sessionEnded, .relit(false)) == [.relight])
        #expect(!p.isOff)
        #expect(p.phase == .on)
    }

    @Test func endingDuringARelightDoesNotStartASecondOne() {
        var p = darkPanel()
        _ = run(&p, .request(off: false), .request(off: true))
        #expect(run(&p, .sessionEnded).isEmpty)
        #expect(run(&p, .relit(true)).isEmpty)
        #expect(p.phase == .on)
    }

    // A new mirror that starts dark while the last one's relight still runs ends up dark.
    @Test func aNewDarkMirrorDuringTheLastRelightIsHonoured() {
        var p = darkPanel()
        _ = run(&p, .sessionEnded, .sessionStarted)
        #expect(run(&p, .reported(on: false)).isEmpty)
        #expect(run(&p, .relit(true)) == [.rememberDark, .signal(on: false), .awaitConfirmation(token: 1)])
    }

    // The user woke the phone with its power button, which scrcpy does not report. A double-tap then
    // proves the glass is lit: it goes dark again instead of being taken for "already off".
    @Test func aDoubleTapOnLitGlassDarkensItWhateverWasBelieved() {
        var p = darkPanel()
        #expect(run(&p, .doubleTapped) == [.rememberDark, .signal(on: false), .awaitConfirmation(token: 1)])
        #expect(run(&p, .reported(on: false)) == [.announce(.turnedOff)])
        var lit = PanelPower()
        #expect(run(&lit, .doubleTapped) == [.rememberDark, .signal(on: false), .awaitConfirmation(token: 1)])
        // Already on its way: nothing more to do.
        #expect(run(&lit, .doubleTapped).isEmpty)
        #expect(lit.phase == .turningOff && lit.isOff)
    }

    @Test func parsesOnlyTheServersPanelLines() {
        #expect(PanelPowerLog.parse(line: "[server] INFO: Device display turned off") == false)
        #expect(PanelPowerLog.parse(line: "[server] INFO: Device display turned on") == true)
        #expect(PanelPowerLog.parse(line: "[server] INFO: Restoring display power") == nil)
        #expect(PanelPowerLog.parse(line: "INFO: Device display turned off") == nil)
        #expect(PanelPowerLog.parse(line: "[server] INFO: Device display turned off by x") == nil)
    }
}

@Suite struct DarkPanelsTests {
    @Test func onlyThePhoneLeftDarkIsLit() {
        var dark = DarkPanels(stored: nil)
        #expect(dark.isEmpty && !dark.concerns("A") && !dark.concerns(nil))
        dark.add("A")
        dark = DarkPanels(stored: dark.phones)
        #expect(dark.concerns("A") && !dark.concerns("B") && !dark.concerns(nil))
        dark.remove("B")
        #expect(dark.concerns("A"), "another phone's light changes nothing")
        dark.add("B")
        dark.remove("A")
        #expect(dark.phones == ["B"])
    }

    /// The panel can go dark before the phone has told its number, and older versions noted only a yes.
    @Test func aPhoneWithoutANumberIsWhicheverComesNext() {
        var dark = DarkPanels(stored: true)
        #expect(dark.concerns("A") && dark.concerns(nil))
        dark.remove("A")
        #expect(dark.isEmpty && DarkPanels(stored: false).isEmpty)
        dark.add(nil)
        dark.add("A")
        #expect(dark.phones == ["A"], "its number replaces the note without one")
    }
}

import ConduitHelpers
import Foundation
import Testing

@Suite struct PhoneSoundTests {
    private let start = Date(timeIntervalSince1970: 1_000_000)

    private func now(streaming: Bool = false, carried: Bool = false, reachable: Bool = true) -> PhoneSound.Now {
        PhoneSound.Now(isStreaming: streaming, isCarried: carried, isReachable: reachable)
    }

    private func onMac() -> PhoneSound {
        var s = PhoneSound()
        s.choose(.mac)
        return s
    }

    @Test func staysOnThePhoneUntilTheMacIsChosen() {
        var s = PhoneSound()
        #expect(s.output(isCarried: false) == .phone)
        #expect(s.step(now(), at: start) == .none)
        s.choose(.mac)
        #expect(s.output(isCarried: false) == .mac)
        #expect(s.step(now(), at: start) == .start)
        #expect(s.step(now(streaming: true), at: start) == .none)
        s.choose(.phone)
        #expect(s.step(now(streaming: true), at: start) == .stop)
        #expect(s.step(now(), at: start) == .none)
    }

    // A mirror that was opened with its own sound: never two streams, or everything is heard twice.
    @Test func aWindowWithItsOwnSoundIsNotDoubled() {
        var s = PhoneSound()
        #expect(s.output(isCarried: true) == .mac)
        #expect(s.step(now(carried: true), at: start) == .none)
        s.choose(.mac)
        #expect(s.step(now(carried: true), at: start) == .none)
        #expect(s.step(now(streaming: true, carried: true), at: start) == .stop)
        // The window closed.
        #expect(s.step(now(), at: start) == .start)
    }

    @Test func aStreamThatEndsIsTriedAgainAFewTimes() {
        var s = onMac()
        #expect(s.ended(after: 0.5, at: start) == 1)
        #expect(s.step(now(), at: start) == .none)
        #expect(s.step(now(), at: start + 1) == .start)
        #expect(s.ended(after: 0.5, at: start + 2) == 3)
        #expect(s.ended(after: 0.5, at: start + 6) == 6)
        #expect(s.ended(after: 0.5, at: start + 13) == nil)
        #expect(s.output(isCarried: false) == .phone)
        #expect(s.step(now(), at: start + 60) == .none)
    }

    @Test func aStreamThatPlayedForAWhileStartsTheCountAnew() {
        var s = onMac()
        #expect(s.ended(after: 0.5, at: start) == 1)
        #expect(s.ended(after: 0.5, at: start + 2) == 3)
        #expect(s.ended(after: 600, at: start + 610) == 1)
    }

    @Test func aNewChoiceStartsTheCountAnew() {
        var s = onMac()
        for i in 0..<4 { _ = s.ended(after: 0, at: start + Double(i)) }
        s.choose(.mac)
        #expect(s.step(now(), at: start + 5) == .start)
        #expect(s.ended(after: 0, at: start + 6) == 1)
    }

    // Music must not jump to the Mac when the phone comes home hours later.
    @Test func aShortDropIsBridgedAndALongOneIsNot() {
        var s = onMac()
        #expect(s.step(now(reachable: false), at: start) == .none)
        #expect(s.step(now(reachable: false), at: start + 50) == .none)
        #expect(s.step(now(), at: start + 90) == .start)

        #expect(s.step(now(reachable: false), at: start + 200) == .none)
        #expect(s.step(now(), at: start + 200 + 121) == .none)
        #expect(s.output(isCarried: false) == .phone)
    }
}

@Suite struct PlayerQuirkTests {
    // SimpMusic 2.9.0 hands the click to its inner player, which then loops the song while the app still says "off".
    @Test func simpMusicDoesNotFollowRepeatFromOutside() {
        #expect(PlayerQuirks.refusal(button: "repeat", package: "com.maxrave.simpmusic") != nil)
        #expect(PlayerQuirks.refusal(button: "shuffle", package: "com.maxrave.simpmusic") == nil)
        #expect(PlayerQuirks.refusal(button: "repeat", package: "com.example.player") == nil)
    }
}

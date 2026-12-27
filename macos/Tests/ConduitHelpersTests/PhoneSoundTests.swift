import ConduitHelpers
import Foundation
import Testing

@Suite struct PhoneSoundTests {
    private let start = Date(timeIntervalSince1970: 1_000_000)

    private func now(streaming: Bool = false, carried: Bool = false, wanted: Bool = false, reachable: Bool = true) -> PhoneSound.Now {
        PhoneSound.Now(isStreaming: streaming, isCarried: carried, isWanted: wanted, isReachable: reachable)
    }

    private func onMac() -> PhoneSound {
        var s = PhoneSound()
        s.choose(.mac)
        return s
    }

    @Test func staysOnThePhoneUntilTheMacIsChosen() {
        var s = PhoneSound()
        #expect(s.output(now()) == .phone)
        #expect(s.step(now(), at: start) == .none)
        s.choose(.mac)
        #expect(s.output(now()) == .mac)
        #expect(s.step(now(), at: start) == .start)
        #expect(s.step(now(streaming: true), at: start) == .none)
        s.choose(.phone)
        #expect(s.step(now(streaming: true), at: start) == .stop)
        #expect(s.step(now(), at: start) == .none)
    }

    // A mirror that was opened with its own sound: never two streams, or everything is heard twice.
    @Test func aWindowWithItsOwnSoundIsNotDoubled() {
        var s = PhoneSound()
        #expect(s.output(now(carried: true)) == .mac)
        #expect(s.step(now(carried: true), at: start) == .none)
        s.choose(.mac)
        #expect(s.step(now(carried: true), at: start) == .none)
        #expect(s.step(now(streaming: true, carried: true), at: start) == .stop)
        // The window closed.
        #expect(s.step(now(), at: start) == .start)
    }

    // Over Wi-Fi a window opens without sound, and the stream plays it for as long as the window is open.
    @Test func aWindowThatNeedsTheStreamHasItUntilItCloses() {
        var s = PhoneSound()
        #expect(s.output(now(wanted: true)) == .mac)
        #expect(s.step(now(wanted: true), at: start) == .start)
        #expect(s.step(now(streaming: true, wanted: true), at: start) == .none)
        #expect(s.step(now(streaming: true), at: start + 60) == .stop)
        #expect(s.output(now()) == .phone)
    }

    @Test func thePhoneCanBeChosenBesideAnOpenWindow() {
        var s = PhoneSound()
        s.choose(.phone)
        #expect(s.output(now(wanted: true)) == .phone)
        #expect(s.step(now(streaming: true, wanted: true), at: start) == .stop)
        #expect(s.step(now(wanted: true), at: start + 1) == .none)
        s.choose(.mac)
        #expect(s.step(now(wanted: true), at: start + 2) == .start)
        // Only for the windows open now: the next one brings its sound again.
        s.choose(.phone)
        #expect(s.step(now(), at: start + 3) == .none)
        #expect(s.step(now(wanted: true), at: start + 4) == .start)
    }

    // A recording plays its own sound; one more window beside it must not.
    @Test func aRecordingBesideTheStreamDoesNotOpenTheNextWindowWithSound() {
        #expect(onMac().hasItsOwnStream(now(carried: true)))
        #expect(PhoneSound().hasItsOwnStream(now(carried: true, wanted: true)))
        #expect(!PhoneSound().hasItsOwnStream(now(carried: true)))
        #expect(!PhoneSound().hasItsOwnStream(now()))
    }

    @Test func theMacStaysChosenWhenTheWindowCloses() {
        var s = onMac()
        #expect(s.step(now(streaming: true, wanted: true), at: start) == .none)
        #expect(s.step(now(streaming: true), at: start + 1) == .none)
    }

    @Test func aStreamThatKeepsFailingBesideAWindowLeavesTheSoundOnThePhone() {
        var s = PhoneSound()
        for i in 0..<4 { _ = s.ended(after: 0, at: start + Double(i)) }
        #expect(s.output(now(wanted: true)) == .phone)
        #expect(s.step(now(wanted: true), at: start + 60) == .none)
    }

    @Test func aStreamThatEndsIsTriedAgainAFewTimes() {
        var s = onMac()
        #expect(s.ended(after: 0.5, at: start) == 1)
        #expect(s.step(now(), at: start) == .none)
        #expect(s.step(now(), at: start + 1) == .start)
        #expect(s.ended(after: 0.5, at: start + 2) == 3)
        #expect(s.ended(after: 0.5, at: start + 6) == 6)
        #expect(s.ended(after: 0.5, at: start + 13) == nil)
        #expect(s.output(now()) == .phone)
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
        #expect(s.output(now()) == .phone)
    }
}

@Suite struct LaunchSpacingTests {
    @Test func startsKeepTheirDistance() {
        var spacing = LaunchSpacing(gap: 2)
        #expect(spacing.wait(at: 100) == 0)
        #expect(spacing.wait(at: 100.5) == 1.5)
        #expect(spacing.wait(at: 100.5) == 3.5)
        #expect(spacing.wait(at: 110) == 0)
    }
}

@Suite struct SessionStartsTests {
    /// Closing the mirror while its sound is still starting: "stopped" is told, the sound asks to stop the
    /// starting stream, which told again, and so on until the app ran out of stack (2026-12-25).
    @Test func aStartIsCalledOffOnce() {
        var starts = ["sound": false]
        let told = [starts.callOff("sound"), starts.callOff("sound"), starts.callOff("screen")]
        #expect(told == [true, false, false])
        #expect(starts == ["sound": true])
    }

    @Test func callingOffFromTheChangeItCausesEnds() {
        var starts = ["sound": false]
        var told = 0
        func changed() {
            told += 1
            if told < 100, starts.callOff("sound") { changed() }
        }
        changed()
        #expect(told == 2)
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

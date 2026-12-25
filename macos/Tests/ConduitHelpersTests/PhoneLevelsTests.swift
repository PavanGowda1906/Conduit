import ConduitHelpers
import Foundation
import Testing

@Suite struct PhoneLevelsTests {
    private let t = Date(timeIntervalSinceReferenceDate: 1000)
    private let up = LevelStep.by(up: true)
    private let volume = PhoneLevel(value: 5, min: 0, max: 15)

    /// The Linux app's case.
    @Test func keysMoveTheLevelBeforeThePhoneAnswers() {
        var l = LevelKeys()
        #expect(l.press(.volume, up, now: t) == nil)
        #expect(l.waiting == [LevelKeys.Press(kind: .volume, step: up)])
        l = LevelKeys()
        #expect(l.answered(.volume, volume, now: t) == nil)
        #expect(l.press(.volume, up, now: t)?.value == 6)
        #expect(l.press(.volume, up, now: t)?.value == 7, "from where the key left it")
        #expect(l.press(.volume, .mute, now: t)?.value == 0)
        #expect(l.press(.volume, .mute, now: t)?.value == 7, "and back")
        // Later the phone's own level counts again.
        let later = t.addingTimeInterval(LevelKeys.own)
        #expect(l.answered(.volume, volume, now: later) == nil)
        #expect(l.press(.volume, .by(up: false), now: later)?.value == 4)
        #expect(l.press(.brightness, up, now: t) == nil)
    }

    @Test func anOlderAnswerDoesNotPullTheBarBack() {
        var l = LevelKeys()
        _ = l.answered(.volume, volume, now: t)
        for _ in 0..<4 { _ = l.press(.volume, up, now: t) }
        // The phone's answer to the first key comes after the fourth.
        #expect(l.answered(.volume, PhoneLevel(value: 6, min: 0, max: 15), now: t.addingTimeInterval(0.3)) == nil)
        #expect(l.level(.volume, now: t.addingTimeInterval(0.3))?.value == 9)
        #expect(l.press(.volume, up, now: t.addingTimeInterval(0.4))?.value == 10)
        // One level does not touch the other.
        #expect(l.level(.brightness, now: t) == nil)
    }

    @Test func keysPressedBeforeTheFirstAnswerCountOnceItIsThere() {
        var l = LevelKeys()
        #expect(l.press(.volume, up, now: t) == nil)
        #expect(l.press(.brightness, up, now: t) == nil)
        #expect(l.press(.volume, up, now: t) == nil)
        #expect(l.answered(.volume, volume, now: t)?.value == 7)
        #expect(l.waiting.map(\.kind) == [.brightness])
        #expect(l.answered(.volume, volume, now: t) == nil, "only once")
        #expect(l.answered(.brightness, PhoneLevel(value: 100, min: 1, max: 255), now: t)?.value == 117)
        #expect(l.waiting.isEmpty)
    }

    @Test func thePhoneIsAskedAgainAfterAWhile() {
        // Somebody may have used the phone's own volume keys meanwhile.
        var l = LevelKeys()
        _ = l.answered(.volume, volume, now: t)
        #expect(l.press(.volume, up, now: t.addingTimeInterval(60)) == nil)
        #expect(l.answered(.volume, PhoneLevel(value: 12, min: 0, max: 15), now: t.addingTimeInterval(60.1))?.value == 13)
    }

    @Test func holdingAKeyLongNeedsNoNewAnswer() {
        var l = LevelKeys()
        _ = l.answered(.brightness, PhoneLevel(value: 1, min: 1, max: 255), now: t)
        var now = t
        for _ in 0..<40 {
            now = now.addingTimeInterval(0.1)
            #expect(l.press(.brightness, up, now: now) != nil)
        }
        #expect(l.level(.brightness, now: now)?.value == 255)
    }

    @Test func aRefusedLevelIsForgotten() {
        var l = LevelKeys()
        _ = l.answered(.volume, volume, now: t)
        _ = l.press(.volume, up, now: t)
        _ = l.press(.volume, up, now: t.addingTimeInterval(9))
        l.failed(.volume)
        #expect(l.waiting.isEmpty)
        #expect(l.level(.volume, now: t) == nil)
        #expect(l.press(.volume, up, now: t) == nil, "the phone is asked first")
    }

    @Test func muteWithNothingToGoBackTo() {
        var l = LevelKeys()
        _ = l.answered(.volume, PhoneLevel(value: 0, min: 0, max: 15), now: t)
        #expect(l.press(.volume, .mute, now: t)?.value == 5, "a third")
    }

    /// The Linux app's case.
    @Test func levelsStepFromEndToEnd() {
        var l = PhoneLevel(value: 0, min: 0, max: 15)
        #expect(l.stepped(up: true).value == 1)
        #expect(l.stepped(up: false).value == 0)
        l = PhoneLevel(value: 250, min: 1, max: 255)
        #expect(l.stepped(up: true).value == 255)
        #expect(l.stepped(up: false).value == 233)
        var n = 0
        l = PhoneLevel(value: 1, min: 1, max: 255)
        while l.value < l.max {
            l = l.stepped(up: true)
            n += 1
        }
        #expect(n == 15)
        #expect(PhoneLevel(value: 3, min: 3, max: 3).stepped(up: true).value == 3)
    }

    @Test func theBar() {
        #expect(PhoneLevel(value: 7, min: 0, max: 14).fraction == 0.5)
        #expect(PhoneLevel(value: 3, min: 3, max: 3).fraction == 0)
        #expect(PhoneLevel(value: 99, min: 0, max: 15).value == 15, "never past the end")
        #expect(PhoneLevel(value: 0, min: 0, max: 15).isOff)
        #expect(!PhoneLevel(value: 1, min: 0, max: 15).isOff)
        #expect(LevelKind.volume.icon(off: true) == "volume_off")
        #expect(LevelKind.volume.icon(off: false) == "volume_up")
        #expect(LevelKind.brightness.icon(off: true) == LevelKind.brightness.icon(off: false))
    }

    // MARK: The phone's brightness

    @Test func brightnessAnswers() {
        #expect(PhoneBrightness.parse("128\n") == PhoneLevel(value: 128, min: 1, max: 255))
        #expect(PhoneBrightness.parse("2047") == PhoneLevel(value: 2047, min: 1, max: 2047))
        #expect(PhoneBrightness.parse("0")?.value == 1)
        #expect(PhoneBrightness.parse("null") == nil)
        #expect(PhoneBrightness.parse("") == nil)
        #expect(PhoneBrightness.parse("-4") == nil)
    }

    @Test func commandsHoldOnlyNumbers() throws {
        #expect(PhoneShellCommand.brightnessGet == ["settings", "get", "system", "screen_brightness"])
        // Adaptive brightness goes off first, as on the Linux app.
        #expect(try PhoneShellCommand.setBrightness(40) == [
            "settings", "put", "system", "screen_brightness_mode", "0", ";",
            "settings", "put", "system", "screen_brightness", "40",
        ])
        #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.setBrightness(0) }
        #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.setBrightness(100_000) }
        #expect(try PhoneShellCommand.setMediaVolumeLegacy(7) == ["cmd", "media_session", "volume", "--stream", "3", "--set", "7"])
        #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.setMediaVolumeLegacy(-1) }
    }
}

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

    @Test func theKeysGoOnFromTheSlider() {
        var l = LevelKeys()
        l.slid(.volume, PhoneLevel(value: 9, min: 0, max: 15), now: t)
        #expect(l.press(.volume, up, now: t)?.value == 10)
        // An older answer does not pull it back, the answer to the last level sent does.
        #expect(l.answered(.volume, volume, now: t) == nil && l.level(.volume, now: t)?.value == 10)
        #expect(l.settled(.volume, PhoneLevel(value: 7, min: 0, max: 15), now: t) == nil && l.level(.volume, now: t)?.value == 7)
        // The level before a mute is forgotten once the sound is on again.
        _ = l.press(.volume, .mute, now: t)
        l.slid(.volume, PhoneLevel(value: 3, min: 0, max: 15), now: t)
        l.slid(.volume, PhoneLevel(value: 0, min: 0, max: 15), now: t)
        #expect(l.press(.volume, .mute, now: t)?.value == 5)
    }

    @Test func aSliderStopsAtTheEnds() {
        let bright = PhoneLevel(value: 9, min: 1, max: 255)
        #expect(bright.at(fraction: 0).value == 1 && bright.at(fraction: 1).value == 255 && bright.at(fraction: 0.5).value == 128)
        #expect(bright.at(fraction: -3).value == 1 && bright.at(fraction: 7).value == 255)
        #expect(volume.at(fraction: 0.49).value == 7)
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

    @Test func theBarShowsWhatThePhoneTook() {
        // A volume limit: 12 was asked, the phone stays at 9.
        var l = LevelKeys()
        _ = l.answered(.volume, PhoneLevel(value: 9, min: 0, max: 15), now: t)
        for _ in 0..<3 { _ = l.press(.volume, up, now: t) }
        let soon = t.addingTimeInterval(0.2)
        #expect(l.settled(.volume, PhoneLevel(value: 9, min: 0, max: 15), now: soon) == nil)
        #expect(l.level(.volume, now: soon)?.value == 9)
        #expect(l.press(.volume, up, now: soon)?.value == 10, "on from there")
    }

    // MARK: The phone's brightness

    @Test func theTopOfTheRange() {
        #expect(PhoneBrightness.parse("3\n255\n") == PhoneLevel(value: 3, min: 1, max: 255), "a phone that tells it")
        #expect(PhoneBrightness.parse("90\n4095\n")?.max == 4095)
        #expect(PhoneBrightness.parse("1000")?.max == 1023, "one that does not has room to go up")
        #expect(PhoneBrightness.parse("300")?.max == 1023)
        #expect(PhoneBrightness.parse("300\n255")?.max == 1023, "it can't be less than the level")
        #expect(PhoneBrightness.parse("40\nnull")?.max == 255)
        #expect(PhoneBrightness.parse("1\n0")?.max == 255)
        #expect(PhoneBrightness.parse("65535")?.max == 65_535)
    }

    @Test func brightnessAnswers() {
        #expect(PhoneBrightness.parse("128\n") == PhoneLevel(value: 128, min: 1, max: 255))
        #expect(PhoneBrightness.parse("2047") == PhoneLevel(value: 2047, min: 1, max: 2047))
        #expect(PhoneBrightness.parse("0")?.value == 1)
        #expect(PhoneBrightness.parse("null") == nil)
        #expect(PhoneBrightness.parse("") == nil)
        #expect(PhoneBrightness.parse("-4") == nil)
    }

    /// The command lines run in a real shell; `settings`, `content` and `cmd` are stand-ins which keep the
    /// values in files. `stuck`: `settings put` says nothing and stores nothing, as on OriginOS 7.
    private func run(_ words: [String], mode: Int, stuck: Bool = false, dead: Bool = false, top: String = "") throws -> (out: String, level: String, mode: String) {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        try "\(mode)\n".write(to: dir.appendingPathComponent("screen_brightness_mode"), atomically: true, encoding: .utf8)
        try "77\n".write(to: dir.appendingPathComponent("screen_brightness"), atomically: true, encoding: .utf8)
        let stand = """
        settings() { if [ "$1" = get ]; then cat "$3"; elif [ \(stuck || dead ? 1 : 0) = 0 ]; then echo "$4" > "$3"; fi; }
        content() { n=${5#name:s:}; [ \(dead ? 1 : 0) = 1 ] || echo "${7#value:s:}" > "$n"; }
        cmd() { [ -n "\(top)" ] && echo "\(top)" || { echo "Error: no such resource" >&2; return 1; }; }

        """
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/bin/sh")
        p.currentDirectoryURL = dir
        p.arguments = ["-c", stand + words.joined(separator: " ")]
        let pipe = Pipe()
        p.standardOutput = pipe
        p.standardError = pipe
        try p.run()
        let out = String(decoding: pipe.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        p.waitUntilExit()
        #expect(p.terminationStatus == 0)
        let read = { (name: String) in
            try String(contentsOf: dir.appendingPathComponent(name), encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines)
        }
        return (out, try read("screen_brightness"), try read("screen_brightness_mode"))
    }

    @Test func brightnessOnThePhone() throws {
        var r = try run(PhoneShellCommand.setBrightness(40), mode: 1)
        #expect(r.level == "40" && r.mode == "0")
        #expect(PhoneShellCommand.adaptiveWasOn(r.out))
        r = try run(PhoneShellCommand.setBrightness(40), mode: 0)
        #expect(r.level == "40" && r.out.isEmpty)
        r = try run(PhoneShellCommand.setBrightness(40), mode: 1, stuck: true)
        #expect(r.level == "40" && r.mode == "0", "through the settings provider")
        #expect(PhoneShellOutput.refusal(in: r.out) == nil)
        r = try run(PhoneShellCommand.setBrightness(40), mode: 0, dead: true)
        #expect(r.level == "77")
        #expect(PhoneShellOutput.refusal(in: r.out) != nil, "never shown as done")

        #expect(try run(PhoneShellCommand.adaptiveBrightnessOn, mode: 0).mode == "1")
        #expect(try run(PhoneShellCommand.adaptiveBrightnessOn, mode: 0, stuck: true).mode == "1")
        #expect(PhoneShellOutput.refusal(in: try run(PhoneShellCommand.adaptiveBrightnessOn, mode: 0).out) == nil)
        #expect(PhoneShellOutput.refusal(in: try run(PhoneShellCommand.adaptiveBrightnessOn, mode: 0, dead: true).out) != nil,
                "stays in the journal")
        #expect(try run(PhoneShellCommand.adaptiveBrightnessGet, mode: 1).out == "1\n")

        #expect(PhoneBrightness.parse(try run(PhoneShellCommand.brightnessGet, mode: 0).out) == PhoneLevel(value: 77, min: 1, max: 255))
        #expect(PhoneBrightness.parse(try run(PhoneShellCommand.brightnessGet, mode: 0, top: "2047").out)?.max == 2047)
    }

    @Test func commandsHoldOnlyNumbers() throws {
        #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.setBrightness(0) }
        #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.setBrightness(100_000) }
        #expect(try PhoneShellCommand.setMediaVolumeLegacy(7) == ["cmd", "media_session", "volume", "--stream", "3", "--set", "7"])
        #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.setMediaVolumeLegacy(-1) }
    }
}

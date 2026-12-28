import ConduitHelpers
import Foundation
import Testing

/// Runs the phone-side scripts in a local shell against a fake phone and records what they did.
@Suite struct PhoneScreenScriptTests {
    private struct Phone {
        var awake = true
        /// Polls of SurfaceFlinger that still answer `powerMode=Off`.
        var offPolls = 0
        /// Two: it folds, and the other panel is always off. 0: Android 9, which can't list them.
        var panels = 1
        /// How it writes a dark panel; Android 9 and 10: 0.
        var off = "Off"
        var brightness = "94"
        /// `dumpsys power` answers, one per call; the last one repeats.
        var sinceWake = ["437522"]
    }

    /// The phone's calls in order, then the script's own output.
    private func run(_ command: [String], on phone: Phone) throws -> (calls: [String], output: String) {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("conduit-script-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        try phone.brightness.write(to: dir.appendingPathComponent("level"), atomically: true, encoding: .utf8)
        try String(phone.offPolls).write(to: dir.appendingPathComponent("off"), atomically: true, encoding: .utf8)
        try phone.sinceWake.joined(separator: "\n").appending("\n")
            .write(to: dir.appendingPathComponent("wake"), atomically: true, encoding: .utf8)
        let fake = """
        cd '\(dir.path)'; : > calls
        sleep() { echo "sleep $1" >> calls; }
        input() { echo "input $*" >> calls; }
        cmd() { echo "cmd $*" >> calls; }
        settings() {
          if [ "$1" = put ]; then echo "$4" > level; echo "put $3 $4" >> calls; else cat level; fi
        }
        dumpsys() {
          case $1 in
          power) echo "  mWakefulness=\(phone.awake ? "Awake" : "Asleep")"
            w=$(head -1 wake); [ $(wc -l < wake) -gt 1 ] && { tail -n +2 wake > w2; mv w2 wake; }
            echo "  mLastWakeTime=1000 ($w ms ago)"; echo "  mLastSleepTime=900 (999999 ms ago)";;
          SurfaceFlinger) if [ "$2" = --display-id ]; then
              if [ \(phone.panels) -ge 1 ]; then for i in $(seq \(phone.panels)); do echo "Display 46$i (HWC display $i): port=$i"; done; else echo "powerMode=On"; fi; return; fi
            [ \(phone.panels) = 2 ] && echo "powerMode=Off"
            o=$(cat off)
            if [ $o -gt 0 ]; then echo $((o-1)) > off; echo "powerMode=\(phone.off)"; else echo "powerMode=On"; fi;;
          esac
        }
        """
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/bin/sh")
        p.arguments = ["-c", fake + "\n" + command.joined(separator: " ")]
        let out = Pipe()
        p.standardOutput = out
        p.standardError = out
        try p.run()
        let data = out.fileHandleForReading.readDataToEndOfFile()
        p.waitUntilExit()
        let calls = try String(contentsOf: dir.appendingPathComponent("calls"), encoding: .utf8)
        return (calls.split(separator: "\n").map(String.init), String(decoding: data, as: UTF8.self))
    }

    // V2437: only a brightness step held for a moment lights the glass again.
    @Test func anAwakePhoneGetsAHeldBrightnessStepAndItsLevelBack() throws {
        let r = try run(PhoneShellCommand.lightScreen(wakeIfAsleep: true), on: Phone())
        #expect(r.calls == ["put screen_brightness 95", "sleep 0.4", "put screen_brightness 94"])
        #expect(r.output.isEmpty)
        let bright = try run(PhoneShellCommand.lightScreen(wakeIfAsleep: true), on: Phone(brightness: "255"))
        #expect(bright.calls.first == "put screen_brightness 254")
    }

    // The freeze of 2026-12-23: quitting the mirror on a sleeping phone. Wake it, nothing else.
    @Test func aSleepingPhoneIsOnlyWoken() throws {
        let asleep = Phone(awake: false, offPolls: 99)
        #expect(try run(PhoneShellCommand.lightScreen(wakeIfAsleep: true), on: asleep).calls == ["input keyevent 224"])
        #expect(try run(PhoneShellCommand.lightScreen(wakeIfAsleep: false), on: asleep).calls.isEmpty)
    }

    @Test func lightingTheScreenNeverUsesADisplayPowerCommand() {
        for wake in [true, false] {
            #expect(!PhoneShellCommand.lightScreen(wakeIfAsleep: wake).joined().contains("cmd display"))
        }
    }

    // scrcpy's "on" and the script travel separately, so the step waits for the panel's power.
    @Test func theStepWaitsForThePanelToHavePower() throws {
        let r = try run(PhoneShellCommand.lightScreen(wakeIfAsleep: true), on: Phone(offPolls: 2))
        #expect(r.calls == ["sleep 0.2", "sleep 0.2", "put screen_brightness 95", "sleep 0.4", "put screen_brightness 94"])
    }

    @Test func android9And10WriteADarkPanelAsANumber() throws {
        let dark = try run(PhoneShellCommand.lightScreen(wakeIfAsleep: true), on: Phone(offPolls: 99, panels: 0, off: "0"))
        #expect(PhoneShellOutput.refusal(in: dark.output) != nil && !dark.calls.contains { $0.hasPrefix("put") })
        #expect(try run(PhoneShellCommand.lightScreen(wakeIfAsleep: true), on: Phone(offPolls: 1, off: "0")).calls.count == 4)
    }

    @Test func aPhoneThatFoldsHasAPanelThatIsAlwaysOff() throws {
        let lit = ["put screen_brightness 95", "sleep 0.4", "put screen_brightness 94"]
        #expect(try run(PhoneShellCommand.lightScreen(wakeIfAsleep: true), on: Phone(panels: 2)).calls == lit)
        #expect(try run(PhoneShellCommand.lightScreen(wakeIfAsleep: true), on: Phone(offPolls: 1, panels: 2)).calls == ["sleep 0.2"] + lit)
        #expect(try run(PhoneShellCommand.lightScreen(wakeIfAsleep: true), on: Phone(offPolls: 1, panels: 0)).calls == ["sleep 0.2"] + lit)
    }

    @Test func aPanelThatStaysOffOrAnOddLevelIsAFailure() throws {
        let off = try run(PhoneShellCommand.lightScreen(wakeIfAsleep: true), on: Phone(offPolls: 99))
        #expect(PhoneShellOutput.refusal(in: off.output) != nil)
        #expect(!off.calls.contains { $0.hasPrefix("put") })
        for level in ["null", "", "-1", "1;2"] {
            let r = try run(PhoneShellCommand.lightScreen(wakeIfAsleep: true), on: Phone(brightness: level))
            #expect(PhoneShellOutput.refusal(in: r.output) != nil)
            #expect(r.calls.isEmpty)
        }
    }

    // Display power commands deadlock with a running sleep or wake, so they wait it out.
    @Test func displayPowerCommandsWaitOutASleepOrWake() throws {
        let settled = try run(PhoneShellCommand.displayPowerReset, on: Phone())
        #expect(settled.calls == ["cmd display power-reset 0"])
        let waking = try run(PhoneShellCommand.displayPowerReset, on: Phone(sinceWake: ["187", "1891", "4999", "5000"]))
        #expect(waking.calls == ["sleep 0.2", "sleep 0.2", "sleep 0.2", "cmd display power-reset 0"])
        #expect(try run(PhoneShellCommand.displayPowerOff, on: Phone()).calls == ["cmd display power-off 0"])
        #expect(try run(PhoneShellCommand.displayPowerOnLegacy, on: Phone()).calls == ["cmd display power-on 0"])
        // The guard's refusal must not look like an old phone that lacks the command.
        // Never settles: refuse rather than risk the hang.
        let restless = try run(PhoneShellCommand.displayPowerReset, on: Phone(sinceWake: ["10"]))
        #expect(!restless.calls.contains { $0.hasPrefix("cmd") })
        let refusal = try #require(PhoneShellOutput.refusal(in: restless.output))
        #expect(!refusal.hasPrefix("Unknown command"))
    }

    // Wakes and display power commands come from the mirror, PC Mode and the shortcut: never at once.
    @Test func theLaneRunsOneOperationAtATimeInOrder() async throws {
        let lane = SerialLane()
        let log = Log()
        try await withThrowingTaskGroup(of: Void.self) { group in
            for i in 0..<5 {
                let task = lane.submit {
                    await log.enter(i)
                    try await Task.sleep(nanoseconds: 2_000_000)
                    await log.leave()
                    if i == 2 { throw CancellationError() }
                }
                group.addTask { _ = await task.result }
            }
            try await group.waitForAll()
        }
        #expect(await log.order == [0, 1, 2, 3, 4])
        #expect(await log.mostAtOnce == 1)
    }

    private actor Log {
        var order: [Int] = []
        var mostAtOnce = 0
        private var running = 0
        func enter(_ i: Int) { order.append(i); running += 1; mostAtOnce = max(mostAtOnce, running) }
        func leave() { running -= 1 }
    }
}

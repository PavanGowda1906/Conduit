import ConduitHelpers
import Foundation
import os

/// Settings › "Set up your phone": what Conduit needs on the phone, checked over adb (USB, or the
/// verified encrypted bridge) and granted with one click, each read back (rule 9). Replaces the
/// Developer-options and Special-app-access homework. Logs counts only.
@MainActor
final class PhoneSetupController: ObservableObject {
    @Published private(set) var granted: [PhoneSetup.Grant: Bool] = [:]
    @Published private(set) var busy = false
    @Published private(set) var message: String?
    /// adb reaches the phone (USB or bridge) right now.
    @Published private(set) var reachable = false
    /// `StaysAllowed`; nil: nothing to switch on this phone.
    @Published private(set) var staysAllowed: Bool?
    /// `CallHandover`; nil: this phone has no such switch.
    @Published private(set) var handsOverCalls: Bool?

    private static let log = Logger(subsystem: "com.conduit.mac", category: "phoneSetup")

    var missing: [PhoneSetup.Grant] { PhoneSetup.Grant.allCases.filter { granted[$0] == false } }

    /// The phone the answers are about.
    private var checked: String?

    /// Also when another phone, or none, is there: nothing said about the last one counts.
    func refresh() {
        guard !busy else { return }
        if checked != AdbTarget.shared.streamingSerial {
            checked = AdbTarget.shared.streamingSerial
            granted = [:]
            staysAllowed = nil
            handsOverCalls = nil
            message = nil
        }
        guard let serial = AdbTarget.shared.streamingSerial, let adb = TunnelModel.locateADB() else {
            reachable = false
            granted = [:]
            staysAllowed = nil
            handsOverCalls = nil
            return
        }
        busy = true
        Task { [weak self] in
            let (result, stays, calls) = await Task.detached(priority: .utility) {
                let result = Self.checkAll(PhoneSetup.Grant.allCases, adb: adb, serial: serial, allowBridge: true)
                return (result, await Self.staysAllowed(adb: adb, serial: serial, allowBridge: true),
                        await Self.handsOverCalls(adb: adb, serial: serial))
            }.value
            guard let self else { return }
            self.busy = false
            guard serial == AdbTarget.shared.streamingSerial else { return self.refresh() }
            self.handsOverCalls = calls
            self.reachable = !result.isEmpty
            self.granted = result
            self.staysAllowed = stays
        }
    }

    /// Grants everything missing, including those that need consent (this click is it).
    func setUpEverything() {
        guard !busy, let serial = AdbTarget.shared.streamingSerial, let adb = TunnelModel.locateADB() else { return }
        busy = true
        message = nil
        Task { [weak self] in
            let after: [PhoneSetup.Grant: Bool] = await Task.detached(priority: .userInitiated) {
                await Self.grant(PhoneSetup.Grant.allCases, adb: adb, serial: serial, allowBridge: true)
            }.value
            guard let self else { return }
            self.busy = false
            guard serial == AdbTarget.shared.streamingSerial else { return self.refresh() }
            self.reachable = !after.isEmpty
            self.granted = after
            let left = PhoneSetup.Grant.allCases.filter { after[$0] == false }
            Self.log.info("phone setup (user): \(after.count - left.count, privacy: .public) of \(after.count, privacy: .public) in place")
            self.message = after.isEmpty ? "The phone went away. Connect it and try again." : left.isEmpty
                ? "Your phone is set up. Nothing else to do on the phone."
                : "Android refused: \(left.map(\.rawValue).joined(separator: ", ")). Open Conduit on the phone to allow it there."
        }
    }

    /// The switch "Keep this Mac allowed", both ways. Only ever a click on it.
    func setStaysAllowed(_ on: Bool) {
        guard !busy, let serial = AdbTarget.shared.streamingSerial, let adb = TunnelModel.locateADB() else { return }
        busy = true
        message = nil
        Task { [weak self] in
            let (now, kind) = await Task.detached(priority: .userInitiated) {
                let now = await Self.setStaysAllowed(on, adb: adb, serial: serial, allowBridge: true)
                return (now, now == !on ? await Self.kind(adb: adb, serial: serial, allowBridge: true) : nil)
            }.value
            guard let self else { return }
            self.busy = false
            guard serial == AdbTarget.shared.streamingSerial else { return self.refresh() }
            if let now { self.staysAllowed = now }
            self.message = now == on ? nil : StaysAllowed.words(now == nil ? .noAnswer : .refused, kind)
        }
    }

    // MARK: Calls

    /// The switch "More call buttons", both ways. Only ever a click on it.
    func setHandsOverCalls(_ on: Bool) {
        guard !busy, let serial = AdbTarget.shared.streamingSerial, let adb = TunnelModel.locateADB() else { return }
        busy = true
        message = nil
        Task { [weak self] in
            let (now, trouble) = await Self.setHandsOverCalls(on, adb: adb, serial: serial)
            guard let self else { return }
            self.busy = false
            guard serial == AdbTarget.shared.streamingSerial else { return self.refresh() }
            if let now { self.handsOverCalls = now }
            self.message = trouble
        }
    }

    /// "More" in the panel of a call. What went wrong, or nil.
    static func allowCallHandover() async -> String? {
        guard let serial = AdbTarget.shared.streamingSerial, let adb = TunnelModel.locateADB() else {
            return "Connect the phone with a cable once, or turn on Wireless debugging. Then: Settings › Set up your phone."
        }
        return await setHandsOverCalls(true, adb: adb, serial: serial).trouble
    }

    /// Switches it, and says what the phone has then and what went wrong.
    nonisolated private static func setHandsOverCalls(_ on: Bool, adb: String, serial: String) async -> (now: Bool?, trouble: String?) {
        guard let args = CallHandover.setArguments(on, serial: serial, allowBridge: true) else { return (nil, StaysAllowed.words(.noAnswer, nil)) }
        _ = await ProcessRunner.run(adb, args, options: .init(timeout: 10, errorLimit: 4096))
        let now = await handsOverCalls(adb: adb, serial: serial)
        if now == on { return (now, nil) }
        return (now, CallHandover.words(now == nil ? .noAnswer : .refused, await kind(adb: adb, serial: serial, allowBridge: true)))
    }

    nonisolated private static func handsOverCalls(adb: String, serial: String) async -> Bool? {
        guard let args = CallHandover.readArguments(serial: serial, allowBridge: true),
              let r = await ProcessRunner.run(adb, args, options: .init(timeout: 10, outputLimit: 1024, errorLimit: 1024)) else { return nil }
        return CallHandover.isOn(succeeded: r.succeeded, output: r.outputString, error: r.errorString)
    }

    /// Switches it and says what the phone has then. nil: it did not say.
    nonisolated static func setStaysAllowed(_ on: Bool, adb: String, serial: String, allowBridge: Bool) async -> Bool? {
        guard let args = StaysAllowed.setArguments(on, serial: serial, allowBridge: allowBridge) else { return nil }
        _ = await ProcessRunner.run(adb, args, options: .init(timeout: 10, errorLimit: 4096))
        return await staysAllowed(adb: adb, serial: serial, allowBridge: allowBridge)
    }

    nonisolated static func staysAllowed(adb: String, serial: String, allowBridge: Bool) async -> Bool? {
        guard let args = StaysAllowed.readArguments(serial: serial, allowBridge: allowBridge),
              let r = await ProcessRunner.run(adb, args, options: .init(timeout: 10, outputLimit: 256)), r.succeeded else { return nil }
        return StaysAllowed.isOn(r.outputString)
    }

    /// Grants what is missing of `wanted`, then reads everything. Empty when the phone is gone.
    nonisolated static func grant(_ wanted: [PhoneSetup.Grant], adb: String, serial: String,
                                  allowBridge: Bool) async -> [PhoneSetup.Grant: Bool] {
        var mayWait = true
        for grant in needed(wanted, adb: adb, serial: serial, allowBridge: allowBridge) {
            // A second time when adb broke off, but only once in a run: a phone that is gone is gone.
            for _ in 0..<2 {
                let current = check(grant, adb: adb, serial: serial, allowBridge: allowBridge)
                if let current {
                    guard !current.granted, let args = PhoneSetup.grantArguments(grant, serial: serial, allowBridge: allowBridge,
                                                                                 current: current.output) else { break }
                    let r = await ProcessRunner.run(adb, args, options: .init(timeout: 10, errorLimit: 4096))
                    guard let r, PhoneSetup.brokeOff(succeeded: r.succeeded, error: r.errorString) else { break }
                }
                guard mayWait else { break }
                mayWait = false
                try? await Task.sleep(nanoseconds: 3_000_000_000)
            }
        }
        return checkAll(PhoneSetup.Grant.allCases, adb: adb, serial: serial, allowBridge: allowBridge)
    }

    /// Who made the phone and which of its switches are off. nil: it did not say.
    nonisolated static func kind(adb: String, serial: String, allowBridge: Bool) async -> PhoneKind? {
        guard let args = PhoneKind.arguments(serial: serial, allowBridge: allowBridge),
              let r = await ProcessRunner.run(adb, args, options: .init(timeout: 10, outputLimit: 1024)), r.succeeded else { return nil }
        return PhoneKind(r.outputString)
    }

    nonisolated private static func checkAll(_ wanted: [PhoneSetup.Grant], adb: String, serial: String,
                                             allowBridge: Bool) -> [PhoneSetup.Grant: Bool] {
        let asked = needed(wanted, adb: adb, serial: serial, allowBridge: allowBridge)
        var answers: [PhoneSetup.Grant: Bool] = [:]
        for grant in asked { answers[grant] = check(grant, adb: adb, serial: serial, allowBridge: allowBridge)?.granted }
        let stillThere = answers.count == asked.count || system(adb: adb, serial: serial, allowBridge: allowBridge) != nil
        return PhoneSetup.result(asked: asked, answers: answers, stillThere: stillThere)
    }

    /// Those of `wanted` this phone's Android knows; none when it does not answer.
    nonisolated private static func needed(_ wanted: [PhoneSetup.Grant], adb: String, serial: String,
                                           allowBridge: Bool) -> [PhoneSetup.Grant] {
        guard let system = system(adb: adb, serial: serial, allowBridge: allowBridge) else { return [] }
        return PhoneSetup.needed(sdk: system.sdk, xiaomi: system.xiaomi).filter(wanted.contains)
    }

    nonisolated private static func system(adb: String, serial: String, allowBridge: Bool) -> (sdk: Int, xiaomi: Bool)? {
        guard let args = PhoneSetup.systemArguments(serial: serial, allowBridge: allowBridge),
              let r = ProcessRunner.runBlocking(adb, args, options: .init(timeout: 10, outputLimit: 256)), r.succeeded
        else { return nil }
        return PhoneSetup.system(r.outputString)
    }

    nonisolated private static func check(_ grant: PhoneSetup.Grant, adb: String, serial: String,
                                          allowBridge: Bool) -> (granted: Bool, output: String)? {
        guard let args = PhoneSetup.checkArguments(grant, serial: serial, allowBridge: allowBridge),
              let r = ProcessRunner.runBlocking(adb, args, options: .init(timeout: 10, outputLimit: 512 * 1024, errorLimit: 4096)),
              let granted = PhoneSetup.state(grant, succeeded: r.succeeded, output: r.outputString, error: r.errorString)
        else { return nil }
        return (granted, r.outputString)
    }
}

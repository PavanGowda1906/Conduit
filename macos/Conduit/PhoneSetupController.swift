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

    private static let log = Logger(subsystem: "com.conduit.mac", category: "phoneSetup")

    var missing: [PhoneSetup.Grant] { PhoneSetup.Grant.allCases.filter { granted[$0] == false } }

    func refresh() {
        guard !busy else { return }
        guard let serial = AdbTarget.shared.streamingSerial, let adb = TunnelModel.locateADB() else {
            reachable = false
            granted = [:]
            return
        }
        busy = true
        Task { [weak self] in
            let result = await Task.detached(priority: .utility) { Self.checkAll(adb: adb, serial: serial) }.value
            guard let self else { return }
            self.busy = false
            self.reachable = !result.isEmpty
            self.granted = result
        }
    }

    /// Grants everything missing, including the two that need consent (this click is it).
    func setUpEverything() {
        guard !busy, let serial = AdbTarget.shared.streamingSerial, let adb = TunnelModel.locateADB() else { return }
        busy = true
        message = nil
        Task { [weak self] in
            let after: [PhoneSetup.Grant: Bool] = await Task.detached(priority: .userInitiated) {
                for grant in PhoneSetup.Grant.allCases {
                    guard let current = Self.check(grant, adb: adb, serial: serial), !current.granted else { continue }
                    if let args = PhoneSetup.grantArguments(grant, serial: serial, allowBridge: true, current: current.output) {
                        _ = await ProcessRunner.run(adb, args, options: .init(timeout: 10))
                    }
                }
                return Self.checkAll(adb: adb, serial: serial)
            }.value
            guard let self else { return }
            self.busy = false
            self.reachable = !after.isEmpty
            self.granted = after
            let left = PhoneSetup.Grant.allCases.filter { after[$0] == false }
            Self.log.info("phone setup (user): \(PhoneSetup.Grant.allCases.count - left.count, privacy: .public) of \(PhoneSetup.Grant.allCases.count, privacy: .public) in place")
            self.message = left.isEmpty
                ? "Your phone is set up. Nothing else to do on the phone."
                : "Android refused: \(left.map(\.rawValue).joined(separator: ", ")). Open Conduit on the phone to allow it there."
        }
    }

    nonisolated private static func checkAll(adb: String, serial: String) -> [PhoneSetup.Grant: Bool] {
        var out: [PhoneSetup.Grant: Bool] = [:]
        for grant in PhoneSetup.Grant.allCases {
            guard let r = check(grant, adb: adb, serial: serial) else { return [:] }
            out[grant] = r.granted
        }
        return out
    }

    /// Nil when adb could not ask (phone gone): never reported as "missing".
    nonisolated private static func check(_ grant: PhoneSetup.Grant, adb: String, serial: String) -> (granted: Bool, output: String)? {
        guard let args = PhoneSetup.checkArguments(grant, serial: serial, allowBridge: true),
              let r = ProcessRunner.runBlocking(adb, args, options: .init(timeout: 10, outputLimit: 512 * 1024))
        else { return nil }
        let text = r.outputString
        // An app-op this Android version does not have: nothing to grant there.
        if !r.succeeded, text.contains("Unknown operation") { return (true, text) }
        guard r.succeeded else { return nil }
        return (PhoneSetup.isGranted(grant, checkOutput: text), text)
    }
}

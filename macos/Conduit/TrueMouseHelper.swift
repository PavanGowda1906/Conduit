import ConduitHelpers
import CryptoKit
import Foundation

/// Conduit's own helpers on the phone, one file for all of them.
enum PhoneHelperFile {
    /// Puts it where `command` runs it, and makes sure that the phone has exactly this app's.
    static func put(_ command: TrueMouseCommand, adb: String, serial: String) async -> Bool {
        guard let jar = Bundle.main.url(forResource: "conduit-mouse", withExtension: "jar"),
              let bytes = await Task.detached(operation: { try? Data(contentsOf: jar) }).value else { return false }
        let sha256 = SHA256.hash(data: bytes).map { String(format: "%02x", $0) }.joined()
        let pushed = await ProcessRunner.run(adb, ["-s", serial, "push", jar.path, command.file], options: .init(timeout: 10))
        guard pushed?.succeeded == true else { return false }
        let check = await ProcessRunner.run(adb, ["-s", serial, "shell"] + command.checksum,
                                            options: .init(timeout: 10, outputLimit: 4096))
        return check.map { TrueMouseCommand.matches($0.outputString, sha256: sha256) } ?? false
    }
}

/// The mouse helper on the phone for one window of Conduit's own scrcpy. The client writes to a pipe that is
/// the input of our `adb shell`, so nothing else can reach the helper and nothing passes through this app. The
/// pipe gets the name the client looks for only when the helper is ready; until then, and whenever something
/// goes wrong, the mouse works through scrcpy as before.
@MainActor
final class TrueMouseHelper {
    private let adb: String
    private let serial: String
    private let gate: String
    private let command: TrueMouseCommand
    private var process: PipedProcess?
    private let ready = ProcessExitSignal()
    private let exit = ProcessExitSignal()
    private(set) var isStopped = false
    /// It could not start, or left while its window is still there.
    var onLost: (() -> Void)?

    init?(adb: String, serial: String, display: Int, gate: String) {
        guard let command = TrueMouseCommand(id: .random(in: 0...UInt32.max), display: display) else { return nil }
        (self.adb, self.serial, self.gate, self.command) = (adb, serial, gate, command)
    }

    /// A name in this user's own temporary folder, for `ScrcpySessionManager` to give to the client.
    static func newGate() -> String {
        FileManager.default.temporaryDirectory.appendingPathComponent("conduit-mouse-\(UUID().uuidString)").path
    }

    func start() async {
        let isThere = await PhoneHelperFile.put(command, adb: adb, serial: serial)
        guard !isStopped else { return clean() }
        guard isThere else { return lost() }

        let (adb, arguments, gate) = (adb, ["-s", serial, "shell"] + command.run, gate)
        let helper = await Task.detached { [ready, exit] in
            PipedProcess.launch(adb, arguments, pipe: gate + ".new", firstLine: TrueMouseCommand.ready, onReady: { ready.complete(0) },
                                onExit: { exit.complete($0); ready.complete(1) })
        }.value
        guard let helper else { return isStopped ? clean() : lost() }
        process = helper
        guard !isStopped else { return end(helper, clientIsGone: false) }
        let isReady = await ready.wait(timeout: .seconds(10)) && exit.exitStatus == nil
        if isStopped { return }
        guard isReady else { return lost() }
        // Now the client finds it.
        guard rename(gate + ".new", gate) == 0 else { return lost() }
        while await !exit.wait(timeout: .seconds(3600)) {}
        if !isStopped { lost() }
    }

    /// The window is gone, or the mouse is to go through scrcpy again.
    func stop(windowIsGone: Bool) {
        guard !isStopped else { return }
        isStopped = true
        onLost = nil
        unlink(gate)
        unlink(gate + ".new")
        if let process { end(process, clientIsGone: windowIsGone) }
    }

    private func lost() {
        let report = onLost
        if process == nil { clean() }
        stop(windowIsGone: false)
        report?()
    }

    /// The helper lifts what is held and leaves when its input ends: once both the client's end and ours are
    /// closed, or with our adb.
    private func end(_ helper: PipedProcess, clientIsGone: Bool) {
        helper.closeInput()
        Task {
            if clientIsGone, await exit.wait(timeout: .seconds(1)), exit.exitStatus == 0 { return }
            helper.terminate()
            try? await Task.sleep(for: .seconds(1))
            clean()
        }
    }

    private func clean() {
        let (adb, serial, line) = (adb, serial, command.clean)
        Task.detached(priority: .utility) {
            _ = await ProcessRunner.run(adb, ["-s", serial, "shell", line], options: .init(timeout: 10))
        }
    }
}

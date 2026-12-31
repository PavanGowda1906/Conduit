import ConduitHelpers
import Foundation

/// "Continue here": makes the screen of an app's window offer what the phone's own screen does, a touch panel above all.
/// Android builds the page of an app anew when it moves to a screen that offers something else, and a half-typed text or a
/// playing video is gone. Conduit's helper on the phone does it (`linux/crates/conduit-mirror/helper`, `Twin.java`) and
/// stays until that screen is gone, so that the way back is the same.
@MainActor
final class ScreenTwin {
    private let adb: String
    private let serial: String
    private let command: TrueMouseCommand
    private var process: PipedProcess?
    private let answer = ProcessExitSignal()
    private let exit = ProcessExitSignal()
    private var isStopped = false

    init?(adb: String, serial: String, display: Int) {
        guard display != 0, let command = TrueMouseCommand(id: .random(in: 0...UInt32.max), display: display, program: .twin) else { return nil }
        (self.adb, self.serial, self.command) = (adb, serial, command)
    }

    enum Answer {
        /// An app can move there and back and go on where it was, until `stop`.
        case ready
        /// This phone lets nobody do that.
        case refused
        /// It did not work this time.
        case failed
    }

    /// What `Twin.java` ends with after "refused".
    private static let refused: Int32 = 6

    func start() async -> Answer {
        guard await PhoneHelperFile.put(command, adb: adb, serial: serial), !isStopped else {
            clean()
            return .failed
        }
        let pipe = FileManager.default.temporaryDirectory.appendingPathComponent("conduit-twin-\(UUID().uuidString)").path
        let (adb, arguments) = (adb, ["-s", serial, "shell"] + command.run)
        process = await Task.detached { [answer, exit] in
            let helper = PipedProcess.launch(adb, arguments, pipe: pipe, firstLine: TrueMouseCommand.ready, onReady: { answer.complete(0) },
                                             onExit: { exit.complete($0); answer.complete(1) })
            // Nobody else is to write to it.
            unlink(pipe)
            return helper
        }.value
        guard process != nil, !isStopped, await answer.wait(timeout: .seconds(10)), exit.exitStatus == nil, !isStopped else {
            let status = exit.exitStatus
            leave()
            return status == Self.refused ? .refused : .failed
        }
        return .ready
    }

    /// The window is gone, or going.
    func stop() {
        guard !isStopped else { return }
        leave()
    }

    /// It waits for its screen to go, takes the panel away and leaves by itself.
    private func leave() {
        isStopped = true
        guard let helper = process else { return clean() }
        process = nil
        helper.closeInput()
        Task {
            if await exit.wait(timeout: .seconds(8)) { return }
            helper.terminate()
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

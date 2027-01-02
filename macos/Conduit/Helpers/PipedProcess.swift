import Foundation

/// A program whose input is a named pipe that another process writes to, so that nothing passes through this one
/// (`TrueMouseHelper`).
public final class PipedProcess: @unchecked Sendable {
    private let process = Process()
    private let lock = NSLock()
    /// Our own writing end: without it the program would see the end of its input before anyone else has opened
    /// the pipe.
    private var input: Int32 = -1

    /// Makes `pipe`, only for this user, and starts the program. `onReady` is called when it has printed
    /// `firstLine`, `onExit` once with its status. Nil when it could not start; then nothing is left behind. Not on the
    /// main thread.
    public static func launch(_ executable: String, _ arguments: [String], pipe: String, firstLine: String,
                              onReady: @escaping @Sendable () -> Void, onExit: @escaping @Sendable (Int32) -> Void) -> PipedProcess? {
        guard mkfifo(pipe, 0o600) == 0 else { return nil }
        // Neither may wait for the other end.
        let reading = open(pipe, O_RDONLY | O_NONBLOCK | O_CLOEXEC)
        let writing = open(pipe, O_WRONLY | O_NONBLOCK | O_CLOEXEC)
        let me = PipedProcess()
        me.input = writing
        // The program itself does wait for input.
        let isOpen = reading >= 0 && writing >= 0 && fcntl(reading, F_SETFL, 0) != -1
        if isOpen, me.start(executable, arguments, reading: reading, firstLine: firstLine, onReady: onReady, onExit: onExit) {
            close(reading)
            return me
        }
        if reading >= 0 { close(reading) }
        me.closeInput()
        unlink(pipe)
        return nil
    }

    private func start(_ executable: String, _ arguments: [String], reading: Int32, firstLine: String,
                       onReady: @escaping @Sendable () -> Void, onExit: @escaping @Sendable (Int32) -> Void) -> Bool {
        let output = Pipe.closedToOthers()
        process.executableURL = URL(fileURLWithPath: executable)
        process.arguments = arguments
        process.standardInput = FileHandle(fileDescriptor: reading, closeOnDealloc: false)
        process.standardOutput = output
        process.standardError = FileHandle.nullDevice
        let lines = FirstLine(firstLine, onReady)
        output.fileHandleForReading.readabilityHandler = { fh in
            let chunk = fh.availableData
            if chunk.isEmpty { fh.readabilityHandler = nil } else { lines.feed(chunk) }
        }
        process.terminationHandler = { onExit($0.terminationStatus) }
        do {
            try process.run()
            return true
        } catch {
            process.terminationHandler = nil
            output.fileHandleForReading.readabilityHandler = nil
            return false
        }
    }

    public func closeInput() {
        lock.lock()
        defer { lock.unlock() }
        if input >= 0 { close(input) }
        input = -1
    }

    public func terminate() {
        if process.isRunning { process.terminate() }
    }

    /// Fed from one queue. Other programs' warnings may come before the line.
    private final class FirstLine: @unchecked Sendable {
        private let wanted: String
        private var report: (() -> Void)?
        private var text = Data()

        init(_ wanted: String, _ report: @escaping () -> Void) {
            (self.wanted, self.report) = (wanted, report)
        }

        func feed(_ chunk: Data) {
            guard let report else { return }
            text.append(chunk)
            let lines = String(decoding: text, as: UTF8.self).split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }
            if lines.contains(wanted) {
                self.report = nil
                report()
            } else if text.count > 65536 {
                text = Data()
            }
        }
    }
}

import Foundation

/// A long-running helper whose stdout is handled line by line. Closing its stdin is how it is asked
/// to end; that also happens when this app dies, so a phone-side script can clean up after it.
/// Output is never logged or kept; stderr is dropped.
public final class LineProcess: @unchecked Sendable {
    private let process = Process()
    private let input = Pipe()
    private let grace: TimeInterval
    private let lock = NSLock()
    private var closed = false

    /// nil when the tool cannot be launched. `onExit` runs once, after the last line. Both
    /// callbacks run on background threads, never at the same time.
    /// - `grace`: how long it may take to end after `close` before it is terminated.
    public init?(_ executable: String, _ arguments: [String], grace: TimeInterval = 3,
                 onLine: @escaping @Sendable (String) -> Void, onExit: @escaping @Sendable () -> Void) {
        self.grace = grace
        let output = Pipe()
        process.executableURL = URL(fileURLWithPath: executable)
        process.arguments = arguments
        process.standardInput = input
        process.standardOutput = output
        process.standardError = FileHandle.nullDevice
        // The Rust core's adb children inherit whatever is open; a copy of `input` there would keep
        // this helper running after `close`, or after this app is gone.
        for end in [input.fileHandleForReading, input.fileHandleForWriting, output.fileHandleForReading, output.fileHandleForWriting] {
            _ = fcntl(end.fileDescriptor, F_SETFD, FD_CLOEXEC)
        }
        let finished = DispatchGroup()
        finished.enter()
        finished.enter()
        let lines = Lines()
        output.fileHandleForReading.readabilityHandler = { handle in
            let chunk = handle.availableData
            if chunk.isEmpty {
                handle.readabilityHandler = nil
                finished.leave()
            } else {
                lines.feed(chunk).forEach(onLine)
            }
        }
        process.terminationHandler = { _ in finished.leave() }
        do {
            try process.run()
        } catch {
            process.terminationHandler = nil
            output.fileHandleForReading.readabilityHandler = nil
            finished.leave()
            finished.leave()
            return nil
        }
        finished.notify(queue: .global(qos: .userInitiated), execute: onExit)
    }

    public func close() {
        lock.lock()
        let first = !closed
        closed = true
        lock.unlock()
        guard first else { return }
        try? input.fileHandleForWriting.close()
        DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + grace) { [process] in
            if process.isRunning { process.terminate() }
        }
    }

    private final class Lines: @unchecked Sendable {
        private let lock = NSLock()
        private var scanner = ScrcpyLineScanner()
        func feed(_ chunk: Data) -> [String] {
            lock.lock()
            defer { lock.unlock() }
            return scanner.feed(chunk)
        }
    }
}

import Foundation

/// One finished `adb` invocation. Output is kept in memory only and never logged: `getprop`
/// values and adb errors are fine to show, but nothing here is written to disk.
struct AdbResult: Sendable {
    let status: Int32
    let output: String
    let timedOut: Bool
    /// More output arrived than the cap kept: `output` is incomplete (R-30).
    var truncated = false

    var succeeded: Bool { status == 0 && !timedOut }
}

/// One finished `adb` invocation whose stdout is binary (`exec-out screencap -p`). The bytes stay in
/// memory only: never logged, never written to disk.
struct AdbDataResult: Sendable {
    let status: Int32
    /// stdout, at most the requested cap.
    let data: Data
    /// The first part of stderr, for error messages.
    let errorOutput: String
    /// stdout reached the cap; the process was stopped and `data` is incomplete.
    let truncated: Bool
    let timedOut: Bool

    var succeeded: Bool { status == 0 && !timedOut && !truncated }
}

/// Runs `adb` with an argument array (never a shell string) off the main thread, with a hard
/// timeout. Every argument is either a constant or a value validated by `WirelessScrcpy`.
enum AdbRunner {
    /// Default cap on kept output; adb replies here are a line or two.
    static let defaultOutputLimit = 16 * 1024

    static func run(_ arguments: [String], timeout: TimeInterval = 10,
                    outputLimit: Int = defaultOutputLimit) async -> AdbResult? {
        guard let adb = TunnelModel.locateADB() else { return nil }
        return await Task.detached(priority: .userInitiated) {
            runBlocking(adbPath: adb, arguments: arguments, timeout: timeout, outputLimit: outputLimit)
        }.value
    }

    /// Blocks the calling thread. Only for app termination, where an async hop is not possible.
    nonisolated static func runBlocking(adbPath: String, arguments: [String], timeout: TimeInterval,
                                        outputLimit: Int = defaultOutputLimit) -> AdbResult? {
        let proc = Process()
        let pipe = Pipe()
        proc.executableURL = URL(fileURLWithPath: adbPath)
        proc.arguments = arguments
        proc.standardInput = FileHandle.nullDevice
        proc.standardOutput = pipe
        proc.standardError = pipe
        let collected = OutputBuffer(limit: outputLimit)
        pipe.fileHandleForReading.readabilityHandler = { fh in
            let chunk = fh.availableData
            if chunk.isEmpty {
                fh.readabilityHandler = nil
            } else {
                collected.append(chunk)
            }
        }
        do {
            try proc.run()
        } catch {
            pipe.fileHandleForReading.readabilityHandler = nil
            return nil
        }
        let deadline = Date().addingTimeInterval(timeout)
        while proc.isRunning && Date() < deadline {
            Thread.sleep(forTimeInterval: 0.02)
        }
        var timedOut = false
        if proc.isRunning {
            timedOut = true
            proc.terminate()
            proc.waitUntilExit()
        }
        pipe.fileHandleForReading.readabilityHandler = nil
        collected.append(pipe.fileHandleForReading.readDataToEndOfFile())
        return AdbResult(status: proc.terminationStatus, output: collected.string, timedOut: timedOut,
                         truncated: collected.overflowed)
    }

    /// Like `run`, but stdout is kept as raw bytes (up to `maxBytes`) apart from stderr. When the
    /// cap is hit the process is stopped and the result is marked `truncated`.
    static func runData(_ arguments: [String], timeout: TimeInterval, maxBytes: Int) async -> AdbDataResult? {
        guard let adb = TunnelModel.locateADB() else { return nil }
        return await Task.detached(priority: .userInitiated) {
            runDataBlocking(adbPath: adb, arguments: arguments, timeout: timeout, maxBytes: maxBytes)
        }.value
    }

    nonisolated private static func runDataBlocking(adbPath: String, arguments: [String], timeout: TimeInterval,
                                                    maxBytes: Int) -> AdbDataResult? {
        let proc = Process()
        let out = Pipe()
        let err = Pipe()
        proc.executableURL = URL(fileURLWithPath: adbPath)
        proc.arguments = arguments
        proc.standardInput = FileHandle.nullDevice
        proc.standardOutput = out
        proc.standardError = err
        let stdout = OutputBuffer(limit: maxBytes)
        let stderr = OutputBuffer(limit: 2 * 1024)
        for (pipe, buffer) in [(out, stdout), (err, stderr)] {
            pipe.fileHandleForReading.readabilityHandler = { fh in
                let chunk = fh.availableData
                if chunk.isEmpty {
                    fh.readabilityHandler = nil
                } else {
                    buffer.append(chunk)
                }
            }
        }
        do {
            try proc.run()
        } catch {
            out.fileHandleForReading.readabilityHandler = nil
            err.fileHandleForReading.readabilityHandler = nil
            return nil
        }
        let deadline = Date().addingTimeInterval(timeout)
        while proc.isRunning && Date() < deadline && !stdout.overflowed {
            Thread.sleep(forTimeInterval: 0.01)
        }
        var timedOut = false
        if proc.isRunning {
            timedOut = !stdout.overflowed
            proc.terminate()
            proc.waitUntilExit()
        }
        out.fileHandleForReading.readabilityHandler = nil
        err.fileHandleForReading.readabilityHandler = nil
        stdout.append(out.fileHandleForReading.readDataToEndOfFile())
        stderr.append(err.fileHandleForReading.readDataToEndOfFile())
        return AdbDataResult(status: proc.terminationStatus, data: stdout.data, errorOutput: stderr.string,
                             truncated: stdout.overflowed, timedOut: timedOut)
    }

    private final class OutputBuffer: @unchecked Sendable {
        private let lock = NSLock()
        private var storage = Data()
        private var dropped = false
        private let limit: Int

        init(limit: Int) { self.limit = limit }

        func append(_ chunk: Data) {
            guard !chunk.isEmpty else { return }
            lock.lock()
            let room = limit - storage.count
            if chunk.count > room { dropped = true }
            if room > 0 { storage.append(chunk.prefix(room)) }
            lock.unlock()
        }

        /// More bytes arrived than the limit allows.
        var overflowed: Bool {
            lock.lock()
            defer { lock.unlock() }
            return dropped
        }

        var data: Data {
            lock.lock()
            defer { lock.unlock() }
            return storage
        }

        var string: String {
            lock.lock()
            defer { lock.unlock() }
            return String(decoding: storage, as: UTF8.self)
        }
    }
}

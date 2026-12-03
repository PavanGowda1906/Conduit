import Foundation

/// One finished `adb` invocation. Output is kept in memory only and never logged: `getprop`
/// values and adb errors are fine to show, but nothing here is written to disk.
struct AdbResult: Sendable {
    let status: Int32
    let output: String
    let timedOut: Bool

    var succeeded: Bool { status == 0 && !timedOut }
}

/// Runs `adb` with an argument array (never a shell string) off the main thread, with a hard
/// timeout. Every argument is either a constant or a value validated by `WirelessScrcpy`.
enum AdbRunner {
    /// Largest output kept; adb replies here are a line or two.
    private static let outputLimit = 16 * 1024

    static func run(_ arguments: [String], timeout: TimeInterval = 10) async -> AdbResult? {
        guard let adb = TunnelModel.locateADB() else { return nil }
        return await Task.detached(priority: .userInitiated) {
            runBlocking(adbPath: adb, arguments: arguments, timeout: timeout)
        }.value
    }

    /// Blocks the calling thread. Only for app termination, where an async hop is not possible.
    nonisolated static func runBlocking(adbPath: String, arguments: [String], timeout: TimeInterval) -> AdbResult? {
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
        return AdbResult(status: proc.terminationStatus, output: collected.string, timedOut: timedOut)
    }

    private final class OutputBuffer: @unchecked Sendable {
        private let lock = NSLock()
        private var data = Data()
        private let limit: Int

        init(limit: Int) { self.limit = limit }

        func append(_ chunk: Data) {
            lock.lock()
            if data.count < limit { data.append(chunk.prefix(limit - data.count)) }
            lock.unlock()
        }

        var string: String {
            lock.lock()
            defer { lock.unlock() }
            return String(decoding: data, as: UTF8.self)
        }
    }
}

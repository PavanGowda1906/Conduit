import ConduitHelpers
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

/// Runs `adb` with an argument array (never a shell string), with a hard timeout, through the
/// shared `ProcessRunner` (no polling sleeps; cancelling the caller stops the child, R-40). Every
/// argument is either a constant or a value validated by `WirelessScrcpy`.
enum AdbRunner {
    /// Default cap on kept output; adb replies here are a line or two.
    static let defaultOutputLimit = 16 * 1024

    static func run(_ arguments: [String], timeout: TimeInterval = 10,
                    outputLimit: Int = defaultOutputLimit) async -> AdbResult? {
        guard let adb = TunnelModel.locateADB() else { return nil }
        let out = await ProcessRunner.run(adb, arguments, options: options(timeout, outputLimit))
        return out.map(result)
    }

    /// Blocks the calling thread. Only for app termination, where an async hop is not possible.
    nonisolated static func runBlocking(adbPath: String, arguments: [String], timeout: TimeInterval,
                                        outputLimit: Int = defaultOutputLimit) -> AdbResult? {
        ProcessRunner.runBlocking(adbPath, arguments, options: options(timeout, outputLimit)).map(result)
    }

    /// Like `run`, but stdout is kept as raw bytes (up to `maxBytes`) apart from stderr. When the
    /// cap is hit the process is stopped and the result is marked `truncated`.
    static func runData(_ arguments: [String], timeout: TimeInterval, maxBytes: Int) async -> AdbDataResult? {
        guard let adb = TunnelModel.locateADB() else { return nil }
        let opts = ProcessRunner.Options(timeout: timeout, outputLimit: maxBytes, errorLimit: 2 * 1024,
                                         stopWhenTruncated: true)
        guard let out = await ProcessRunner.run(adb, arguments, options: opts) else { return nil }
        return AdbDataResult(status: out.status, data: out.output, errorOutput: out.errorString,
                             truncated: out.truncated, timedOut: out.timedOut)
    }

    nonisolated private static func options(_ timeout: TimeInterval, _ limit: Int) -> ProcessRunner.Options {
        ProcessRunner.Options(timeout: timeout, outputLimit: limit, mergeStderr: true)
    }

    nonisolated private static func result(_ out: ProcessOutcome) -> AdbResult {
        AdbResult(status: out.status, output: out.outputString, timedOut: out.timedOut, truncated: out.truncated)
    }
}

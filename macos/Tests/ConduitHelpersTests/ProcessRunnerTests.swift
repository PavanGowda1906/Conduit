import Foundation
import Testing
@testable import ConduitHelpers

/// The shared runner (audit 4.2, F-60, R-40) against system tools only; nothing touches a device.
@Suite struct ProcessRunnerTests {
    @Test func capturesOutputAndStatus() async throws {
        let out = try #require(await ProcessRunner.run("/bin/echo", ["hello"], options: .init(timeout: 30, outputLimit: 64)))
        #expect(out.status == 0)
        #expect(out.succeeded)
        #expect(out.outputString == "hello\n")
        let fail = try #require(await ProcessRunner.run("/usr/bin/false", [], options: .init(timeout: 30)))
        #expect(fail.status != 0)
        #expect(!fail.succeeded && !fail.timedOut)
    }

    @Test func theChildGetsTheGivenEnvironment() async throws {
        let out = try #require(await ProcessRunner.run("/usr/bin/env", [], options: .init(timeout: 30, outputLimit: 256, environment: ["ADB": "/x"])))
        #expect(out.outputString.split(separator: "\n").contains("ADB=/x"))
        #expect(!out.outputString.contains("HOME="))
    }

    @Test func aMissingToolIsNil() async {
        #expect(await ProcessRunner.run("/nonexistent/tool", [], options: .init(timeout: 1)) == nil)
    }

    @Test func theDeadlineStopsAHungChild() async throws {
        let start = Date()
        let out = try #require(await ProcessRunner.run("/bin/sleep", ["30"], options: .init(timeout: 0.3)))
        #expect(out.timedOut)
        #expect(!out.succeeded)
        #expect(Date().timeIntervalSince(start) < 20) // well before the child would end; a busy build machine is slow
    }

    @Test func cancellationTerminatesTheChild() async throws {
        let start = Date()
        let task = Task { await ProcessRunner.run("/bin/sleep", ["30"], options: .init(timeout: 60)) }
        try await Task.sleep(for: .milliseconds(200))
        task.cancel()
        let out = await task.value
        #expect(out?.succeeded != true)
        #expect(Date().timeIntervalSince(start) < 20) // well before the child would end; a busy build machine is slow
    }

    @Test func outputIsCappedAndCanStopTheChild() async throws {
        // `yes` never ends on its own: only the cap stops it.
        let out = try #require(await ProcessRunner.run(
            "/usr/bin/yes", [], options: .init(timeout: 10, outputLimit: 1024, stopWhenTruncated: true)))
        #expect(out.truncated)
        #expect(!out.timedOut)
        #expect(out.output.count == 1024)
    }

    @Test func stderrCanBeKeptApartOrMerged() async throws {
        let apart = try #require(await ProcessRunner.run(
            "/bin/sh", ["-c", "echo out; echo err >&2"], options: .init(timeout: 30, outputLimit: 64, errorLimit: 64)))
        #expect(apart.outputString == "out\n")
        #expect(apart.errorString == "err\n")
        let merged = try #require(await ProcessRunner.run(
            "/bin/sh", ["-c", "echo out; echo err >&2"], options: .init(timeout: 30, outputLimit: 64, mergeStderr: true)))
        #expect(merged.outputString.contains("out") && merged.outputString.contains("err"))
    }

    // 2026-12-28: "Setting up…" never ended. The core's `adb track-devices` had a copy of the pipe.
    @Test func aPipeSomebodyElseHoldsDoesNotKeepTheAnswer() async throws {
        let start = Date()
        let out = try #require(await ProcessRunner.run(
            "/bin/sh", ["-c", "echo hi; sleep 60 & exit 0"], options: .init(timeout: 10, outputLimit: 64, errorLimit: 64)))
        #expect(out.succeeded && out.outputString == "hi\n")
        #expect(Date().timeIntervalSince(start) < 30)
    }

    @Test func aPipeIsClosedToOtherPrograms() {
        let pipe = Pipe.closedToOthers()
        for end in [pipe.fileHandleForReading, pipe.fileHandleForWriting] {
            #expect(fcntl(end.fileDescriptor, F_GETFD) & FD_CLOEXEC != 0)
        }
    }

    @Test func blockingVariantWaitsWithoutPolling() throws {
        let out = try #require(ProcessRunner.runBlocking("/bin/echo", ["x"], options: .init(timeout: 30, outputLimit: 16)))
        #expect(out.outputString == "x\n")
        let hung = try #require(ProcessRunner.runBlocking("/bin/sleep", ["30"], options: .init(timeout: 0.3)))
        #expect(hung.timedOut)
    }
}

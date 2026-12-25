import Foundation
import Testing
@testable import ConduitHelpers

@Suite struct StreamMeterTests {
    // MARK: The same cases as `embed/meter.rs` in the Linux app

    @Test func offUntilAskedFor() throws {
        let name = "conduit.test.meter.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        #expect(!StreamReading.isWanted(in: defaults))
        StreamReading.setWanted(true, in: defaults)
        #expect(StreamReading.isWanted(in: defaults))
        #expect(DefaultsKey.streamMeter.rawValue == "conduit.stream.meter", "the Linux app's key")
    }

    @Test func saysOnlyWhatItKnows() {
        var r = StreamReading(fps: 59.7, delayMs: 13.6, mbps: 7.84, route: .bridge)
        #expect(r.line == "60 fps  ·  14 ms  ·  7.8 Mbit/s  ·  Wi-Fi")
        r.delayMs = nil
        r.route = nil
        #expect(r.line == "60 fps  ·  7.8 Mbit/s")
        #expect(StreamReading().line == "")
    }

    // MARK: What scrcpy counts

    @Test func readsTheFrameLinesOnly() {
        #expect(ScrcpyNotice.parse(line: "INFO: 60 fps") == .frames(60))
        #expect(ScrcpyNotice.parse(line: "INFO: 0 fps") == .frames(0))
        #expect(ScrcpyNotice.parse(line: "INFO: 57 fps (+3 frames skipped)") == .frames(57))
        for other in ["INFO: FPS counter started", "INFO: FPS counter stopped", "[server] INFO: 60 fps", "INFO: fps", "INFO: -4 fps",
                      "INFO: 60 fpsx", "INFO: 6 0 fps", "WARN: 60 fps", "INFO: 99999999999999999999 fps", ""] {
            #expect(ScrcpyNotice.parse(line: other) == nil, "\(other)")
        }
    }

    // MARK: What came in

    /// As `nettop -P -x -L 1 -J bytes_in` prints it.
    @Test func readsTheBytesOfOneProcess() {
        let text = ",bytes_in,\r\nscrcpy-conduit.812,4600000,\r\n"
        #expect(ReceivedBytes.parse(text, pid: 812) == 4_600_000)
        #expect(ReceivedBytes.parse(text, pid: 12) == nil, "another process")
        #expect(ReceivedBytes.parse(",bytes_in,\n", pid: 812) == nil, "gone")
        #expect(ReceivedBytes.parse("a.b, c.812,77,\n", pid: 812) == 77)
        #expect(ReceivedBytes.parse("scrcpy.812,many,\n", pid: 812) == nil)
        #expect(ReceivedBytes.parse("", pid: 812) == nil)
        #expect(ReceivedBytes.arguments(pid: 812) == ["-P", "-x", "-L", "1", "-J", "bytes_in", "-p", "812"])
    }

    @Test func theRateNeedsTwoReadings() {
        var r = ReceivedBytes()
        #expect(r.mbps(total: 5_000_000, at: 10) == nil, "what came before is no rate")
        #expect(r.mbps(total: 7_000_000, at: 12) == 8)
        #expect(r.mbps(total: 7_000_000, at: 14) == 0)
        // Not counted for a while, or a connection of it closed: starts over.
        #expect(r.mbps(total: nil, at: 16) == nil)
        #expect(r.mbps(total: 8_000_000, at: 18) == nil)
        #expect(r.mbps(total: 1_000_000, at: 20) == nil)
        #expect(r.mbps(total: 2_000_000, at: 21) == 8)
        #expect(r.mbps(total: 3_000_000, at: 21) == nil, "no time passed")
    }

    // MARK: Lines as they are written

    /// A C program holds back what it prints to a pipe until 4 KiB are full or it ends.
    @Test(.timeLimit(.minutes(1))) func aTerminalGetsEachLineAtOnce() async throws {
        let terminal = try #require(LineTerminal())
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/usr/bin/tr")
        p.arguments = ["a-z", "A-Z"]
        let input = Pipe()
        p.standardInput = input
        p.standardOutput = terminal.childEnd
        let (chunks, sink) = AsyncStream.makeStream(of: Data.self)
        terminal.read({ sink.yield($0) }, atEnd: { sink.finish() })
        let ended = Self.end(of: p)
        try p.run()
        terminal.childStarted()
        input.fileHandleForWriting.write(Data("sixty fps\n".utf8))
        var scanner = ScrcpyLineScanner(), first: String?
        for await chunk in chunks {
            first = scanner.feed(chunk).first
            if first != nil { break }
        }
        #expect(first == "SIXTY FPS")
        #expect(p.isRunning, "it came while the program still runs")
        try input.fileHandleForWriting.close()
        // Its end closes the reader.
        for await _ in chunks {}
        var status: Int32?
        for await s in ended { status = s }
        #expect(status == 0)
    }

    /// Whoever starts the child keeps nothing but its process.
    @Test(.timeLimit(.minutes(1))) func readingGoesOnWithoutTheTerminal() async throws {
        let p = Process(), input = Pipe()
        let (chunks, sink) = AsyncStream.makeStream(of: Data.self)
        weak var gone: LineTerminal?
        do {
            let terminal = try #require(LineTerminal())
            gone = terminal
            p.executableURL = URL(fileURLWithPath: "/usr/bin/tr")
            p.arguments = ["a-z", "A-Z"]
            p.standardInput = input
            p.standardOutput = terminal.childEnd
            terminal.read({ sink.yield($0) }, atEnd: { sink.finish() })
            try p.run()
            terminal.childStarted()
        }
        defer { p.terminate() }
        #expect(gone == nil)
        // A reader that stopped would never see the end.
        let limit = Task {
            try await Task.sleep(for: .seconds(5))
            sink.finish()
        }
        defer { limit.cancel() }
        for second in ["one\n", "two\n"] {
            try await Task.sleep(for: .milliseconds(100))
            input.fileHandleForWriting.write(Data(second.utf8))
        }
        try input.fileHandleForWriting.close()
        var scanner = ScrcpyLineScanner(), lines: [String] = []
        for await chunk in chunks { lines += scanner.feed(chunk) }
        #expect(lines == ["ONE", "TWO"])
    }

    /// Its exit status, without `waitUntilExit`: that holds a thread the other tests need, and no time limit
    /// ends it.
    private static func end(of p: Process) -> AsyncStream<Int32> {
        let (status, sink) = AsyncStream.makeStream(of: Int32.self)
        p.terminationHandler = {
            sink.yield($0.terminationStatus)
            sink.finish()
        }
        return status
    }
}

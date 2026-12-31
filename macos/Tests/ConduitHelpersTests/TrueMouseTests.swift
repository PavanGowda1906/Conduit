import ConduitHelpers
import Foundation
import Testing

struct TrueMouseTests {
    /// As the Linux app starts it (`conduit-adb/src/mouse_helper.rs`).
    @Test func aPhoneThatRefusesClicksIsHeard() {
        // As scrcpy's server says it on a Xiaomi phone.
        let line = "[server] ERROR: Injecting input events requires the caller (or the source of the instrumentation, if any) to have the INJECT_EVENTS permission."
        #expect(ScrcpyNotice.parse(line: line) == .inputRefused)
        #expect(ScrcpyNotice.parse(line: "[server] ERROR: Could not invoke method") == nil)
    }

    @Test func commands() throws {
        let window = try #require(TrueMouseCommand(id: 0xabc, display: 7))
        #expect(window.run == ["CLASSPATH=/data/local/tmp/conduit-mouse-00000abc.jar", "app_process", "/",
                               "io.conduit.mouse.Main", "scid=00000abc", "display=7"])
        #expect(window.checksum == ["sha256sum", "/data/local/tmp/conduit-mouse-00000abc.jar"])
        #expect(window.clean == "rm -f /data/local/tmp/conduit-mouse-00000abc.jar; pkill -f 'conduit[.]mouse.Main scid=00000abc'")
        // The phone's own screen has to be asked for.
        #expect(try #require(TrueMouseCommand(id: .max, display: 0)).run.suffix(3) == ["scid=7fffffff", "display=0", "phone"])
        #expect(TrueMouseCommand(id: 1, display: -1) == nil)
        // "Continue here".
        let twin = try #require(TrueMouseCommand(id: 0xabc, display: 7, program: .twin))
        #expect(twin.file == window.file)
        #expect(twin.run.dropFirst().prefix(3) == ["nohup", "app_process", "/"])
        #expect(twin.run.suffix(3) == ["io.conduit.mouse.Twin", "scid=00000abc", "display=7"])
        #expect(twin.clean.hasSuffix("pkill -f 'conduit[.]mouse.Twin scid=00000abc'"))
    }

    @Test func onlyTheFileThatWasSent() {
        let sha = String(repeating: "a1", count: 32)
        #expect(TrueMouseCommand.matches("\(sha)  /data/local/tmp/conduit-mouse-00000abc.jar\n", sha256: sha))
        #expect(!TrueMouseCommand.matches("\(sha)0  /x\n", sha256: sha))
        #expect(!TrueMouseCommand.matches("sha256sum: /x: No such file or directory\n", sha256: sha))
        #expect(!TrueMouseCommand.matches("", sha256: ""))
    }

    @Test func theClientsWord() {
        #expect(ScrcpyNotice.parse(line: "INFO: Conduit: true mouse stuck") == .trueMouseStuck)
    }

    /// The other process writes straight to the program, which goes on until both ends are closed.
    @Test func aProgramFedThroughAPipe() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let (pipe, got) = (dir.appendingPathComponent("pipe").path, dir.appendingPathComponent("got"))
        let (ready, exit) = (AsyncStream<Void>.makeStream(), AsyncStream<Int32>.makeStream())
        let launched = PipedProcess.launch(
            "/bin/sh", ["-c", "echo WARNING: linker; echo ready; cat > \"$1\"; exit 7", "sh", got.path], pipe: pipe, firstLine: "ready",
            onReady: { ready.continuation.yield() }, onExit: { exit.continuation.yield($0) })
        let program = try #require(launched)
        for await _ in ready.stream { break }
        let mode = try FileManager.default.attributesOfItem(atPath: pipe)[.posixPermissions] as? Int
        #expect(mode == 0o600)
        let client = open(pipe, O_WRONLY | O_NONBLOCK)
        #expect(client >= 0)
        #expect(write(client, "abc", 3) == 3)
        program.closeInput()
        #expect(write(client, "def", 3) == 3)
        close(client)
        for await status in exit.stream {
            #expect(status == 7)
            break
        }
        #expect(try Data(contentsOf: got) == Data("abcdef".utf8))
    }

    @Test func nothingIsLeftOfAProgramThatIsNotThere() {
        let pipe = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString).path
        let launched = PipedProcess.launch("/nonexistent/adb", [], pipe: pipe, firstLine: "ready", onReady: {}, onExit: { _ in })
        #expect(launched == nil)
        #expect(!FileManager.default.fileExists(atPath: pipe))
    }
}

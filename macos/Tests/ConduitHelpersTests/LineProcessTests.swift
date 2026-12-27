import ConduitHelpers
import Foundation
import Testing

@Suite(.timeLimit(.minutes(1))) struct LineProcessTests {
    private final class Seen: @unchecked Sendable {
        private let lock = NSLock()
        private var _lines: [String] = []
        private var _exited = false
        var lines: [String] { lock.lock(); defer { lock.unlock() }; return _lines }
        var exited: Bool { lock.lock(); defer { lock.unlock() }; return _exited }
        func add(_ l: String) { lock.lock(); _lines.append(l); lock.unlock() }
        func exit() { lock.lock(); _exited = true; lock.unlock() }
        func addExit() { add("(exit)"); exit() }
    }

    private func until(_ done: () -> Bool) async { for _ in 0..<600 where !done() { try? await Task.sleep(for: .milliseconds(10)) } }

    @Test func linesArriveWhileItRunsAndClosingEndsIt() async throws {
        let seen = Seen()
        let p = try #require(LineProcess("/bin/sh", ["-c", "echo one; printf two; echo; read x; echo bye"],
                                         onLine: seen.add, onExit: seen.exit))
        await until { seen.lines.count == 2 }
        #expect(seen.lines == ["one", "two"] && !seen.exited)
        p.close()
        await until { seen.exited }
        #expect(seen.lines == ["one", "two", "bye"], "every line arrives before the exit")
    }

    @Test func oneThatIgnoresItsInputIsStopped() async throws {
        let seen = Seen()
        let p = try #require(LineProcess("/bin/sleep", ["60"], grace: 0.2, onLine: seen.add, onExit: seen.exit))
        p.close()
        p.close()
        await until { seen.exited }
        #expect(seen.exited)
    }

    // The tool itself is gone, but something it started still writes: the exit waits for that too.
    @Test func theExitComesAfterTheLastLine() async throws {
        let seen = Seen()
        let p = try #require(LineProcess("/bin/sh", ["-c", "echo one; (sleep 0.3; echo late) & exit 0"],
                                         onLine: seen.add, onExit: seen.addExit))
        await until { seen.exited }
        #expect(seen.lines == ["one", "late", "(exit)"])
        p.close()
    }

    // The Rust core starts adb without closing what it inherits. A copy of the watcher's input there
    // would keep it open after `close`, or after this app is gone.
    @Test func otherChildrenDoNotKeepItsInputOpen() async throws {
        let seen = Seen()
        let p = try #require(LineProcess("/bin/sh", ["-c", "echo up; read x"], grace: 30, onLine: seen.add, onExit: seen.exit))
        await until { seen.lines == ["up"] }
        var sibling: pid_t = 0
        var arguments: [UnsafeMutablePointer<CChar>?] = [strdup("/bin/sleep"), strdup("20"), nil]
        defer { arguments.forEach { free($0) } }
        #expect(posix_spawn(&sibling, "/bin/sleep", nil, nil, &arguments, environ) == 0)
        defer { kill(sibling, SIGKILL); waitpid(sibling, nil, 0) }
        let start = Date()
        p.close()
        await until { seen.exited }
        #expect(seen.exited && Date().timeIntervalSince(start) < 15) // the sibling ends after 20
    }

    @Test func aMissingToolIsNil() {
        #expect(LineProcess("/nonexistent/tool", [], onLine: { _ in }, onExit: {}) == nil)
    }
}

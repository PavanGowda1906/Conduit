import Foundation

/// How a finished child process ended. Output stays in memory only: never logged, never written
/// to disk.
public struct ProcessOutcome: Sendable {
    public let status: Int32
    /// stdout, or stdout and stderr interleaved when `mergeStderr` was set (at most `outputLimit`).
    public let output: Data
    /// The first part of stderr when it was captured separately.
    public let errorOutput: Data
    /// Stopped at the deadline (or by cancellation) rather than exiting on its own.
    public let timedOut: Bool
    /// More output arrived than the limit kept.
    public let truncated: Bool

    public var succeeded: Bool { status == 0 && !timedOut }
    public var outputString: String { String(decoding: output, as: UTF8.self) }
    public var errorString: String { String(decoding: errorOutput, as: UTF8.self) }
}

extension Pipe {
    /// A pipe for one child only. The Rust core's adb children inherit whatever is open, and one of them runs as long as
    /// the app: with a copy of the writing end there, the reader here never sees the end.
    public static func closedToOthers() -> Pipe {
        let pipe = Pipe()
        for end in [pipe.fileHandleForReading, pipe.fileHandleForWriting] { _ = fcntl(end.fileDescriptor, F_SETFD, FD_CLOEXEC) }
        return pipe
    }
}

/// The one way the app runs a helper tool (audit 4.2 collapse of four spawn-with-timeout copies;
/// F-60; R-40): an argument array (never a shell string), exit observed through
/// `terminationHandler` instead of a polling sleep, a hard deadline, and cancellation that
/// terminates the child.
public enum ProcessRunner {
    public struct Options: Sendable {
        public var timeout: TimeInterval
        /// Keep stdout (or the merged stream) up to this many bytes; 0 discards it.
        public var outputLimit: Int
        /// Interleave stderr into `output` instead of keeping it apart.
        public var mergeStderr: Bool
        /// Keep this much of stderr apart (ignored when merged); 0 discards it.
        public var errorLimit: Int
        /// Stop the child as soon as stdout exceeds `outputLimit` (a binary capture).
        public var stopWhenTruncated: Bool
        /// The child's whole environment; `nil`: this process's own.
        public var environment: [String: String]?

        public init(timeout: TimeInterval, outputLimit: Int = 0, mergeStderr: Bool = false,
                    errorLimit: Int = 0, stopWhenTruncated: Bool = false, environment: [String: String]? = nil) {
            self.timeout = timeout
            self.outputLimit = outputLimit
            self.mergeStderr = mergeStderr
            self.errorLimit = errorLimit
            self.stopWhenTruncated = stopWhenTruncated
            self.environment = environment
        }
    }

    /// Runs `executable` and returns when it exits, times out or the calling task is cancelled.
    /// `nil` when it could not be launched. Never blocks a thread while waiting.
    public static func run(_ executable: String, _ arguments: [String], options: Options) async -> ProcessOutcome? {
        let run = Running(executable: executable, arguments: arguments, options: options)
        return await withTaskCancellationHandler {
            await withCheckedContinuation { (cont: CheckedContinuation<ProcessOutcome?, Never>) in
                run.start { cont.resume(returning: $0) }
            }
        } onCancel: {
            run.stop()
        }
    }

    /// Blocks the calling thread until the child exits or times out, waiting on a semaphore (no
    /// polling). Only for app termination, where an async hop is not possible.
    public static func runBlocking(_ executable: String, _ arguments: [String], options: Options) -> ProcessOutcome? {
        let run = Running(executable: executable, arguments: arguments, options: options)
        let done = DispatchSemaphore(value: 0)
        let box = OutcomeBox()
        run.start { box.value = $0; done.signal() }
        done.wait()
        return box.value
    }

    private final class OutcomeBox: @unchecked Sendable {
        var value: ProcessOutcome?
    }

    /// One child: launch, deadline, exit. Every transition happens once, under `lock`.
    private final class Running: @unchecked Sendable {
        private let lock = NSLock()
        private let process = Process()
        private let options: Options
        private let stdout: CappedBuffer
        private let stderr: CappedBuffer
        private let outPipe: Pipe?
        private let errPipe: Pipe?
        private var finished = false
        private var stoppedEarly = false
        private var cancelled = false
        private var completion: (@Sendable (ProcessOutcome?) -> Void)?
        /// One entry per captured pipe, left when its reader sees end of file: the outcome is built
        /// only after every chunk a reader took off a pipe is in its buffer.
        private let drained = DispatchGroup()
        /// The pipes that have not ended yet.
        private var open: Set<ObjectIdentifier> = []
        /// How long after the child's own end its output may take to end too: somebody else may hold the pipe.
        private static let grace: TimeInterval = 3

        init(executable: String, arguments: [String], options: Options) {
            self.options = options
            stdout = CappedBuffer(limit: options.outputLimit)
            stderr = CappedBuffer(limit: options.mergeStderr ? 0 : options.errorLimit)
            process.executableURL = URL(fileURLWithPath: executable)
            process.arguments = arguments
            if let environment = options.environment { process.environment = environment }
            process.standardInput = FileHandle.nullDevice
            if options.outputLimit > 0 {
                let p = Pipe.closedToOthers()
                outPipe = p
                process.standardOutput = p
                if options.mergeStderr { process.standardError = p }
            } else {
                outPipe = nil
                process.standardOutput = FileHandle.nullDevice
                if options.mergeStderr { process.standardError = FileHandle.nullDevice }
            }
            if !options.mergeStderr, options.errorLimit > 0 {
                let p = Pipe.closedToOthers()
                errPipe = p
                process.standardError = p
            } else {
                errPipe = nil
                if !options.mergeStderr { process.standardError = FileHandle.nullDevice }
            }
        }

        func start(_ done: @escaping @Sendable (ProcessOutcome?) -> Void) {
            lock.lock()
            completion = done
            let alreadyCancelled = cancelled
            lock.unlock()
            if alreadyCancelled {
                finish(nil)
                return
            }
            for (pipe, buffer) in [(outPipe, stdout), (errPipe, stderr)] {
                guard let pipe else { continue }
                let watchesCap = buffer === stdout && options.stopWhenTruncated
                drained.enter()
                lock.lock()
                open.insert(ObjectIdentifier(pipe))
                lock.unlock()
                // Strong captures: the child's handlers keep this object alive until it exits.
                pipe.fileHandleForReading.readabilityHandler = { fh in
                    let chunk = fh.availableData
                    if chunk.isEmpty {
                        self.ended(pipe)
                        return
                    }
                    buffer.append(chunk)
                    if watchesCap, buffer.overflowed { self.terminate(early: false) }
                }
            }
            process.terminationHandler = { _ in self.exited() }
            do {
                try process.run()
            } catch {
                process.terminationHandler = nil
                endAll()
                finish(nil)
                return
            }
            let timeout = options.timeout
            DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + timeout) { [weak self] in
                self?.terminate(early: true)
            }
        }

        /// Cancellation: stop the child (or keep it from starting).
        func stop() {
            lock.lock()
            cancelled = true
            lock.unlock()
            terminate(early: true)
        }

        private func terminate(early: Bool) {
            lock.lock()
            let running = !finished && process.isRunning
            if running, early { stoppedEarly = true }
            lock.unlock()
            if running { process.terminate() }
        }

        /// The child is gone; its output is complete once each pipe's reader has hit end of file.
        /// (Taking the handlers away here and reading the rest raced a reader that had already
        /// taken a chunk off the pipe but not yet stored it, and lost that chunk.)
        private func exited() {
            process.terminationHandler = nil
            DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + Self.grace) { [weak self] in self?.endAll() }
            drained.notify(queue: .global(qos: .utility)) {
                self.lock.lock()
                let early = self.stoppedEarly
                self.lock.unlock()
                self.finish(ProcessOutcome(status: self.process.terminationStatus, output: self.stdout.data,
                                           errorOutput: self.stderr.data, timedOut: early,
                                           truncated: self.stdout.overflowed))
            }
        }

        private func endAll() {
            for case let pipe? in [outPipe, errPipe] { ended(pipe) }
        }

        /// Once for each pipe: its reader saw the end, or nobody waits for that any more.
        private func ended(_ pipe: Pipe) {
            lock.lock()
            let first = open.remove(ObjectIdentifier(pipe)) != nil
            lock.unlock()
            guard first else { return }
            pipe.fileHandleForReading.readabilityHandler = nil
            drained.leave()
        }

        private func finish(_ outcome: ProcessOutcome?) {
            lock.lock()
            guard !finished else {
                lock.unlock()
                return
            }
            finished = true
            let done = completion
            completion = nil
            lock.unlock()
            done?(outcome)
        }
    }

    /// Keeps at most `limit` bytes and remembers whether more arrived.
    private final class CappedBuffer: @unchecked Sendable {
        private let lock = NSLock()
        private var storage = Data()
        private var dropped = false
        private let limit: Int

        init(limit: Int) { self.limit = limit }

        func append(_ chunk: Data) {
            guard !chunk.isEmpty else { return }
            lock.lock()
            defer { lock.unlock() }
            let room = limit - storage.count
            if chunk.count > room { dropped = true }
            if room > 0 { storage.append(chunk.prefix(room)) }
        }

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
    }
}

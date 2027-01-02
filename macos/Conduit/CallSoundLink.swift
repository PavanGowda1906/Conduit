import ConduitHelpers
import CryptoKit
import Foundation

/// One run of the call helper on the phone: `adb shell` with both ends in this app's hands.
final class CallSoundLink: @unchecked Sendable {
    private let process = Process()
    private let input = Pipe.closedToOthers()
    private let output = Pipe.closedToOthers()
    private let lock = NSLock()
    private var isClosed = false
    /// What did not fit into the pipe of a record that is half on its way.
    private var rest = Data()

    /// Brings the helper to the phone and asks what it allows. Nil: no answer.
    static func ability(adb: String, serial: String) async -> CallSoundAbility? {
        let command = CallSoundCommand(id: .random(in: 0...UInt32.max))
        guard await bring(command, adb: adb, serial: serial),
              let r = await ProcessRunner.run(adb, ["-s", serial, "shell", command.can], options: .init(timeout: 15, outputLimit: 4096)) else { return nil }
        return CallSoundAbility(r.outputString)
    }

    /// `onRecord` and `onEnd` come on threads of their own, `onEnd` once and last.
    static func start(adb: String, serial: String, onRecord: @escaping @Sendable (CallSoundReader.Record) -> Void,
                      onEnd: @escaping @Sendable () -> Void) async -> CallSoundLink? {
        let command = CallSoundCommand(id: .random(in: 0...UInt32.max))
        guard await bring(command, adb: adb, serial: serial) else { return nil }
        return await Task.detached {
            let link = CallSoundLink()
            return link.launch(adb, ["-s", serial, "shell", "-T", command.run], onRecord: onRecord, onEnd: onEnd) ? link : nil
        }.value
    }

    private static func bring(_ command: CallSoundCommand, adb: String, serial: String) async -> Bool {
        guard let jar = Bundle.main.url(forResource: "conduit-call", withExtension: "jar"),
              let bytes = await Task.detached(operation: { try? Data(contentsOf: jar) }).value else { return false }
        let sha256 = SHA256.hash(data: bytes).map { String(format: "%02x", $0) }.joined()
        guard await ProcessRunner.run(adb, ["-s", serial, "push", jar.path, command.file], options: .init(timeout: 10))?.succeeded == true,
              let check = await ProcessRunner.run(adb, ["-s", serial, "shell"] + command.checksum, options: .init(timeout: 10, outputLimit: 4096))
        else { return false }
        return TrueMouseCommand.matches(check.outputString, sha256: sha256)
    }

    private func launch(_ adb: String, _ arguments: [String], onRecord: @escaping @Sendable (CallSoundReader.Record) -> Void,
                        onEnd: @escaping @Sendable () -> Void) -> Bool {
        let writing = input.fileHandleForWriting.fileDescriptor
        // A phone that takes nothing must not hold up the sound, and one that has gone must not end this app.
        guard fcntl(writing, F_SETFL, O_NONBLOCK) != -1, fcntl(writing, F_SETNOSIGPIPE, 1) != -1 else { return false }
        process.executableURL = URL(fileURLWithPath: adb)
        process.arguments = arguments
        process.standardInput = input
        process.standardOutput = output
        process.standardError = FileHandle.nullDevice
        let reader = Reader()
        output.fileHandleForReading.readabilityHandler = { [weak self] handle in
            let data = handle.availableData
            if !data.isEmpty, let records = reader.feed(data) { return records.forEach(onRecord) }
            handle.readabilityHandler = nil
            self?.close()
            onEnd()
        }
        do {
            try process.run()
            return true
        } catch {
            output.fileHandleForReading.readabilityHandler = nil
            return false
        }
    }

    /// Called by one thread at a time.
    private final class Reader: @unchecked Sendable {
        private var reader = CallSoundReader()
        func feed(_ data: Data) -> [CallSoundReader.Record]? { reader.feed(data) }
    }

    /// `mayBeLost`: sound, which is worth nothing later. Anything else waits its turn.
    func send(_ record: Data, mayBeLost: Bool = false) {
        lock.lock()
        defer { lock.unlock() }
        guard !isClosed else { return }
        if !rest.isEmpty { rest = write(rest) }
        if rest.isEmpty { rest = write(record) } else if !mayBeLost { rest.append(record) }
    }

    private func write(_ data: Data) -> Data {
        let n = data.withUnsafeBytes { Darwin.write(input.fileHandleForWriting.fileDescriptor, $0.baseAddress, $0.count) }
        return n > 0 ? Data(data.dropFirst(n)) : data
    }

    /// The helper turns the phone's microphone on and leaves when its input ends. An adb that hangs is ended.
    func close() {
        lock.lock()
        defer { lock.unlock() }
        guard !isClosed else { return }
        isClosed = true
        rest = Data()
        try? input.fileHandleForWriting.close()
        let process = process
        DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + 3) { if process.isRunning { process.terminate() } }
    }

    var hasLeft: Bool { !process.isRunning }
}

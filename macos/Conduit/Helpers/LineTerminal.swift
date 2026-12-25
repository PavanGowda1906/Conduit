import Darwin
import Foundation

/// A pseudo terminal for what a child prints. To a pipe a C program writes only once 4 KiB are full, which
/// takes scrcpy's frame count minutes; to a terminal it writes every line. It never becomes the controlling
/// terminal of anything, so it sends no signals.
public final class LineTerminal: @unchecked Sendable {
    /// For `Process.standardOutput`.
    public let childEnd: FileHandle
    private let ours: Int32
    private var isRead = false

    public init?() {
        let ours = posix_openpt(O_RDWR | O_NOCTTY)
        guard ours >= 0 else { return nil }
        var name = [CChar](repeating: 0, count: 128)
        guard fcntl(ours, F_SETFD, FD_CLOEXEC) == 0, grantpt(ours) == 0, unlockpt(ours) == 0,
              ptsname_r(ours, &name, name.count) == 0 else {
            close(ours)
            return nil
        }
        let child = open(name, O_RDWR | O_NOCTTY | O_CLOEXEC)
        guard child >= 0 else {
            close(ours)
            return nil
        }
        // As written: no CR before LF, no echo.
        var mode = termios()
        if tcgetattr(child, &mode) == 0 {
            cfmakeraw(&mode)
            tcsetattr(child, TCSANOW, &mode)
        }
        self.ours = ours
        childEnd = FileHandle(fileDescriptor: child, closeOnDealloc: true)
    }

    deinit {
        // `read` hands the descriptor to its source, which closes it.
        if !isRead { close(ours) }
    }

    /// Once, before the child starts. Both closures run on a background queue; `atEnd` after the last chunk,
    /// when no process has the child's end open any more. Goes on until then, whether or not this object is kept.
    public func read(_ onChunk: @escaping @Sendable (Data) -> Void, atEnd: @escaping @Sendable () -> Void = {}) {
        guard !isRead else { return }
        isRead = true
        let fd = ours
        let source = DispatchSource.makeReadSource(fileDescriptor: fd, queue: .global(qos: .utility))
        // The handler holds the source, which would stop without a word otherwise; `cancel` lets go of both.
        source.setEventHandler {
            var buffer = [UInt8](repeating: 0, count: 4096)
            let n = Darwin.read(fd, &buffer, buffer.count)
            if n > 0 {
                onChunk(Data(buffer[0..<n]))
            } else if n == 0 || (errno != EINTR && errno != EAGAIN) {
                source.cancel()
            }
        }
        source.setCancelHandler {
            close(fd)
            atEnd()
        }
        source.resume()
    }

    /// The child has its own copy now, or was never started: ours would keep the end from coming.
    public func childStarted() { try? childEnd.close() }
}

import conduit_ffiFFI
import Foundation

// UniFFI's generated `async` calls do not hear about a cancelled Swift task: they wait until the
// file is through. These two drive the same Rust calls themselves and cancel the Rust future, so
// the core stops in the middle of a file and removes the part it had written (its own rule: a
// dropped transfer leaves nothing behind).

extension ConduitClient {
    /// `vfsDownloadFile`, but a cancelled task stops it: throws `CancellationError`.
    func downloadFile(_ remote: String, to local: String) async throws {
        _ = try await FfiTransfer.run(
            start: { handle, status in
                let remote = FfiTransfer.lower(remote, status)
                let local = FfiTransfer.lower(local, status)
                return uniffi_conduit_ffi_fn_method_conduitclient_vfs_download_file(handle, remote, local)
            },
            client: self,
            poll: ffi_conduit_ffi_rust_future_poll_u64,
            cancel: ffi_conduit_ffi_rust_future_cancel_u64,
            complete: ffi_conduit_ffi_rust_future_complete_u64,
            free: ffi_conduit_ffi_rust_future_free_u64
        )
    }

    /// `vfsUploadFile`, but a cancelled task stops it: throws `CancellationError`.
    func uploadFile(_ local: String, to remote: String, overwrite: Bool) async throws {
        let buffer = try await FfiTransfer.run(
            start: { handle, status in
                let local = FfiTransfer.lower(local, status)
                let remote = FfiTransfer.lower(remote, status)
                return uniffi_conduit_ffi_fn_method_conduitclient_vfs_upload_file(handle, local, remote, overwrite ? 1 : 0)
            },
            client: self,
            poll: ffi_conduit_ffi_rust_future_poll_rust_buffer,
            cancel: ffi_conduit_ffi_rust_future_cancel_rust_buffer,
            complete: ffi_conduit_ffi_rust_future_complete_rust_buffer,
            free: ffi_conduit_ffi_rust_future_free_rust_buffer
        )
        // The new file's details; reading them also gives the buffer back.
        _ = try FfiConverterTypeFileItem_lift(buffer)
    }
}

private enum FfiTransfer {
    /// `RustFuturePoll::Ready`.
    private static let ready: Int8 = 0
    /// `RustCallStatus` codes.
    private static let success: Int8 = 0, error: Int8 = 1, cancelled: Int8 = 3

    /// The future's handle for as long as it may be cancelled. The lock keeps `cancel` (any
    /// thread) from touching a future that was just freed.
    private final class Handle: @unchecked Sendable {
        private let lock = NSLock()
        private var live: UInt64?
        private var isCancelled = false
        private let cancelFuture: @Sendable (UInt64) -> Void

        init(_ cancelFuture: @escaping @Sendable (UInt64) -> Void) { self.cancelFuture = cancelFuture }

        func begin(_ future: UInt64) {
            lock.withLock {
                live = future
                if isCancelled { cancelFuture(future) }
            }
        }

        func cancel() {
            lock.withLock {
                isCancelled = true
                if let live { cancelFuture(live) }
            }
        }

        func end() { lock.withLock { live = nil } }
    }

    private final class Waiter {
        let continuation: CheckedContinuation<Int8, Never>
        init(_ continuation: CheckedContinuation<Int8, Never>) { self.continuation = continuation }
    }

    /// Rust calls this exactly once for every poll.
    private static let wake: UniffiRustFutureContinuationCallback = { data, result in
        guard let pointer = UnsafeRawPointer(bitPattern: UInt(data)) else { return }
        Unmanaged<Waiter>.fromOpaque(pointer).takeRetainedValue().continuation.resume(returning: result)
    }

    static func run<Value>(
        start: (UInt64, UnsafeMutablePointer<RustCallStatus>) -> UInt64,
        client: ConduitClient,
        poll: @Sendable (UInt64, @escaping UniffiRustFutureContinuationCallback, UInt64) -> Void,
        cancel: @escaping @Sendable (UInt64) -> Void,
        complete: (UInt64, UnsafeMutablePointer<RustCallStatus>) -> Value,
        free: (UInt64) -> Void
    ) async throws -> Value {
        try Task.checkCancellation()
        var status = RustCallStatus(code: success, errorBuf: RustBuffer(capacity: 0, len: 0, data: nil))
        let future = start(client.uniffiCloneHandle(), &status)
        let handle = Handle(cancel)
        handle.begin(future)
        defer {
            handle.end()
            free(future)
        }
        await withTaskCancellationHandler {
            var result: Int8
            repeat {
                result = await withCheckedContinuation { continuation in
                    let data = Unmanaged.passRetained(Waiter(continuation)).toOpaque()
                    poll(future, wake, UInt64(UInt(bitPattern: data)))
                }
            } while result != ready
        } onCancel: {
            handle.cancel()
        }
        let value = complete(future, &status)
        switch status.code {
        case success: return value
        case error: throw try FfiConverterTypeConduitError_lift(status.errorBuf)
        case cancelled: throw CancellationError()
        default:
            // A panic in the core; its text is not for the user.
            var ignored = RustCallStatus(code: success, errorBuf: RustBuffer(capacity: 0, len: 0, data: nil))
            ffi_conduit_ffi_rustbuffer_free(status.errorBuf, &ignored)
            throw CocoaError(.fileReadUnknown)
        }
    }

    static func lower(_ text: String, _ status: UnsafeMutablePointer<RustCallStatus>) -> RustBuffer {
        var text = text
        return text.withUTF8 { bytes in
            ffi_conduit_ffi_rustbuffer_from_bytes(ForeignBytes(len: Int32(clamping: bytes.count), data: bytes.baseAddress), status)
        }
    }
}

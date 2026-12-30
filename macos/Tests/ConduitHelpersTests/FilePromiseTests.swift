import AppKit
import ConduitHelpers
import Testing
import UniformTypeIdentifiers

/// macOS asks a dragged file for its name, its queue and its bytes from threads of its own. A method that belongs to
/// the main thread ends the app there (2026-12-30, files dropped on a shelf app).
@Suite struct FilePromiseTests {
    private struct Asked: @unchecked Sendable {
        let promise: NSObject
        let provider: NSFilePromiseProvider
    }

    @MainActor private static func asked(_ write: @escaping @MainActor @Sendable (URL, @escaping FilePromise.Done) -> Void) -> Asked {
        let promise = FilePromise(name: "photo.jpg", write: write)
        return Asked(promise: promise, provider: NSFilePromiseProvider(fileType: UTType.jpeg.identifier, delegate: promise))
    }

    /// As macOS does it: by the method's name, on a thread that isn't the main one.
    private static func offMain<T: Sendable>(_ body: @escaping @Sendable () -> T) async -> T {
        await withCheckedContinuation { go in
            DispatchQueue(label: "com.apple.FileCoordination.test").async {
                #expect(!Thread.isMainThread)
                go.resume(returning: body())
            }
        }
    }

    @Test func theQueueCanBeAskedForFromAnyThread() async {
        let asked = await Self.asked { _, done in done(nil) }
        let isOwnQueue = await Self.offMain {
            let queue = asked.promise.perform(#selector(NSFilePromiseProviderDelegate.operationQueue(for:)), with: asked.provider)
            return (queue?.takeUnretainedValue() as? OperationQueue).map { $0 !== OperationQueue.main } ?? false
        }
        #expect(isOwnQueue)
    }

    @Test func theNameCanBeAskedForFromAnyThread() async {
        let asked = await Self.asked { _, done in done(nil) }
        let name = await Self.offMain {
            asked.promise.perform(#selector(NSFilePromiseProviderDelegate.filePromiseProvider(_:fileNameForType:)),
                                  with: asked.provider, with: UTType.jpeg.identifier)?.takeUnretainedValue() as? String
        }
        #expect(name == "photo.jpg")
    }

    @Test func aDroppedFileIsWrittenAndReported() async {
        let to = URL(fileURLWithPath: "/dev/null/photo.jpg")
        let asked = await Self.asked { url, done in
            MainActor.assertIsolated()
            done(url == to ? CocoaError(.fileWriteUnknown) : nil)
        }
        let error = await withCheckedContinuation { (go: CheckedContinuation<Int?, Never>) in
            DispatchQueue(label: "com.apple.FileCoordination.test").async {
                (asked.promise as? FilePromise)?.filePromiseProvider(asked.provider, writePromiseTo: to) { error in
                    go.resume(returning: (error as? CocoaError)?.errorCode)
                }
            }
        }
        #expect(error == CocoaError.fileWriteUnknown.rawValue)
    }
}

import AppKit

/// One file of a drag out of the app, copied only once it is dropped. macOS asks for the queue and starts the copy on
/// threads of its own (Finder, a shelf app, a mail window), whatever AppKit's header says about the main thread:
/// everything here is `nonisolated`, or Swift ends the app at that moment.
public final class FilePromise: NSObject, NSFilePromiseProviderDelegate, Sendable {
    public typealias Done = @Sendable (Error?) -> Void

    private let name: String
    private let write: @MainActor @Sendable (URL, @escaping Done) -> Void

    /// AppKit writes promises on a queue of ours, never on the main thread.
    private static let queue: OperationQueue = {
        let queue = OperationQueue()
        queue.qualityOfService = .userInitiated
        return queue
    }()

    public init(name: String, write: @escaping @MainActor @Sendable (URL, @escaping Done) -> Void) {
        self.name = name
        self.write = write
    }

    public nonisolated func filePromiseProvider(_ provider: NSFilePromiseProvider, fileNameForType fileType: String) -> String { name }

    public nonisolated func operationQueue(for provider: NSFilePromiseProvider) -> OperationQueue { Self.queue }

    public nonisolated func filePromiseProvider(_ provider: NSFilePromiseProvider, writePromiseTo url: URL,
                                                completionHandler: @escaping (Error?) -> Void) {
        let completion = Completion(completionHandler)
        Task { @MainActor [write] in
            write(url) { completion.run($0) }
        }
    }

    private final class Completion: @unchecked Sendable {
        private let handler: (Error?) -> Void
        init(_ handler: @escaping (Error?) -> Void) { self.handler = handler }
        func run(_ error: Error?) { handler(error) }
    }
}

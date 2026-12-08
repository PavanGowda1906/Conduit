/// One ordered hop from a Rust callback thread to the main actor (audit R-03).
///
/// FFI listeners are called on tokio worker threads. Each conforming listener only `yield`s
/// into an `AsyncStream`, which is thread-safe and keeps the order of the calls; a single
/// main-actor task (`consume`) drains it. One `Task { @MainActor in }` per callback gave no
/// documented ordering guarantee, and the `DispatchQueue.main` bridges repeated the same class in
/// every store.
///
/// State and event streams are unbounded: every event matters and they are small. Picture
/// streams use `.bufferingNewest(n)`, so a stalled main thread drops old pictures instead of
/// queueing them.
public final class FfiStream<Event: Sendable>: Sendable {
    public let events: AsyncStream<Event>
    private let continuation: AsyncStream<Event>.Continuation

    public init(bufferingPolicy: AsyncStream<Event>.Continuation.BufferingPolicy = .unbounded) {
        (events, continuation) = AsyncStream.makeStream(of: Event.self, bufferingPolicy: bufferingPolicy)
    }

    /// Thread-safe; called from the FFI callback thread.
    public func yield(_ event: Event) {
        continuation.yield(event)
    }

    /// Ends the stream; the consumer finishes after the events already buffered.
    public func finish() {
        continuation.finish()
    }

    /// Runs `handle` on the main actor for every event, in order, until the stream finishes or
    /// the returned task is cancelled. After cancellation no further event is handled, even one
    /// that was already buffered.
    @MainActor
    public func consume(_ handle: @escaping @MainActor (Event) -> Void) -> Task<Void, Never> {
        let events = self.events
        return Task { @MainActor in
            for await event in events {
                if Task.isCancelled { return }
                handle(event)
            }
        }
    }
}

/// A subscription made of the Rust-side cancel and the main-actor consumer of its stream:
/// `cancel()` stops both, so nothing from an old client lands after it.
@MainActor
public final class FfiSubscription {
    private var cancelSource: (() -> Void)?
    private var consumer: Task<Void, Never>?
    private let finish: () -> Void

    /// `subscribe` registers `stream` as the FFI listener and returns the Rust cancel.
    public init<Event: Sendable>(
        _ stream: FfiStream<Event>,
        subscribe: (FfiStream<Event>) -> (() -> Void),
        handle: @escaping @MainActor (Event) -> Void
    ) {
        finish = stream.finish
        consumer = stream.consume(handle)
        cancelSource = subscribe(stream)
    }

    public func cancel() {
        cancelSource?()
        cancelSource = nil
        consumer?.cancel()
        consumer = nil
        finish()
    }
}

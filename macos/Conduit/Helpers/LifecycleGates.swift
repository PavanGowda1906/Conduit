import Foundation

// Small, pure pieces of lifecycle bookkeeping shared by the app's controllers, kept here so the
// decisions are unit-tested (audit batch 2: R-01, F-05, F-24, F-25, F-26).

/// One attach/detach pair per store, so a store handed the Rust client can never be left out of
/// the release on Unpair (R-01): both lists come from the same registration.
@MainActor
public final class ClientAttachments<Client: AnyObject> {
    private var entries: [(attach: (Client) -> Void, detach: () -> Void)] = []

    public init() {}

    public var count: Int { entries.count }

    public func register(attach: @escaping (Client) -> Void, detach: @escaping () -> Void) {
        entries.append((attach, detach))
    }

    public func attachAll(_ client: Client) {
        for entry in entries { entry.attach(client) }
    }

    public func detachAll() {
        for entry in entries { entry.detach() }
    }
}

/// Holds one +1 reference on an object handed to a C callback as its context pointer, and
/// releases it exactly once (F-05). The object therefore outlives every callback that can still
/// arrive, and teardown never depends on which thread drops the last Swift reference.
public struct RetainedCallbackContext<Object: AnyObject> {
    private var retained: Unmanaged<Object>?

    public init() {}

    public var isHeld: Bool { retained != nil }

    /// Retains `object` (once; later calls reuse the same retain) and returns the context pointer.
    public mutating func retain(_ object: Object) -> UnsafeMutableRawPointer {
        if let retained { return retained.toOpaque() }
        let r = Unmanaged.passRetained(object)
        retained = r
        return r.toOpaque()
    }

    /// The current context pointer without retaining again, or nil once released.
    public var pointer: UnsafeMutableRawPointer? { retained?.toOpaque() }

    /// Balances `retain`. Idempotent.
    public mutating func release() {
        retained?.release()
        retained = nil
    }
}

/// Generation token for stream starts (F-24). Every `begin()` invalidates replies to earlier
/// starts, and `end()` invalidates the outstanding one, so a late failure from an older start
/// can never reset a newer stream.
public struct StreamStartGate: Sendable, Equatable {
    public private(set) var generation: UInt64 = 0
    /// The start whose reply is still awaited.
    public private(set) var pending: UInt64?

    public init() {}

    public mutating func begin() -> UInt64 {
        generation &+= 1
        pending = generation
        return generation
    }

    /// Stop / local end: the awaited reply (if any) no longer belongs to a wanted stream.
    public mutating func end() {
        pending = nil
    }

    /// A start reply arrived. True when it is the awaited one (consumed); false when it is stale.
    public mutating func settle(_ token: UInt64) -> Bool {
        guard pending == token else { return false }
        pending = nil
        return true
    }

    public func isCurrent(_ token: UInt64) -> Bool { pending == token }
}

/// What to do with a phone stream that the Mac did not (or no longer) want (F-24).
public enum UnwantedStreamPolicy {
    public enum Action: Sendable, Equatable { case ignore, stop }

    /// - Parameters:
    ///   - kind: the stream kind the phone reports as running (or just started).
    ///   - phaseIsStopped: the phone already reports it stopped: never answer with another stop.
    ///   - controllerIdle: the Mac shows no stream at all.
    ///   - currentKind: the stream the Mac wants now, if any. A stop is per kind on the wire, so a
    ///     stale stream of the same kind as the wanted one is left alone (the new start replaces it).
    public static func action<Kind: Equatable>(
        kind: Kind,
        phaseIsStopped: Bool,
        controllerIdle: Bool,
        currentKind: Kind?
    ) -> Action {
        if phaseIsStopped { return .ignore }
        if controllerIdle { return .stop }
        return currentKind == kind ? .ignore : .stop
    }
}

/// The one toast a controller currently shows (F-26). A toast that was replaced or closed is an
/// orphan: its dismiss must still hide it, but it must not clear the newer toast.
@MainActor
public struct ToastSlot<Toast: AnyObject> {
    public private(set) var current: Toast?

    public init() {}

    /// Installs `toast`; returns the one it replaces, which the caller hides.
    public mutating func install(_ toast: Toast) -> Toast? {
        let old = current
        current = toast
        return old === toast ? nil : old
    }

    public func isCurrent(_ toast: Toast) -> Bool { current === toast }

    /// `toast` was dismissed. Clears the slot only when it is the current toast. The caller hides
    /// `toast` in either case. Returns whether it was current.
    @discardableResult
    public mutating func release(_ toast: Toast) -> Bool {
        guard current === toast else { return false }
        current = nil
        return true
    }

    /// Removes and returns the current toast.
    public mutating func take() -> Toast? {
        defer { current = nil }
        return current
    }
}

/// Claims a controller's single "busy" slot for an operation (F-25): only when nothing else runs,
/// so a teardown that claims it blocks a reconnect for its whole duration.
public enum BusyClaim {
    /// Sets `busy` to `op` and returns true when it was free; otherwise leaves it and returns false.
    public static func claim<Op: Equatable>(_ busy: inout Op?, as op: Op) -> Bool {
        guard busy == nil else { return false }
        busy = op
        return true
    }
}

/// QR pairing rules on the Mac (F-01).
public enum QrPairingPolicy {
    /// Only a Mac that is already paired asks before showing a new code; a first pairing adds no click.
    public static func needsReplaceConfirmation(isPaired: Bool) -> Bool { isPaired }

    /// A pairing result may be stored only while its attempt is still the current one and the
    /// user has not cancelled. Passing this check is the commit point.
    public static func mayStore(resultGeneration: UInt64, currentGeneration: UInt64, cancelledByUser: Bool) -> Bool {
        resultGeneration == currentGeneration && !cancelledByUser
    }
}

/// What the app does around a Mac sleep (R-06). The transport's own ping timer may not advance
/// while the Mac sleeps, so nothing would notice a socket the phone dropped meanwhile.
public enum SleepWakePolicy {
    public enum Event: Sendable { case willSleep, didWake }

    public enum Action: Equatable, Sendable {
        /// End PC Mode while the phone is still reachable, so its display and settings are
        /// restored now instead of failing after the wake.
        case stopPcMode
        /// Ask the tunnel to prove its session with a short deadline (and retry a reconnect now).
        case probeTunnel
        /// Look for the phone again: the Mac may have woken on another network.
        case refreshDiscovery
    }

    public static func actions(for event: Event, pcModeActive: Bool) -> [Action] {
        switch event {
        case .willSleep: return pcModeActive ? [.stopPcMode] : []
        case .didWake: return [.probeTunnel, .refreshDiscovery]
        }
    }
}

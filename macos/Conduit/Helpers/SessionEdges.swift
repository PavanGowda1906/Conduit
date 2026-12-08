/// Typed session edges from the stream of session snapshots (audit R-02 / R-04).
///
/// `TunnelModel` feeds every snapshot's level (`active`), session number (`epoch`) and whether
/// the phone's `sys.hello` is in (`peerKnown`). The tracker answers with what actually happened,
/// so no store has to keep its own `wasActive` / last-epoch bookkeeping.
///
/// A start is keyed on the inactive-to-active change as well as the epoch: epochs restart at 0
/// with every new Rust client, so after a re-pair the first session can carry the same number
/// as the old client's. A coalesced `Active(e1)` -> `Active(e2)` (the snapshot in between was
/// never seen) is a replacement.
public struct SessionEdgeTracker: Sendable, Equatable {
    public enum Edge: Sendable, Equatable {
        /// A session went live after none was (connect, reconnect).
        case started(epoch: UInt64)
        /// A new session replaced the live one without leaving `Active` (Auto mode moved a
        /// Wi-Fi session onto USB): the phone dropped what it kept for the old one.
        case replaced(epoch: UInt64)
        /// The live session is gone.
        case ended
        /// The phone's `sys.hello` (model, API level) is known, once per connected period. It
        /// usually arrives one snapshot after `started`.
        case peerIdentified
    }

    /// The live session's number; nil while not connected.
    public private(set) var activeEpoch: UInt64?
    private var peerSeen = false

    public init() {}

    public var isActive: Bool { activeEpoch != nil }

    /// Records one snapshot and returns its edges, in the order they should be handled.
    public mutating func observe(active: Bool, epoch: UInt64, peerKnown: Bool) -> [Edge] {
        guard active else {
            guard activeEpoch != nil else { return [] }
            activeEpoch = nil
            peerSeen = false
            return [.ended]
        }
        var edges: [Edge] = []
        switch activeEpoch {
        case nil:
            activeEpoch = epoch
            peerSeen = false
            edges.append(.started(epoch: epoch))
        case let current? where current != epoch:
            activeEpoch = epoch
            edges.append(.replaced(epoch: epoch))
        default:
            break
        }
        if peerKnown && !peerSeen {
            peerSeen = true
            edges.append(.peerIdentified)
        }
        return edges
    }
}

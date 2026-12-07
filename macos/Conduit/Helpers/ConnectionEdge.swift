/// Turns the untyped "tunnel model changed" callback into real connection edges.
///
/// `TunnelModel.onChange` also fires for UI-only changes (latency figure, error text), so stores
/// that act on "became connected" must look for the edge, not the level (audit R-04).
public struct ConnectionEdge: Sendable, Equatable {
    public enum Transition: Sendable, Equatable { case started, ended }

    public private(set) var isActive: Bool

    public init(isActive: Bool = false) { self.isActive = isActive }

    /// Records the new level and returns the transition it caused, or nil when nothing changed.
    public mutating func update(active: Bool) -> Transition? {
        guard active != isActive else { return nil }
        isActive = active
        return active ? .started : .ended
    }
}

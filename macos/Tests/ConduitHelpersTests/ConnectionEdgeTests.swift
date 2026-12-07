import Testing
@testable import ConduitHelpers

@Suite struct ConnectionEdgeTests {
    @Test func reportsOnlyRealTransitions() {
        var edge = ConnectionEdge()
        #expect(edge.update(active: false) == nil)
        #expect(edge.update(active: true) == .started)
        // Latency or error-text changes re-fire onChange with the same level: no edge.
        #expect(edge.update(active: true) == nil)
        #expect(edge.update(active: true) == nil)
        #expect(edge.update(active: false) == .ended)
        #expect(edge.update(active: false) == nil)
        #expect(edge.update(active: true) == .started)
        #expect(edge.isActive)
    }
}

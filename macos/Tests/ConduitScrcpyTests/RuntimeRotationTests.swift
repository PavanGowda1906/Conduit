import Testing
@testable import ConduitScrcpy

/// F-35 (sender): fewest quarter steps, never a no-op signal.
@Suite struct RuntimeRotationTests {
    @Test func turnsReduceToTheFewestSpacedSteps() {
        #expect(RuntimeRotationPlan.plan(clockwise: 0) == nil)
        #expect(RuntimeRotationPlan.plan(clockwise: 4) == nil)
        #expect(RuntimeRotationPlan.plan(clockwise: 1) == .init(direction: .clockwise, count: 1))
        #expect(RuntimeRotationPlan.plan(clockwise: 2) == .init(direction: .clockwise, count: 2))
        #expect(RuntimeRotationPlan.plan(clockwise: -2) == .init(direction: .clockwise, count: 2))
        #expect(RuntimeRotationPlan.plan(clockwise: 3) == .init(direction: .counterClockwise, count: 1))
        #expect(RuntimeRotationPlan.plan(clockwise: -1) == .init(direction: .counterClockwise, count: 1))
        #expect(RuntimeRotationPlan.spacing >= .milliseconds(100))
    }
}

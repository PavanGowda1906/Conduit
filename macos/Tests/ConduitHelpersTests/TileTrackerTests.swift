import ConduitHelpers
import Foundation
import Testing

@Suite struct TileTrackerTests {
    private let t0 = Date(timeIntervalSinceReferenceDate: 1_000)

    private func r(_ left: Int, _ top: Int, _ right: Int, _ bottom: Int) -> PixelRect {
        PixelRect(left: left, top: top, right: right, bottom: bottom)!
    }

    private func task(_ id: Int, _ bounds: PixelRect) -> PhoneTask {
        PhoneTask(taskId: id, rootTaskId: id, displayId: 91, component: "com.example.app\(id)/.Main",
                  bounds: bounds, isVisible: true, zOrder: 0, windowingMode: .freeform)
    }

    private var before: PixelRect { r(307, 90, 1587, 1173) }
    private var target: PixelRect { r(0, 0, 1276, 1504) }

    @Test func appliedResizeSettlesWithoutActions() {
        var tracker = TileTracker()
        tracker.recordSent(taskId: 7, target: target, before: before, sentAt: t0)
        #expect(tracker.evaluate(polled: [task(7, target)], pollStartedAt: t0.addingTimeInterval(0.2)).isEmpty)
        #expect(tracker.state(of: 7) == .settled(baseline: target))
        // Android rounding a few px off the target is still "applied".
        var off = TileTracker()
        off.recordSent(taskId: 7, target: target, before: before, sentAt: t0)
        let nudged = r(0, 0, 1280, 1500)
        #expect(off.evaluate(polled: [task(7, nudged)], pollStartedAt: t0.addingTimeInterval(0.2)).isEmpty)
        #expect(off.state(of: 7) == .settled(baseline: nudged))
    }

    @Test func pollsStartedBeforeTheBatchCompletedAreIgnored() {
        var tracker = TileTracker()
        tracker.recordSent(taskId: 7, target: target, before: before, sentAt: t0)
        // That poll still saw the old bounds: not an ignored resize.
        #expect(tracker.evaluate(polled: [task(7, before)], pollStartedAt: t0.addingTimeInterval(-0.1)).isEmpty)
        #expect(tracker.state(of: 7) == .awaiting(target: target, before: before, sentAt: t0))
        #expect(tracker.evaluate(polled: [task(7, target)], pollStartedAt: t0.addingTimeInterval(0.3)).isEmpty)
        #expect(tracker.state(of: 7) == .settled(baseline: target))
    }

    @Test func ignoredResizeRetriesOnceThenGivesUp() {
        var tracker = TileTracker()
        tracker.recordSent(taskId: 7, target: target, before: before, sentAt: t0)
        #expect(tracker.evaluate(polled: [task(7, before)], pollStartedAt: t0.addingTimeInterval(0.2)) == [.makeResizeableAndRetry(7)])
        // Until the resend is recorded, further polls change nothing.
        #expect(tracker.evaluate(polled: [task(7, before)], pollStartedAt: t0.addingTimeInterval(1.2)).isEmpty)
        #expect(tracker.state(of: 7) == .retryPending(target: target))
        let t1 = t0.addingTimeInterval(1.5)
        tracker.recordSent(taskId: 7, target: target, before: before, sentAt: t1)
        #expect(tracker.evaluate(polled: [task(7, before)], pollStartedAt: t1.addingTimeInterval(0.2)) == [.giveUp(7)])
        #expect(tracker.givenUp == [7])
        #expect(tracker.state(of: 7) == nil)
        #expect(tracker.evaluate(polled: [task(7, before)], pollStartedAt: t1.addingTimeInterval(1.2)).isEmpty)
        // The retry history survives Floating / a new layout: a later ignore gives up at once.
        tracker.forgetAll()
        let t2 = t1.addingTimeInterval(5)
        tracker.recordSent(taskId: 7, target: target, before: before, sentAt: t2)
        #expect(tracker.evaluate(polled: [task(7, before)], pollStartedAt: t2.addingTimeInterval(0.2)) == [.giveUp(7)])
    }

    @Test func retrySucceedingSettles() {
        var tracker = TileTracker()
        tracker.recordSent(taskId: 7, target: target, before: before, sentAt: t0)
        #expect(tracker.evaluate(polled: [task(7, before)], pollStartedAt: t0.addingTimeInterval(0.2)) == [.makeResizeableAndRetry(7)])
        let t1 = t0.addingTimeInterval(1)
        tracker.recordSent(taskId: 7, target: target, before: before, sentAt: t1)
        #expect(tracker.evaluate(polled: [task(7, target)], pollStartedAt: t1.addingTimeInterval(0.2)).isEmpty)
        #expect(tracker.state(of: 7) == .settled(baseline: target))
        #expect(tracker.givenUp.isEmpty)
    }

    @Test func appEnforcedMinimumSizeIsNotADrag() {
        var tracker = TileTracker()
        tracker.recordSent(taskId: 7, target: target, before: before, sentAt: t0)
        // The app kept a 1600 px minimum width.
        let adjusted = r(0, 0, 1600, 1504)
        #expect(tracker.evaluate(polled: [task(7, adjusted)], pollStartedAt: t0.addingTimeInterval(0.2)).isEmpty)
        #expect(tracker.state(of: 7) == .settled(baseline: adjusted))
        #expect(tracker.evaluate(polled: [task(7, adjusted)], pollStartedAt: t0.addingTimeInterval(1.2)).isEmpty)
    }

    @Test func dragAfterSettlingSwitchesToFloating() {
        var tracker = TileTracker()
        tracker.recordSent(taskId: 7, target: target, before: before, sentAt: t0)
        tracker.recordSent(taskId: 8, target: r(1285, 0, 2560, 1504), before: before, sentAt: t0)
        _ = tracker.evaluate(polled: [task(7, target), task(8, r(1285, 0, 2560, 1504))], pollStartedAt: t0.addingTimeInterval(0.2))
        // 8 px is within the threshold.
        let small = r(8, 8, 1284, 1512)
        #expect(tracker.evaluate(polled: [task(7, small), task(8, r(1285, 0, 2560, 1504))], pollStartedAt: t0.addingTimeInterval(1.2)).isEmpty)
        // 9 px on one edge is a drag.
        let dragged = r(9, 0, 1285, 1504)
        #expect(tracker.evaluate(polled: [task(7, dragged), task(8, r(1285, 0, 2560, 1504))], pollStartedAt: t0.addingTimeInterval(2.2))
            == [.userMovedWindow(7)])
        #expect(tracker.state(of: 7) == nil)
        #expect(tracker.state(of: 8) == .settled(baseline: r(1285, 0, 2560, 1504)))
    }

    @Test func closedWindowsAreDropped() {
        var tracker = TileTracker()
        tracker.recordSent(taskId: 7, target: target, before: before, sentAt: t0)
        #expect(tracker.evaluate(polled: [], pollStartedAt: t0.addingTimeInterval(0.2)).isEmpty)
        #expect(tracker.state(of: 7) == nil)
        #expect(tracker.target(of: 7) == nil)
    }

    @Test func forgetStopsTrackingButUnknownTasksAreIgnored() {
        var tracker = TileTracker()
        tracker.recordSent(taskId: 7, target: target, before: before, sentAt: t0)
        #expect(tracker.target(of: 7) == target)
        tracker.forget(taskId: 7)
        #expect(tracker.evaluate(polled: [task(7, before), task(9, before)], pollStartedAt: t0.addingTimeInterval(0.2)).isEmpty)
        #expect(tracker.state(of: 7) == nil && tracker.state(of: 9) == nil)
    }

    @Test func thresholdIsEightPixelsPerEdge() {
        #expect(TileTracker.dragThreshold == 8)
        #expect(TileTracker.isWithin(r(0, 0, 100, 100), r(8, 8, 108, 108)))
        #expect(!TileTracker.isWithin(r(0, 0, 100, 100), r(0, 0, 100, 109)))
    }

    /// R-38: a focus between a tile resize and the next poll raises at the tile target, not at
    /// the stale polled bounds; untracked windows keep their own bounds.
    @Test func raisingUsesThePendingTileTarget() {
        var tracker = TileTracker()
        let stale = task(7, before)
        #expect(tracker.raising(stale) == stale)
        tracker.recordSent(taskId: 7, target: target, before: before, sentAt: t0)
        let raised = tracker.raising(stale)
        #expect(raised.bounds == target)
        #expect(raised.taskId == 7 && raised.component == stale.component)
        #expect(tracker.raising(task(8, before)).bounds == before)
    }
}

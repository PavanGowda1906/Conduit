import Testing
@testable import ConduitHelpers

private extension PhoneInputQueue {
    /// The next item, which must be a pointer step.
    mutating func nextStep() -> Step? {
        guard case .touch(let s)? = next() else { return nil }
        return s
    }
}

/// Live pointer input for the wireless mirror: the ordered send queue and the trackpad mapper.
struct LiveTouchTests {
    @Test func stepsComeOutInOrderAndMovesMergeWhileOneIsInFlight() {
        var b = PhoneInputQueue()
        b.down(x: 0.5, y: 0.5, at: 10.000)
        b.move(x: 0.5, y: 0.45, at: 10.016)
        b.move(x: 0.5, y: 0.40, at: 10.032)
        b.up(x: 0.5, y: 0.38, at: 10.040)
        #expect(b.nextStep() == .init(action: .down, points: [.init(x: 0.5, y: 0.5, dtMs: 0)]))
        let move = b.nextStep()
        #expect(move?.action == .move)
        #expect(move?.points.map(\.dtMs) == [16, 16])
        #expect(move?.points.last?.y == 0.40)
        #expect(b.nextStep() == .init(action: .up, points: [.init(x: 0.5, y: 0.38, dtMs: 8)]))
        #expect(b.nextStep() == nil)
        #expect(!b.isDown)
    }

    @Test func movesAfterTheSentBatchStartANewOne() {
        var b = PhoneInputQueue()
        b.down(x: 0.1, y: 0.1, at: 0)
        b.move(x: 0.2, y: 0.2, at: 0.010)
        _ = b.nextStep()
        _ = b.nextStep() // the first move batch is in flight
        b.move(x: 0.3, y: 0.3, at: 0.020)
        b.move(x: 0.4, y: 0.4, at: 0.030)
        #expect(b.nextStep()?.points.map(\.x) == [0.3, 0.4])
    }

    @Test func aLongMoveIsThinnedKeepingTheNewestPointAndTheTime() {
        var b = PhoneInputQueue()
        b.down(x: 0, y: 0, at: 0)
        for i in 1...40 { b.move(x: Double(i) / 100, y: 0, at: Double(i) * 0.004) }
        _ = b.nextStep()
        let move = b.nextStep()!
        #expect(move.points.count <= PhoneInputQueue.maxPoints)
        #expect(move.points.last?.x == 0.40)
        // No time is lost: the steps still add up to the 160 ms from the down to the last move.
        #expect(move.points.reduce(0) { $0 + Int($1.dtMs) } == 160)
    }

    @Test func movesAndUpsWithoutADownAreIgnoredAndCoordinatesAreClamped() {
        var b = PhoneInputQueue()
        b.move(x: 0.5, y: 0.5, at: 0)
        b.up(x: 0.5, y: 0.5, at: 0)
        #expect(b.isEmpty)
        b.down(x: -0.2, y: 1.7, at: 0)
        #expect(b.nextStep()?.points.first == .init(x: 0, y: 1, dtMs: 0))
        b.move(x: .nan, y: 0.5, at: 0)
        #expect(b.nextStep()?.points.first?.x == 0)
    }

    @Test func aSecondDownCancelsTheFirstAndCancelLiftsOnce() {
        var b = PhoneInputQueue()
        b.down(x: 0.1, y: 0.1, at: 0)
        b.down(x: 0.2, y: 0.2, at: 1)
        #expect(b.nextStep()?.action == .down)
        #expect(b.nextStep() == .init(action: .cancel, points: []))
        #expect(b.nextStep()?.action == .down)
        b.cancel()
        b.cancel()
        #expect(b.nextStep() == .init(action: .cancel, points: []))
        #expect(b.nextStep() == nil)
    }

    @Test func longPausesAreCappedAtTheProtocolLimit() {
        var b = PhoneInputQueue()
        b.down(x: 0, y: 0, at: 0)
        b.move(x: 1, y: 1, at: 60)
        _ = b.nextStep()
        #expect(b.nextStep()?.points.first?.dtMs == 10_000)
    }

    @Test func aRestingTrackpadTouchNeverBecomesATap() {
        var m = ScrollDragMapper()
        #expect(m.began(x: 0.5, y: 0.5).isEmpty)
        #expect(m.changed(dx: 0, dy: 0.005).isEmpty)
        #expect(m.changed(dx: 0, dy: 0.005).isEmpty)
        #expect(m.ended().isEmpty)
        #expect(!m.isDragging)
    }

    @Test func aScrollBecomesADragFromWhereItStarted() {
        var m = ScrollDragMapper()
        _ = m.began(x: 0.5, y: 0.5)
        #expect(m.changed(dx: 0, dy: 0.02) == [.down(0.5, 0.5), .move(0.5, 0.52)])
        #expect(m.changed(dx: 0.01, dy: 0.03) == [.move(0.51, 0.55)])
        #expect(m.ended() == [.up(0.51, 0.55)])
        #expect(m.ended().isEmpty)
    }

    @Test func aScrollStartsAwayFromTheEdgesAndRestartsBeforeLeavingTheScreen() {
        var m = ScrollDragMapper()
        // Pointer on the bottom edge, where a swipe up is Home: the finger starts inset.
        _ = m.began(x: 0.0, y: 1.0)
        let first = m.changed(dx: 0, dy: -0.05)
        #expect(first.first == .down(0.12, 0.88))
        var out: [ScrollDragMapper.Output] = []
        for _ in 0..<30 {
            out = m.changed(dx: 0, dy: -0.05)
            if out.count > 1 { break }
        }
        #expect(out.count == 3)
        if case .up = out[0] {} else { Issue.record("lift first") }
        #expect(out[1] == .down(0.12, 0.88))
    }

    @Test func aNewGestureLiftsAnUnfinishedOne() {
        var m = ScrollDragMapper()
        _ = m.began(x: 0.5, y: 0.5)
        _ = m.changed(dx: 0, dy: 0.1)
        #expect(m.began(x: 0.3, y: 0.3) == [.up(0.5, 0.6)])
        #expect(!m.isDragging)
    }

    @Test func dragsOutsideThePictureClampToItsEdge() {
        // A 1000x2000 portrait picture in a 1000x1000 view: 500 wide, centred at x 250...750.
        let g = VideoGeometry(videoWidth: 1000, videoHeight: 2000, rotation: 0)
        #expect(g.normalizedPoint(x: 100, y: 500, boundsWidth: 1000, boundsHeight: 1000) == nil)
        let p = g.clampedNormalizedPoint(x: 100, y: 500, boundsWidth: 1000, boundsHeight: 1000)
        #expect(p?.x == 0 && p?.y == 0.5)
        let q = g.clampedNormalizedPoint(x: 900, y: -50, boundsWidth: 1000, boundsHeight: 1000)
        #expect(q?.x == 1 && q?.y == 0)
        #expect(g.clampedNormalizedPoint(x: 1, y: 1, boundsWidth: 0, boundsHeight: 0) == nil)
    }

    @Test func scrollDeltasFollowThePictureSizeAndRotation() {
        let upright = VideoGeometry(videoWidth: 1000, videoHeight: 2000, rotation: 0)
        let d = upright.normalizedDelta(dx: 50, dy: 100, boundsWidth: 1000, boundsHeight: 1000)
        #expect(d?.dx == 0.1 && d?.dy == 0.1)
        // Shown turned a quarter clockwise: moving right on the Mac is moving up the phone.
        let turned = VideoGeometry(videoWidth: 1000, videoHeight: 2000, rotation: 90)
        let t = turned.normalizedDelta(dx: 100, dy: 0, boundsWidth: 2000, boundsHeight: 1000)
        #expect(t?.dx == 0 && t?.dy == -0.05)
        #expect(upright.normalizedDelta(dx: .nan, dy: 0, boundsWidth: 1000, boundsHeight: 1000) == nil)
    }
}

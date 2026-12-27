import ConduitHelpers
import Testing

@Suite struct TrackpadSwipeTests {
    private func swipe(_ steps: [(Double, Double)]) -> [TrackpadSwipe.Step] {
        var s = TrackpadSwipe()
        s.begin()
        var out = steps.compactMap { s.update(dx: $0.0, dy: $0.1) }
        if let end = s.end(cancelled: false) { out.append(end) }
        return out
    }

    /// The Linux app's case, for the fingers macOS leaves to an app.
    @Test func swipesGoOneWay() {
        let end = TrackpadSwipe.Step.end(done: true)
        #expect(swipe(Array(repeating: (2, -20), count: 20)) == [.go(.up), end], "once, however long")
        #expect(swipe(Array(repeating: (-3, 25), count: 4)) == [.go(.down), end])
        // Sideways it steps on, and back again.
        let there = Array(repeating: (40.0, 3.0), count: 5), back = Array(repeating: (-60.0, 0.0), count: 2)
        #expect(swipe(there + back) == [.go(.right), .go(.right), .go(.left), end])
        #expect(swipe(Array(repeating: (10, 0), count: 3)).isEmpty, "a twitch is nothing")
        #expect(swipe(Array(repeating: (20, 20), count: 9)).isEmpty, "neither way")
        var s = TrackpadSwipe()
        s.begin()
        _ = s.update(dx: 80, dy: 0)
        #expect(s.end(cancelled: true) == .end(done: false))
        #expect(s.end(cancelled: false) == nil)
        #expect(s.update(dx: 500, dy: 0) == nil, "no begin")
        s.begin()
        #expect(s.update(dx: .nan, dy: 0) == nil)
    }

    @Test func theFingersCountNotTheScrollDirectionSetting() {
        // Natural scrolling moves the content with the fingers; the other way moves it against them.
        for (dx, dy, natural) in [(12.0, -7.0, true), (-12.0, 7.0, false)] {
            let went = TrackpadSwipe.fingers(dx: dx, dy: dy, natural: natural)
            #expect(went.0 == 12 && went.1 == -7)
        }
    }

    @Test func whatASwipeOnTheTaskbarDoes() {
        #expect(TaskbarSwipe(.up) == .overview)
        #expect(TaskbarSwipe(.down) == .desktop)
        #expect(TaskbarSwipe(.right) == .switchWindows(forward: true))
        #expect(TaskbarSwipe(.left) == .switchWindows(forward: false))
    }
}

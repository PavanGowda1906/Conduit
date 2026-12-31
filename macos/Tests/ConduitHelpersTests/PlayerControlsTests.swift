import ConduitHelpers
import Foundation
import Testing

private let start = Date(timeIntervalSinceReferenceDate: 800_000_000)

private func state(_ change: (inout PlayerState) -> Void = { _ in }) -> PlayerState {
    var s = PlayerState(package: "app", receivedAt: start)
    s.isAdvancing = true
    s.positionMs = 17_000
    s.durationMs = 261_000
    s.canSeek = true
    change(&s)
    return s
}

private func buttons(_ n: Int) -> [PlayerState.Button] {
    (0..<n).map { .init(id: "b\($0)", label: "B\($0)", icon: UInt32($0)) }
}

@Suite("Player clock")
struct PlayerClockTests {
    @Test func theBarGoesOnByItselfUntilTheTrackIsOver() throws {
        let run = ProgressRun(value: 0.25, perSecond: 0.01, since: start)
        #expect(abs(run.value(at: start.addingTimeInterval(10)) - 0.35) < 1e-9)
        #expect(abs(try #require(run.secondsLeft(at: start.addingTimeInterval(10))) - 65) < 1e-6)
        // Never past the end, and not backwards when the phone's report is a moment ahead.
        #expect(run.value(at: start.addingTimeInterval(1000)) == 1)
        #expect(run.secondsLeft(at: start.addingTimeInterval(1000)) == nil)
        #expect(run.value(at: start.addingTimeInterval(-5)) == 0.25)
        #expect(ProgressRun(value: 0.4).secondsLeft(at: start) == nil)
    }

    @Test func theBarAndTheTimeBesideItAgree() throws {
        let playing = state { $0.positionMs = 60_000; $0.durationMs = 240_000; $0.isAdvancing = true; $0.speed = 1.5 }
        for seconds in [0.0, 1, 17, 90, 500] {
            let date = start.addingTimeInterval(seconds)
            let bar = try #require(playing.progress).value(at: date)
            #expect(abs(bar - Double(playing.position(at: date)) / 240_000) < 0.0001)
        }
        var paused = playing
        paused.isAdvancing = false
        #expect(paused.progress?.perSecond == 0)
    }

    @Test("the position moves on by itself while playing, at the app's speed, up to the end")
    func position() {
        #expect(state().position(at: start) == 17_000)
        #expect(state().position(at: start + 10) == 27_000)
        #expect(state { $0.speed = 1.5 }.position(at: start + 10) == 32_000)
        #expect(state { $0.isAdvancing = false }.position(at: start + 10) == 17_000)
        #expect(state().position(at: start + 9_999) == 261_000)
        // The Mac's clock was set back.
        #expect(state().position(at: start - 60) == 17_000)
    }

    @Test("a live stream has a position but no length")
    func live() {
        let live = state { $0.durationMs = -1 }
        #expect(live.position(at: start + 3_600) == 3_617_000)
        #expect(live.progress == nil)
        #expect(state { $0.durationMs = 0 }.progress == nil)
        #expect(state { $0.positionMs = 130_500 }.progress?.value(at: start) == 0.5)
    }

    @Test("times read as people write them", arguments: [
        (0, "0:00"), (999, "0:00"), (17_963, "0:17"), (261_000, "4:21"), (3_599_999, "59:59"), (3_723_000, "1:02:03"), (-5, "0:00"),
    ] as [(Int64, String)])
    func text(ms: Int64, expected: String) {
        #expect(PlayerTime.text(ms) == expected)
    }

    @Test("the time text is woken once per second and not at all while nothing moves")
    func wakes() throws {
        var date = start, seen: [String] = []
        let s = state { $0.positionMs = 17_400; $0.speed = 1.5 }
        for _ in 0..<5 {
            date = try #require(s.nextSecond(after: date))
            seen.append(PlayerTime.text(s.position(at: date)))
        }
        #expect(seen == ["0:18", "0:19", "0:20", "0:21", "0:22"])
        #expect(state { $0.isAdvancing = false }.nextSecond(after: start) == nil)
        #expect(state().nextSecond(after: start + 9_999) == nil)
    }

    @Test("ten seconds back and forward stay inside the track")
    func skip() {
        #expect(state().skipTarget(by: -10, at: start) == 7_000)
        #expect(state { $0.positionMs = 4_000 }.skipTarget(by: -10, at: start) == 0)
        #expect(state { $0.positionMs = 255_000 }.skipTarget(by: 10, at: start) == 260_000)
        #expect(state { $0.durationMs = -1 }.skipTarget(by: 10, at: start) == 27_000)
    }
}

@Suite("Player clicks shown before the phone answers")
struct PlayerOptimismTests {
    @Test("a click shows at once and stays when the phone agrees")
    func agrees() {
        var o = PlayerOptimism()
        o.receive(state { $0.ratingKind = .heart }, at: start)
        _ = o.expect(.rate(.up), at: start + 1)
        #expect(o.shown?.rating == .up)
        o.receive(state { $0.ratingKind = .heart; $0.rating = .up; $0.receivedAt = start + 1.2 }, at: start + 1.2)
        #expect(o.nextExpiry == nil)
        #expect(o.shown?.rating == .up)
    }

    @Test("an older state that arrives in between does not flicker back")
    func inBetween() {
        var o = PlayerOptimism()
        o.receive(state(), at: start)
        _ = o.expect(.seek(ms: 120_000), at: start + 1)
        #expect(o.shown?.position(at: start + 2) == 121_000)
        // Buffering at the new place's old position.
        o.receive(state { $0.isAdvancing = false; $0.positionMs = 18_000; $0.receivedAt = start + 1.1 }, at: start + 1.1)
        #expect(o.shown?.position(at: start + 1.1) == 120_000)
        o.receive(state { $0.positionMs = 120_050; $0.receivedAt = start + 1.4 }, at: start + 1.4)
        #expect(o.nextExpiry == nil)
        #expect(o.shown?.position(at: start + 1.4) == 120_050)
    }

    @Test("a click the app ignores is taken back after two seconds")
    func expires() throws {
        var o = PlayerOptimism()
        o.receive(state { $0.speed = 1 }, at: start)
        _ = o.expect(.speed(2), at: start)
        let expiry = try #require(o.nextExpiry)
        #expect(expiry == start + PlayerOptimism.patience)
        o.expire(at: start + 1)
        #expect(o.shown?.speed == 2)
        o.expire(at: expiry)
        #expect(o.shown?.speed == 1)
        #expect(o.nextExpiry == nil)
    }

    @Test("a refused click is taken back at once, a newer one of the same kind is not")
    func refused() {
        var o = PlayerOptimism()
        o.receive(state { $0.volume = 3; $0.volumeMax = 15 }, at: start)
        let first = o.expect(.volume(5), at: start)
        let second = o.expect(.volume(9), at: start + 0.1)
        o.refused(first)
        #expect(o.shown?.volume == 9)
        o.refused(second)
        #expect(o.shown?.volume == 3)
    }

    @Test("a new track or another app starts clean")
    func clean() {
        var o = PlayerOptimism()
        o.receive(state(), at: start)
        _ = o.expect(.seek(ms: 200_000), at: start)
        o.trackChanged()
        #expect(o.shown?.position(at: start) == 17_000)
        _ = o.expect(.seek(ms: 200_000), at: start)
        o.receive(state { $0.package = "other"; $0.positionMs = 0 }, at: start)
        #expect(o.shown?.position(at: start) == 0)
        o.receive(nil, at: start)
        #expect(o.shown == nil)
        #expect(o.expect(.rate(.up), at: start) == nil)
    }

    @Test("a new speed counts from the click on")
    func speedKeepsPosition() {
        var o = PlayerOptimism()
        o.receive(state(), at: start)
        _ = o.expect(.speed(2), at: start + 10)
        #expect(o.shown?.position(at: start + 10) == 27_000)
        #expect(o.shown?.position(at: start + 11) == 29_000)
    }
}

@Suite("Player buttons")
struct PlayerSlotsTests {
    @Test("a phone without player controls keeps previous, play and next")
    func older() {
        for tall in [true, false] {
            let slots = PlayerSlots(state: nil, isTall: tall)
            #expect(slots == PlayerSlots(left: nil, right: nil, row: [], menu: []))
        }
    }

    @Test("the tall card puts the app's own two buttons around the big ones, like the phone")
    func tallLikeThePhone() {
        let slots = PlayerSlots(state: state { $0.buttons = buttons(4); $0.canSetSpeed = true }, isTall: true)
        #expect(slots.left == .own(buttons(4)[0]))
        #expect(slots.right == .own(buttons(4)[1]))
        #expect(slots.row == [.back, .forward, .speed, .own(buttons(4)[2]), .own(buttons(4)[3])])
        #expect(slots.menu == [])
    }

    @Test("without own buttons the ten-second skips take their place")
    func tallVideo() {
        let slots = PlayerSlots(state: state { $0.ratingKind = .none }, isTall: true)
        #expect(slots.left == .back)
        #expect(slots.right == .forward)
        #expect(slots.row == [])
        let thumbs = PlayerSlots(state: state { $0.ratingKind = .thumbs }, isTall: true)
        #expect(thumbs.left == .thumbUp)
        #expect(thumbs.right == .thumbDown)
        #expect(thumbs.row == [.back, .forward])
    }

    // YouTube Music has Like and Dislike of its own, takes a rating as well, and reports "disliked" for a song nobody rated.
    @Test("an app with its own buttons gets no second like and dislike", arguments: [PlayerState.RatingKind.thumbs, .heart])
    func ownButtonsReplaceTheRating(kind: PlayerState.RatingKind) {
        let app = state { $0.ratingKind = kind; $0.rating = .down; $0.buttons = buttons(4) }
        #expect(PlayerSlots(state: app, isTall: false).row == [.back, .forward] + buttons(4).map { .own($0) })
        let tall = PlayerSlots(state: app, isTall: true)
        #expect([tall.left, tall.right] == buttons(4).prefix(2).map { .own($0) })
        #expect(tall.row == [.back, .forward] + buttons(4).dropFirst(2).map { .own($0) })
    }

    @Test("one lone button does not leave the big ones off centre")
    func tallHeart() {
        let slots = PlayerSlots(state: state { $0.ratingKind = .heart }, isTall: true)
        #expect(slots.left == .back)
        #expect(slots.right == .forward)
        #expect(slots.row == [.heart])
    }

    @Test("what does not fit in the tall card goes into a menu, nothing is lost")
    func overflow() {
        let full = state { $0.buttons = buttons(6); $0.canSetSpeed = true }
        let slots = PlayerSlots(state: full, isTall: true)
        #expect(slots.row.count + (slots.menu.isEmpty ? 0 : 1) <= PlayerSlots.tallRowCapacity)
        let all = [slots.left, slots.right].compactMap { $0 } + slots.row + slots.menu
        #expect(all.count == 9)
        #expect(Set(all).count == 9)
        #expect(slots.menu.count != 1)
    }

    @Test("the wide card has room for everything in one line")
    func wide() {
        let slots = PlayerSlots(state: state { $0.buttons = buttons(6); $0.canSetSpeed = true }, isTall: false)
        #expect(slots.left == nil)
        #expect(slots.right == nil)
        #expect(slots.menu == [])
        #expect(slots.row == [.back, .forward] + buttons(6).map { .own($0) } + [.speed])
        let rated = PlayerSlots(state: state { $0.ratingKind = .thumbs; $0.canSetSpeed = true }, isTall: false)
        #expect(rated.row == [.back, .forward, .thumbUp, .thumbDown, .speed])
    }

    @Test("a toggled button stays the same button, and no two share an identity")
    func identity() {
        let off = PlayerSlots.Item.own(.init(id: "REPEAT", label: "Repeat off", icon: 1))
        #expect(off.id == PlayerSlots.Item.own(.init(id: "REPEAT", label: "Repeat all", icon: 2)).id)
        // An app may name its button like one of ours.
        let items: [PlayerSlots.Item] = [.back, .forward, .speed, .heart, .thumbUp, .thumbDown, .own(.init(id: "heart", label: "", icon: 0))]
        #expect(Set(items.map(\.id)).count == items.count)
    }

    @Test("a player that cannot seek gets no skips")
    func noSeek() {
        #expect(PlayerSlots(state: state { $0.canSeek = false }, isTall: false).row == [])
    }
}

@Suite("Player speeds")
struct PlayerSpeedTests {
    @Test("the arrow keys go to the next choice, also from a speed between two, and stop at the ends")
    func steps() {
        #expect(PlayerSpeed.next(after: 1, faster: true) == 1.25)
        #expect(PlayerSpeed.next(after: 1, faster: false) == 0.75)
        #expect(PlayerSpeed.next(after: 1.1, faster: true) == 1.25)
        #expect(PlayerSpeed.next(after: 1.1, faster: false) == 1)
        // What the phone reports is rounded to thousandths.
        #expect(PlayerSpeed.next(after: 1.2499, faster: true) == 1.5)
        #expect(PlayerSpeed.next(after: 2, faster: true) == nil)
        #expect(PlayerSpeed.next(after: 3, faster: true) == nil)
        #expect(PlayerSpeed.next(after: 3, faster: false) == 2)
        #expect(PlayerSpeed.next(after: 0.5, faster: false) == nil)
    }

    @Test("the label is short", arguments: [(1.0, "1×"), (1.25, "1.25×"), (0.5, "0.5×"), (1.1, "1.1×"), (2.0, "2×")])
    func label(speed: Double, expected: String) {
        #expect(PlayerSpeed.label(speed) == expected)
    }
}

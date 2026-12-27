import ConduitHelpers
import CoreGraphics
import Testing

private func window(_ id: Int, _ x: Int = 0, _ y: Int = 0, _ width: Int = 100, _ height: Int = 80,
                    visible: Bool = true, zOrder: Int = 1) -> PhoneTask {
    PhoneTask(taskId: id, rootTaskId: id, displayId: 91, component: "com.example.app\(id)/.Main",
              bounds: PixelRect(left: x, top: y, right: x + width, bottom: y + height)!, isVisible: visible, zOrder: zOrder)
}

/// The cards of the Overview and the switcher (Linux: `task_rows`, `is_uncovered`, `step`, `switch_start`).
@Suite struct PcModeWindowCardsTests {
    @Test func cardRowsFitTheSpace() {
        for n in 1...14 {
            let aspects = (0..<n).map { $0 % 3 == 0 ? 0.56 : 1.6 }
            let r = WindowCards.rows(aspects: aspects, width: 1200, height: 600, gap: 24, chrome: 44, maxHeight: 340)
            #expect(r.rows.flatMap { $0 } == Array(0..<n))
            for row in r.rows {
                let width = row.map { r.sizes[$0].width }.reduce(0, +) + 24 * CGFloat(row.count - 1)
                #expect(width <= 1200 + CGFloat(row.count), "\(n) windows: \(width)")
            }
            #expect(r.sizes.allSatisfy { $0.height <= 340 && $0.height >= 48 })
        }
        #expect(WindowCards.rows(aspects: [], width: 800, height: 600, gap: 24, chrome: 44, maxHeight: 340).rows.isEmpty)
        let odd = WindowCards.rows(aspects: [.nan], width: 100, height: 60, gap: 24, chrome: 44, maxHeight: 340)
        #expect(odd.sizes[0].height >= 48)
    }

    @Test func coveredWindowsGetNoPicture() {
        var w = [window(1, 0, 0, 500, 500), window(2, 500, 0, 500, 500), window(3, 300, 0, 500, 500)]
        #expect(WindowCards.isUncovered(w, 0) && WindowCards.isUncovered(w, 1) && !WindowCards.isUncovered(w, 2))
        w[0] = window(1, 0, 0, 500, 500, visible: false)
        w[1] = window(2, 500, 0, 500, 500, visible: false)
        #expect(WindowCards.isUncovered(w, 2) && !WindowCards.isUncovered(w, 0))
        #expect(!WindowCards.isUncovered(w, 9))
        // A sliver of a shadow or border does not count.
        #expect(WindowCards.isUncovered([window(1, 0, 0, 500, 500), window(2, 490, 0, 500, 500)], 1))
    }

    // MARK: Where the phone's picture is in scrcpy's window

    @Test func aBorderlessWindowIsAllPicture() {
        let w = CGRect(x: 10, y: 20, width: 1440, height: 852)
        #expect(WindowCards.pictureFrame(window: w, displayWidth: 2880, displayHeight: 1704, borderless: true) == w)
    }

    @Test func theTitleBarIsLeftOut() {
        // 1200 x 700 of picture under a title bar, whatever its height is on this macOS.
        for bar in [28.0, 32.0] {
            let w = CGRect(x: 100, y: 50, width: 1200, height: 700 + bar)
            let r = WindowCards.pictureFrame(window: w, displayWidth: 2400, displayHeight: 1400, borderless: false)
            #expect(r == CGRect(x: 100, y: 50 + bar, width: 1200, height: 700))
        }
    }

    @Test func blackBordersOfAResizedWindowAreLeftOut() {
        // Much wider than the display: borders left and right, a usual title bar on top.
        let wide = WindowCards.pictureFrame(window: CGRect(x: 0, y: 0, width: 2000, height: 728), displayWidth: 1400,
                                            displayHeight: 700, borderless: false)
        #expect(wide == CGRect(x: 300, y: 28, width: 1400, height: 700))
        let tall = WindowCards.pictureFrame(window: CGRect(x: 0, y: 0, width: 700, height: 1028), displayWidth: 1400,
                                            displayHeight: 700, borderless: false)
        #expect(tall == CGRect(x: 0, y: 353, width: 700, height: 350))
        #expect(WindowCards.pictureFrame(window: .zero, displayWidth: 1400, displayHeight: 700, borderless: false) == nil)
        #expect(WindowCards.pictureFrame(window: wide!, displayWidth: 0, displayHeight: 700, borderless: false) == nil)
    }

    @Test func aWindowIsCutOutOfThePicture() {
        // The picture is half the display's size.
        let cut = WindowCards.cut(PixelRect(left: 200, top: 100, right: 1000, bottom: 700)!, displayWidth: 2000, displayHeight: 1000,
                                  pictureWidth: 1000, pictureHeight: 500)
        #expect(cut == CGRect(x: 100, y: 50, width: 400, height: 300))
        // Partly off the display: only what is there.
        let edge = WindowCards.cut(PixelRect(left: -200, top: 0, right: 400, bottom: 1200)!, displayWidth: 2000, displayHeight: 1000,
                                   pictureWidth: 1000, pictureHeight: 500)
        #expect(edge == CGRect(x: 0, y: 0, width: 200, height: 500))
        #expect(WindowCards.cut(PixelRect(left: 2100, top: 0, right: 2400, bottom: 100)!, displayWidth: 2000, displayHeight: 1000,
                                pictureWidth: 1000, pictureHeight: 500) == nil)
        #expect(WindowCards.cut(PixelRect(left: 0, top: 0, right: 10, bottom: 10)!, displayWidth: 0, displayHeight: 0,
                                pictureWidth: 10, pictureHeight: 10) == nil)
    }
}

@Suite struct WindowSwitchTests {
    @Test func switchingStartsBehindTheFocusedWindow() {
        let two = [window(1), window(2)]
        #expect(WindowSwitch(windows: two, focused: 1, forward: true)?.chosen == 2)
        #expect(WindowSwitch(windows: two + [window(3)], focused: 1, forward: false)?.chosen == 3)
        // Nothing in front: the last used one.
        #expect(WindowSwitch(windows: two, focused: nil, forward: true)?.chosen == 1)
        #expect(WindowSwitch(windows: two, focused: nil, forward: false)?.chosen == 2)
        #expect(WindowSwitch(windows: [window(1)], focused: 1, forward: true)?.chosen == 1)
        #expect(WindowSwitch(windows: [], focused: nil, forward: true) == nil)
    }

    @Test func aFocusThePhoneHasNotReportedYetCounts() {
        // 2 was picked a moment ago; the phone still lists 1 on top. The next switch goes back to 1.
        let s = WindowSwitch(windows: [window(1), window(2), window(3)], focused: 2, forward: true)
        #expect(s?.ids == [2, 1, 3])
        #expect(s?.chosen == 1)
    }

    @Test func aHiddenFocusedWindowIsNotInFront() {
        #expect(WindowSwitch(windows: [window(1, visible: false), window(2, visible: false)], focused: 1, forward: true)?.chosen == 1)
    }

    @Test func stepsGoRound() {
        var s = WindowSwitch(windows: [window(1), window(2), window(3)], focused: 1, forward: true)!
        s.step(forward: true)
        #expect(s.chosen == 3)
        s.step(forward: true)
        #expect(s.chosen == 1)
        s.step(forward: false)
        #expect(s.chosen == 3)
        s.select(2)
        #expect(s.chosen == 2)
        s.select(99)
        #expect(s.chosen == 2)
    }

    @Test func theChoiceStaysWhenWindowsComeAndGo() {
        var s = WindowSwitch(windows: [window(1), window(2), window(3)], focused: 1, forward: true)!
        s.step(forward: true)
        s.update([window(3), window(1), window(4)])
        #expect(s.ids == [1, 3, 4])
        #expect(s.chosen == 3)
        // The chosen one closed: its neighbour.
        s.update([window(1), window(4)])
        #expect(s.chosen == 4)
        s.update([window(1)])
        #expect(s.chosen == 1)
        s.update([])
        #expect(s.chosen == nil)
        s.step(forward: true)
        #expect(s.chosen == nil)
    }

    @Test func itIsHeldWhileEveryKeyIsDown() {
        let keys: ShortcutModifiers = [.control, .option]
        #expect(WindowSwitch.isHeld(keys, now: [.control, .option]))
        #expect(WindowSwitch.isHeld(keys, now: [.control, .option, .shift]))
        #expect(!WindowSwitch.isHeld(keys, now: [.option]))
        // A key without modifiers cannot be held: it switches at once.
        #expect(!WindowSwitch.isHeld([], now: []))
    }
}

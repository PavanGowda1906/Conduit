import ConduitHelpers
import CoreGraphics
import Testing

struct FloatingPanelPlacementTests {
    private let screen = CGRect(x: 0, y: 0, width: 1000, height: 800)

    @Test func bottomAnchorGrowsUpward() {
        let a = PanelAnchor(x: 500, y: 14, fromTop: false)
        let pill = FloatingPanelPlacement.frame(size: CGSize(width: 320, height: 60), anchor: a, in: screen)
        let full = FloatingPanelPlacement.frame(size: CGSize(width: 380, height: 300), anchor: a, in: screen)
        #expect(pill == CGRect(x: 340, y: 14, width: 320, height: 60))
        #expect(full.minY == 14 && full.midX == 500)
        #expect(full.contains(pill), "the expanded panel covers the pill, so hover can't flicker")
    }

    @Test func topAnchorGrowsDownward() {
        let a = PanelAnchor(x: 500, y: 780, fromTop: true)
        let full = FloatingPanelPlacement.frame(size: CGSize(width: 380, height: 300), anchor: a, in: screen)
        #expect(full.maxY == 780)
    }

    @Test func framesStayOnScreen() {
        let a = PanelAnchor(x: 990, y: 790, fromTop: false)
        let f = FloatingPanelPlacement.frame(size: CGSize(width: 380, height: 300), anchor: a, in: screen)
        #expect(f == CGRect(x: 620, y: 500, width: 380, height: 300))
        let huge = FloatingPanelPlacement.clamp(CGRect(x: -50, y: -50, width: 2000, height: 10), to: screen)
        #expect(huge == CGRect(x: 0, y: 0, width: 1000, height: 10))
    }

    @Test func droppedPanelsAnchorTheNearerEdge() {
        let low = FloatingPanelPlacement.anchor(for: CGRect(x: 100, y: 100, width: 320, height: 60), in: screen)
        #expect(low == PanelAnchor(x: 260, y: 100, fromTop: false))
        let high = FloatingPanelPlacement.anchor(for: CGRect(x: 100, y: 600, width: 320, height: 60), in: screen)
        #expect(high == PanelAnchor(x: 260, y: 660, fromTop: true))
        let offscreen = FloatingPanelPlacement.anchor(for: CGRect(x: -200, y: -30, width: 320, height: 60), in: screen)
        #expect(offscreen == PanelAnchor(x: 160, y: 0, fromTop: false))
    }

    @Test func savedAnchorsMustBeOnAScreen() {
        #expect(FloatingPanelPlacement.isOnScreen(PanelAnchor(x: 500, y: 0, fromTop: false), screens: [screen]))
        #expect(!FloatingPanelPlacement.isOnScreen(PanelAnchor(x: 1500, y: 10, fromTop: false), screens: [screen]))
    }

    @Test func panelsStepAroundAnotherPanel() {
        let preview = CGRect(x: 630, y: 14, width: 356, height: 392)
        let pill = CGRect(x: 666, y: 14, width: 320, height: 60)
        let moved = FloatingPanelPlacement.avoiding(pill, obstacle: preview, gap: 10, preferAbove: true, in: screen)
        #expect(moved == CGRect(x: 666, y: 416, width: 320, height: 60))
        // Fits on neither side: the preferred side, pulled back on screen (least overlap).
        let tall = CGRect(x: 666, y: 14, width: 320, height: 500)
        let pushed = FloatingPanelPlacement.avoiding(tall, obstacle: preview, gap: 10, preferAbove: true, in: screen)
        #expect(pushed == CGRect(x: 666, y: 300, width: 320, height: 500))
        // A top-anchored panel steps below when there is room.
        let topPill = CGRect(x: 666, y: 380, width: 320, height: 60)
        let under = FloatingPanelPlacement.avoiding(topPill, obstacle: CGRect(x: 630, y: 420, width: 356, height: 300),
                                                    gap: 10, preferAbove: false, in: screen)
        #expect(under.maxY == 410)
        // No overlap, or no obstacle: unchanged.
        let far = CGRect(x: 0, y: 14, width: 320, height: 60)
        #expect(FloatingPanelPlacement.avoiding(far, obstacle: preview, gap: 10, preferAbove: true, in: screen) == far)
        #expect(FloatingPanelPlacement.avoiding(pill, obstacle: nil, gap: 10, preferAbove: true, in: screen) == pill)
    }
}

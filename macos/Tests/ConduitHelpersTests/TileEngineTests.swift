import ConduitHelpers
import Testing

@Suite struct TileEngineTests {
    private static let areas: [(w: Int, h: Int)] = [(2560, 1504), (2927, 1745)]

    private func area(_ w: Int, _ h: Int) throws -> PixelRect {
        try #require(PixelRect(left: 0, top: 0, right: w, bottom: h))
    }

    private func r(_ left: Int, _ top: Int, _ right: Int, _ bottom: Int) -> PixelRect {
        PixelRect(left: left, top: top, right: right, bottom: bottom)!
    }

    private func expectedCount(_ layout: TileLayout, _ count: Int) -> Int {
        min(count, layout.capacity, PhoneShellCommand.maxResizeBatch)
    }

    private func intersects(_ a: PixelRect, _ b: PixelRect) -> Bool {
        a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
    }

    /// Every inner edge has a neighbour exactly `gap` px away that overlaps it, so there are no seams.
    private func expectNoSeams(_ frames: [PixelRect], area: PixelRect, gap: Int, _ label: String) {
        for f in frames {
            if f.right < area.right {
                #expect(frames.contains { $0.left == f.right + gap && $0.top < f.bottom && f.top < $0.bottom }, "\(label) right of \(f)")
            }
            if f.left > area.left {
                #expect(frames.contains { $0.right + gap == f.left && $0.top < f.bottom && f.top < $0.bottom }, "\(label) left of \(f)")
            }
            if f.bottom < area.bottom {
                #expect(frames.contains { $0.top == f.bottom + gap && $0.left < f.right && f.left < $0.right }, "\(label) below \(f)")
            }
            if f.top > area.top {
                #expect(frames.contains { $0.bottom + gap == f.top && $0.left < f.right && f.left < $0.right }, "\(label) above \(f)")
            }
        }
    }

    @Test func everyLayoutPartitionsTheAreaWithoutGaps() throws {
        for size in Self.areas {
            let a = try area(size.w, size.h)
            for layout in TileLayout.allCases where layout != .monocle {
                for count in 1...5 {
                    let frames = TileEngine.frames(layout: layout, count: count, area: a, gap: 0)
                    let label = "\(layout) \(count) on \(size.w)x\(size.h)"
                    #expect(frames.count == expectedCount(layout, count), "\(label)")
                    #expect(frames.map { $0.width * $0.height }.reduce(0, +) == a.width * a.height, "\(label)")
                    for (i, f) in frames.enumerated() {
                        #expect(f.left >= 0 && f.top >= 0 && f.right <= a.right && f.bottom <= a.bottom, "\(label)")
                        for g in frames[(i + 1)...] { #expect(!intersects(f, g), "\(label)") }
                    }
                    expectNoSeams(frames, area: a, gap: 0, label)
                }
            }
        }
    }

    @Test func gapsSitOnlyBetweenTiles() throws {
        for size in Self.areas {
            let a = try area(size.w, size.h)
            let gap = TileEngine.gap(dpi: 240)
            #expect(gap == 9)
            for layout in TileLayout.allCases where layout != .monocle {
                for count in 1...5 {
                    let frames = TileEngine.frames(layout: layout, count: count, area: a, gap: gap)
                    let label = "\(layout) \(count) gap on \(size.w)x\(size.h)"
                    #expect(frames.count == expectedCount(layout, count), "\(label)")
                    // The tiles reach every border of the area (no outer margin).
                    #expect(frames.map(\.left).min() == a.left && frames.map(\.top).min() == a.top, "\(label)")
                    #expect(frames.map(\.right).max() == a.right && frames.map(\.bottom).max() == a.bottom, "\(label)")
                    for (i, f) in frames.enumerated() {
                        for g in frames[(i + 1)...] { #expect(!intersects(f, g), "\(label)") }
                    }
                    expectNoSeams(frames, area: a, gap: gap, label)
                }
            }
        }
    }

    @Test func layoutShapes() throws {
        let a = try area(2560, 1504)
        #expect(TileEngine.frames(layout: .split50, count: 1, area: a, gap: 0) == [a])
        let halves = TileEngine.frames(layout: .split50, count: 3, area: a, gap: 0)
        #expect(halves == [r(0, 0, 1280, 1504), r(1280, 0, 2560, 1504)])
        let split60 = TileEngine.frames(layout: .split60, count: 2, area: a, gap: 0)
        #expect(split60.map(\.width) == [1536, 1024])
        let master = TileEngine.frames(layout: .masterStack, count: 4, area: a, gap: 0)
        #expect(master[0] == r(0, 0, 1280, 1504))
        #expect(master[1...].allSatisfy { $0.left == 1280 && $0.right == 2560 })
        #expect(master[1...].map(\.height).reduce(0, +) == 1504)
        let grid3 = TileEngine.frames(layout: .grid2x2, count: 3, area: a, gap: 0)
        #expect(grid3[0] == r(0, 0, 1280, 1504))
        #expect(grid3[1] == r(1280, 0, 2560, 752))
        #expect(grid3[2] == r(1280, 752, 2560, 1504))
        let grid4 = TileEngine.frames(layout: .grid2x2, count: 4, area: a, gap: 0)
        #expect(grid4 == [
            r(0, 0, 1280, 752), r(1280, 0, 2560, 752),
            r(0, 752, 1280, 1504), r(1280, 752, 2560, 1504),
        ])
        // The odd width splits on integers: 2927 - 9 = 2918 px of tiles.
        let odd = try area(2927, 1745)
        let oddHalves = TileEngine.frames(layout: .split50, count: 2, area: odd, gap: 9)
        #expect(oddHalves.map(\.width) == [1459, 1459])
        #expect(oddHalves[1].left == oddHalves[0].right + 9 && oddHalves[1].right == 2927)
    }

    @Test func capacityRulesLeaveExtraWindowsUntouched() throws {
        let a = try area(2560, 1504)
        #expect(TileEngine.frames(layout: .split50, count: 5, area: a, gap: 9).count == 2)
        #expect(TileEngine.frames(layout: .split60, count: 5, area: a, gap: 9).count == 2)
        #expect(TileEngine.frames(layout: .grid2x2, count: 5, area: a, gap: 9).count == 4)
        #expect(TileEngine.frames(layout: .masterStack, count: 5, area: a, gap: 9).count == 5)
        #expect(TileEngine.frames(layout: .monocle, count: 5, area: a, gap: 9) == Array(repeating: a, count: 5))
        #expect(TileEngine.frames(layout: .masterStack, count: 0, area: a, gap: 9).isEmpty)
        #expect(TileEngine.frames(layout: .monocle, count: -3, area: a, gap: 9).isEmpty)
    }

    @Test func capsAtTheResizeBatchLimit() throws {
        let a = try area(2560, 1504)
        #expect(PhoneShellCommand.maxResizeBatch == 16)
        let monocle = TileEngine.frames(layout: .monocle, count: 40, area: a, gap: 9)
        #expect(monocle.count == 16)
        let stack = TileEngine.frames(layout: .masterStack, count: 40, area: a, gap: 9)
        #expect(stack.count == 16)
        #expect(stack.dropFirst().count == TileEngine.maxStack)
        #expect(stack.dropFirst().allSatisfy { $0.height > 0 })
        // Both batches are valid shell input.
        #expect(throws: Never.self) { try PhoneShellCommand.resize(stack.enumerated().map { ($0.offset + 1, $0.element) }) }
        #expect(throws: Never.self) { try PhoneShellCommand.resize(monocle.enumerated().map { ($0.offset + 1, $0.element) }) }
    }

    @Test func snapsToHalves() throws {
        let a = try area(2927, 1745)
        let left = try #require(TileEngine.snap(.left, area: a, gap: 9))
        let right = try #require(TileEngine.snap(.right, area: a, gap: 9))
        #expect(left.left == 0 && left.top == 0 && left.bottom == 1745)
        #expect(right.right == 2927 && right.left == left.right + 9)
        #expect(left == TileEngine.frames(layout: .split50, count: 2, area: a, gap: 9)[0])
    }

    @Test func tinyAreasDropTheGapInsteadOfFailing() {
        let small = r(0, 0, 20, 18)
        let stack = TileEngine.frames(layout: .masterStack, count: 16, area: small, gap: 9)
        #expect(stack.count == 16)
        #expect(stack.allSatisfy { $0.width > 0 && $0.height > 0 })
        #expect(stack.map { $0.width * $0.height }.reduce(0, +) <= small.width * small.height)
        let tooSmall = r(0, 0, 1, 10)
        #expect(TileEngine.frames(layout: .split50, count: 2, area: tooSmall, gap: 9).isEmpty)
        #expect(TileEngine.snap(.left, area: tooSmall, gap: 0) == nil)
    }

    @Test func gapFollowsDensity() {
        #expect(TileEngine.gap(dpi: 160) == 6)
        #expect(TileEngine.gap(dpi: 240) == 9)
        #expect(TileEngine.gap(dpi: 120) == 5)
        #expect(TileEngine.gap(dpi: 0) == 0)
    }

    @Test func layoutsKeepSwitcherOrderAndLabels() {
        #expect(TileLayout.allCases == [.split50, .split60, .masterStack, .grid2x2, .monocle])
        #expect(TileLayout.allCases.map(\.title)
            == ["Two, half and half", "Two, the left one larger", "One large, the rest beside it", "Four in a square", "One window"])
    }
}

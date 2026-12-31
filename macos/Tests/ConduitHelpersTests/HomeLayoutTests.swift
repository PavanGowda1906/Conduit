import Testing
@testable import ConduitHelpers

/// Phase 3a-2: the two Home layouts.
@Suite struct HomeLayoutTests {
    @Test func theSavedStyleIsReadAndHorizontalIsTheDefault() {
        #expect(PlayerStyle(saved: "vertical") == .vertical)
        #expect(PlayerStyle(saved: "horizontal") == .horizontal)
        #expect(PlayerStyle(saved: nil) == .horizontal)
        #expect(PlayerStyle(saved: "something else") == .horizontal)
    }

    @Test func horizontalPutsThePlayerAcrossTheTop() {
        let home = HomeArrangement(style: .horizontal, width: 1064, hasMedia: true)
        #expect(home.player == .top)
        #expect(home.tileColumns == 3)
        #expect(home.alerts == .row)
        #expect(home.sideWidth == nil)
    }

    @Test func verticalPutsATallPlayerAtTheSide() throws {
        let home = HomeArrangement(style: .vertical, width: 1064, hasMedia: true)
        #expect(home.player == .side)
        #expect(home.tileColumns == 2)
        #expect(home.alerts == .row)
        let side = try #require(home.sideWidth)
        #expect(side >= 350 && side <= 430)
    }

    /// Nothing playing is the usual state: nothing says so, in either layout.
    @Test func withNothingPlayingThereIsNoPlayerAndTheRestMovesUp() {
        #expect(HomeArrangement(style: .horizontal, width: 1064, hasMedia: false).player == .none)
        #expect(!HomeArrangement.isTight(width: 1064) && HomeArrangement.isTight(width: 904))
        let vertical = HomeArrangement(style: .vertical, width: 1064, hasMedia: false)
        #expect(vertical.player == .none)
        #expect(vertical.alerts == .side, "the free side column holds the alerts")
        #expect(vertical.sideWidth != nil)
    }

    @Test func aNarrowWindowStacksBothStylesTheSameWay() {
        for media in [true, false] {
            let a = HomeArrangement(style: .horizontal, width: 700, hasMedia: media)
            let b = HomeArrangement(style: .vertical, width: 700, hasMedia: media)
            #expect(a == b)
            #expect(a.tileColumns == 2)
            #expect(a.alerts == .stack)
            #expect(a.sideWidth == nil)
        }
    }

    /// The smallest window (960 x 640) and the default (1120 x 740), under a 28 or 32 pt title bar.
    @Test func theQuickControlsEndAboveThePillWithoutScrolling() {
        for (width, height) in [(960.0, 640.0), (1120, 740), (1600, 1000)] {
            for titleBar in [28.0, 32] {
                let viewport = height - titleBar
                for style in PlayerStyle.allCases {
                    for media in [true, false] {
                        let home = HomeArrangement(style: style, width: width - 56, hasMedia: media)
                        #expect(home.quickControlsBottom(viewport: viewport) < viewport - HomeArrangement.pillTopInset,
                                "\(style) \(width) \(media)")
                    }
                }
            }
        }
    }

    @Test func theWidePlayerOnlyShrinksInASmallWindow() {
        #expect(HomeArrangement.playerHeight(viewport: 708) == 252)
        #expect(HomeArrangement.playerHeight(viewport: 2000) == 252)
        // Its content needs 238, whatever is measured.
        #expect(HomeArrangement.playerHeight(viewport: 608) == 238)
        #expect(HomeArrangement.playerHeight(viewport: 0) == 238)
    }

    /// The tall player's buttons must never start out behind the navigation pill.
    @Test func theTallPlayerEndsAboveThePill() {
        for viewport in [608.0, 708, 968] {
            let player = HomeArrangement.tallPlayerHeight(viewport: viewport)
            let top = HomeArrangement.topPadding + HomeArrangement.headerHeight + HomeArrangement.sectionSpacing
            #expect(top + player < viewport - HomeArrangement.pillTopInset, "\(viewport)")
        }
        #expect(HomeArrangement.tallPlayerHeight(viewport: 0) == HomeArrangement.minTallPlayerHeight)
    }
}

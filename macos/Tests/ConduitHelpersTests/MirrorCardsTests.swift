import Testing
@testable import ConduitHelpers

@Suite struct MirrorCardsTests {
    @Test func theCardsAndTheirWords() {
        #expect(MirrorCard.allCases.map(\.title) == ["Phone screen", "PC Mode", "Phone camera"])
        #expect(MirrorCard.allCases.map { $0.line(.off) } == ["See and use it here", "Phone apps on a desktop", "See its picture here, or record it"])
        for card in MirrorCard.allCases {
            #expect(card.line(.opening) == "Opening…" && card.line(.on).hasPrefix("On") && card.line(.closing) == "Closing…")
        }
        // Each remembers its Options for itself.
        #expect(Set(MirrorCard.allCases.map(\.optionsKey)).count == 3)
    }
}

@Suite struct EmptyPagesTests {
    @Test func oneButtonLeadsOn() {
        #expect(HomeStep.pair.leadsOn == "Set up your phone" && HomeStep.pair.awayTitle == "No phone yet")
        #expect(HomeStep.connect.leadsOn == "Connect" && HomeStep.connect.awayTitle == "Your phone isn't connected")
        // The same words as in Home's notice.
        #expect(HomeStep.pairAgain.leadsOn == "Pair again" && HomeStep.tryNow.leadsOn == "Try now")
        #expect(HomeStep.wait.leadsOn == nil, "Conduit is looking for it already")
        #expect(HomeStep.pair.awayText("Its files") == "Its files show up here once it is set up.")
        #expect(HomeStep.wait.awayText("Its files") == "Its files show up here once it is connected.")
    }
}

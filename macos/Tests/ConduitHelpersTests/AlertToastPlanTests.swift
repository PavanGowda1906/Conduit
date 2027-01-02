import ConduitHelpers
import Foundation
import Testing

@Suite struct AlertToastPlanTests {
    @Test func replyComesFirstThenTwoOfTheAppsOwn() {
        let plan = AlertToastPlan(canReply: true, actions: [(1, "Mark as read"), (2, "Mute"), (3, "Archive")], canOpen: true)
        #expect(plan.row == [.reply, .app(1, "Mark as read"), .app(2, "Mute")])
        #expect(plan.opensFromMenu)
    }

    @Test func anAlertThatOffersNothingCanStillBeOpened() {
        let plan = AlertToastPlan(canReply: false, actions: [], canOpen: true)
        #expect(plan.row == [.openOnPhone])
        #expect(!plan.opensFromMenu, "it is in the row already")
    }

    @Test func aTestAlertOpensNothing() {
        let plan = AlertToastPlan(canReply: false, actions: [], canOpen: false)
        #expect(plan.row.isEmpty)
        #expect(!plan.opensFromMenu)
    }

    @Test func aButtonWithoutWordsIsLeftOutAndALongOneIsShortened() {
        let plan = AlertToastPlan(canReply: false, actions: [(0, "  "), (1, "Remind me again tomorrow morning"), (2, " Done ")], canOpen: true)
        #expect(plan.row == [.app(1, "Remind me again t…"), .app(2, "Done")])
    }

    @Test func aFreshAlertIsNowAndALateOneSaysWhen() {
        let now = Date(timeIntervalSince1970: 1_000_000)
        func time(_ secondsAgo: Int64) -> String {
            AlertToastPlan.time(postedMs: (1_000_000 - secondsAgo) * 1000, now: now) { "at \(Int($0.timeIntervalSince1970))" }
        }
        #expect(time(0) == "now")
        #expect(time(59) == "now")
        #expect(time(60) == "at 999940")
        #expect(time(-30) == "now", "the phone's clock can be ahead")
    }

    @Test func theInitialStandsInForAnIcon() {
        #expect(AlertToastPlan.initial(of: "whatsApp") == "W")
        #expect(AlertToastPlan.initial(of: "  9gag") == "9")
        #expect(AlertToastPlan.initial(of: "संदेश") == "सं")
        #expect(AlertToastPlan.initial(of: "…") == nil)
        #expect(AlertToastPlan.initial(of: "") == nil)
    }
}

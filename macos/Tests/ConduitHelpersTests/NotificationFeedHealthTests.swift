import Foundation
import Testing
@testable import ConduitHelpers

@Suite struct NotificationFeedHealthTests {
    let t0 = Date(timeIntervalSince1970: 1_000_000)
    func at(_ s: TimeInterval) -> Date { t0.addingTimeInterval(s) }

    @Test func startsLiveWithNoBanner() {
        let h = NotificationFeedHealth()
        #expect(h.isLive(at: t0))
        #expect(h.graceDeadline == nil)
        #expect(h.banner(at: t0, time: { _ in "x" }) == nil)
        #expect(h.statusLine(at: t0) == nil)
    }

    /// A USB <-> Wi-Fi failover re-syncs within the grace period: nothing is ever shown as stale.
    @Test func quickFailoverNeverShowsStale() {
        var h = NotificationFeedHealth()
        h.markStale(.disconnected, at: t0)
        #expect(h.isLive(at: at(NotificationFeedHealth.grace - 0.1)))
        h.didSync(listenerBound: true, at: at(2))
        #expect(h.isLive(at: at(60)))
        #expect(h.staleSince == nil)
    }

    @Test func disconnectShowsBannerAfterGraceUntilNextBoundSync() {
        var h = NotificationFeedHealth()
        h.markStale(.disconnected, at: t0)
        #expect(h.graceDeadline == at(NotificationFeedHealth.grace))
        #expect(!h.isLive(at: at(NotificationFeedHealth.grace)))
        let banner = h.banner(at: at(30), time: { _ in "11:47 PM" })
        #expect(banner == "Not live: the phone is disconnected. Showing notifications as of 11:47 PM.")
        #expect(h.statusLine(at: at(30)) == "Phone notifications: not live (phone disconnected)")
        h.didSync(listenerBound: true, at: at(40))
        #expect(h.isLive(at: at(40)))
    }

    /// Repeated stale signals keep the original time; the reason follows the latest signal.
    @Test func keepsFirstStaleTimeAndLatestReason() {
        var h = NotificationFeedHealth()
        h.markStale(.disconnected, at: t0)
        h.markStale(.syncFailed, at: at(20))
        #expect(h.staleSince == t0)
        #expect(h.reason == .syncFailed)
        #expect(h.statusLine(at: at(21)) == "Phone notifications: not live (retrying)")
    }

    /// An unbound listener's list is not authoritative: it marks stale instead of going live.
    @Test func unboundSyncIsListenerOff() {
        var h = NotificationFeedHealth()
        h.didSync(listenerBound: false, at: t0)
        #expect(h.reason == .listenerOff)
        #expect(!h.isLive(at: at(10)))
        #expect(h.banner(at: at(10), time: { _ in "9:00" })?.hasPrefix("Not live: Conduit's notification access") == true)
    }

    struct Row { let key: String; let time: Int64; let quiet: Bool }

    @Test func splitsQuietRowsNewestFirst() {
        let rows = [
            Row(key: "usb", time: 5, quiet: true),
            Row(key: "chat-b", time: 9, quiet: false),
            Row(key: "chat-a", time: 9, quiet: false),
            Row(key: "media", time: 7, quiet: true),
            Row(key: "mail", time: 3, quiet: false),
        ]
        let (alerts, quiet) = NotificationSections.split(rows, isQuiet: \.quiet, postTimeMs: \.time, key: \.key)
        #expect(alerts.map(\.key) == ["chat-a", "chat-b", "mail"])
        #expect(quiet.map(\.key) == ["media", "usb"])
        let none = NotificationSections.split([Row](), isQuiet: \.quiet, postTimeMs: \.time, key: \.key)
        #expect(none.alerts.isEmpty && none.quiet.isEmpty)
    }
}

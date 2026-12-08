import ConduitHelpers
import Foundation
import Testing

struct ActivityLogTests {
    @Test func appendsOldestFirstAndRollsOff() {
        var log = ActivityLog<String>(capacity: 3)
        let first = log.append("a")
        log.append("b")
        log.append("c")
        let last = log.append("d")
        #expect(log.entries.map(\.payload) == ["b", "c", "d"])
        #expect(log.entries.last?.id == last)
        #expect(log.entry(first) == nil)
        #expect(!log.update(first) { $0 = "x" }, "a rolled-off entry can't change")
    }

    @Test func updatesInPlaceAndKeepsIds() {
        var log = ActivityLog<Int>()
        let id = log.append(1)
        log.append(2)
        #expect(log.update(id) { $0 += 10 })
        #expect(log.entries.map(\.payload) == [11, 2])
        log.clear()
        #expect(log.entries.isEmpty)
        #expect(log.append(5) > id, "ids never repeat after a clear")
    }

    @Test func relativeTimes() {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: "UTC")!
        let now = Date(timeIntervalSince1970: 1_800_000_000) // midday-ish UTC
        let ago = { (s: TimeInterval) in ActivityLog<Int>.ago(now.addingTimeInterval(-s), now: now, calendar: calendar) }
        #expect(ago(5) == "Just now")
        #expect(ago(-30) == "Just now", "clock skew never shows a negative age")
        #expect(ago(300) == "5 min ago")
        #expect(ago(2 * 3600 + 10) == "2 h ago")
        #expect(ago(26 * 3600) == "Yesterday")
        #expect(!ago(5 * 86_400).contains("ago"))
    }
}

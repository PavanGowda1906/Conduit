import ConduitHelpers
import Foundation
import Testing

@Suite struct MonthGridTests {
    // MARK: The Linux app's cases (weeks from Monday)

    @Test func monthGrid() {
        // December 2026 starts on a Tuesday; November has 30 days.
        let d = MonthGrid.days(lead: 1, days: 31, daysBefore: 30)
        #expect(d.count == 42)
        #expect(d.prefix(3).map(\.number) == [30, 1, 2])
        #expect(d.prefix(3).map(\.isInMonth) == [false, true, true])
        #expect(d[31] == MonthGrid.Day(number: 31, isInMonth: true))
        #expect(d[32] == MonthGrid.Day(number: 1, isInMonth: false))
        // A month that starts with the week has no lead.
        #expect(MonthGrid.days(lead: 0, days: 28, daysBefore: 31)[0] == MonthGrid.Day(number: 1, isInMonth: true))
        // Sunday, with weeks from Monday: six days of the month before.
        #expect(MonthGrid.days(lead: 6, days: 30, daysBefore: 31)[5] == MonthGrid.Day(number: 31, isInMonth: false))
    }

    // MARK: With a calendar

    private func calendar(firstWeekday: Int, _ id: Calendar.Identifier = .gregorian, zone: String = "Asia/Kolkata") -> Calendar {
        var c = Calendar(identifier: id)
        c.locale = Locale(identifier: "en_US")
        c.timeZone = TimeZone(identifier: zone)!
        c.firstWeekday = firstWeekday
        return c
    }

    private func date(_ year: Int, _ month: Int, _ day: Int, _ c: Calendar) -> Date {
        c.date(from: DateComponents(year: year, month: month, day: day, hour: 12))!
    }

    private func grid(_ year: Int, _ month: Int, _ c: Calendar, today: Date? = nil) -> MonthGrid {
        MonthGrid(containing: date(year, month, 15, c), calendar: c, today: today ?? .distantPast)
    }

    @Test func theWeekStartsWhereTheUserHasIt() {
        let monday = calendar(firstWeekday: 2), sunday = calendar(firstWeekday: 1), saturday = calendar(firstWeekday: 7)
        #expect(grid(2026, 12, monday).weekdays == ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"])
        #expect(grid(2026, 12, sunday).weekdays == ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"])
        #expect(grid(2026, 12, saturday).weekdays.first == "Sa")
        // 1 December 2026 is a Tuesday.
        func lead(_ c: Calendar) -> Int? { grid(2026, 12, c).days.firstIndex { $0.isInMonth } }
        #expect(lead(monday) == 1)
        #expect(lead(sunday) == 2)
        #expect(lead(saturday) == 3)
    }

    @Test func todayIsMarkedOnceAndOnlyInItsMonth() {
        let c = calendar(firstWeekday: 2)
        let today = date(2026, 12, 25, c)
        let december = grid(2026, 12, c, today: today)
        #expect(december.today == 25)
        #expect(december.days.enumerated().filter { december.isToday($0.offset) }.map(\.element.number) == [25])
        // 25 December is not in the November or January grid, though January's lead shows December's days.
        for g in [grid(2026, 11, c, today: today), grid(2027, 1, c, today: today), grid(2025, 12, c, today: today)] {
            #expect(g.today == nil)
            #expect(!g.days.indices.contains { g.isToday($0) })
        }
    }

    @Test func monthStepsAndLengths() {
        let c = calendar(firstWeekday: 2)
        func month(_ d: Date) -> [Int] { [c.component(.year, from: d), c.component(.month, from: d)] }
        #expect(month(MonthGrid.month(date(2026, 12, 31, c), by: 1, calendar: c)) == [2027, 1])
        #expect(month(MonthGrid.month(date(2026, 1, 31, c), by: -1, calendar: c)) == [2025, 12])
        // From the 31st into a short month, and back: no month is skipped.
        #expect(month(MonthGrid.month(date(2026, 1, 31, c), by: 1, calendar: c)) == [2026, 2])
        func length(_ y: Int, _ m: Int) -> Int { grid(y, m, c).days.filter(\.isInMonth).count }
        let lengths = [length(2024, 2), length(2100, 2), length(2000, 2), length(2026, 11)]
        #expect(lengths == [29, 28, 29, 30])
    }

    @Test func aDayWithoutMidnightIsStillThere() {
        // Clocks go forward at midnight in Santiago: 6 September 2026 has no 00:00.
        let c = calendar(firstWeekday: 2, zone: "America/Santiago")
        let g = grid(2026, 9, c, today: date(2026, 9, 6, c))
        #expect(g.days.filter(\.isInMonth).map(\.number) == Array(1...30))
        #expect(g.today == 6)
    }

    @Test func otherCalendarsWork() {
        // A Hebrew leap year has 13 months; every step lands on the next one.
        let c = calendar(firstWeekday: 1, .hebrew)
        var d = date(5784, 1, 1, c)
        for _ in 0..<26 {
            let g = MonthGrid(containing: d, calendar: c, today: d)
            #expect(g.days.count == 42)
            #expect((29...30).contains(g.days.filter(\.isInMonth).count))
            let next = MonthGrid.month(d, by: 1, calendar: c)
            #expect(next > d)
            d = next
        }
    }
}

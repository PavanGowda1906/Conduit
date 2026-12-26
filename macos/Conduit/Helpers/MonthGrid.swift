import Foundation

/// One month as six weeks of seven days, for the calendar over the PC Mode clock. It only counts days:
/// the user's calendars and events are never read.
public struct MonthGrid: Equatable, Sendable {
    public struct Day: Equatable, Sendable {
        public let number: Int
        /// Not one of the grey days of the month before or after.
        public let isInMonth: Bool

        public init(number: Int, isInMonth: Bool) {
            self.number = number
            self.isInMonth = isInMonth
        }
    }

    /// The first moment of the month.
    public let start: Date
    /// Short names, from the user's first day of the week.
    public let weekdays: [String]
    public let days: [Day]
    /// Today's number when today is in this month.
    public let today: Int?

    public init(containing date: Date, calendar: Calendar, today: Date) {
        let first = Self.first(of: date, calendar)
        let before = calendar.date(byAdding: .month, value: -1, to: first) ?? first
        func length(_ d: Date) -> Int { calendar.range(of: .day, in: .month, for: d)?.count ?? 30 }
        start = first
        days = Self.days(lead: (calendar.component(.weekday, from: first) - calendar.firstWeekday + 7) % 7,
                         days: length(first), daysBefore: length(before))
        self.today = calendar.isDate(today, equalTo: first, toGranularity: .month) ? calendar.component(.day, from: today) : nil
        // Two letters, unless that makes two days look the same (Arabic).
        let short = calendar.shortStandaloneWeekdaySymbols.map { String($0.prefix(2)) }
        let names = Set(short).count == short.count ? short : calendar.veryShortStandaloneWeekdaySymbols
        let from = max(0, min(calendar.firstWeekday - 1, names.count - 1))
        weekdays = Array(names[from...] + names[..<from])
    }

    public func isToday(_ index: Int) -> Bool {
        days.indices.contains(index) && days[index].isInMonth && days[index].number == today
    }

    /// 42 days. `lead` is how many days of the month before (which has `daysBefore`) come first.
    public static func days(lead: Int, days: Int, daysBefore: Int) -> [Day] {
        (0..<42).map { i in
            let d = i - lead
            if d < 0 { return Day(number: daysBefore + d + 1, isInMonth: false) }
            return d < days ? Day(number: d + 1, isInMonth: true) : Day(number: d - days + 1, isInMonth: false)
        }
    }

    /// The first moment of the month `by` months away.
    public static func month(_ date: Date, by: Int, calendar: Calendar) -> Date {
        let first = first(of: date, calendar)
        return calendar.date(byAdding: .month, value: by, to: first).map { Self.first(of: $0, calendar) } ?? first
    }

    private static func first(of date: Date, _ calendar: Calendar) -> Date {
        calendar.dateInterval(of: .month, for: date)?.start ?? date
    }
}

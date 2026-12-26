import ConduitHelpers
import SwiftUI

/// The month the calendar shows.
@MainActor
final class CalendarPopoverModel: ObservableObject {
    @Published var month = Date()
}

/// The month over the taskbar clock: today marked, weeks from the user's first day, and buttons for the
/// month before and after. It knows no events and never asks for the user's calendars.
struct CalendarPopoverView: View {
    @ObservedObject var model: CalendarPopoverModel

    static let width: CGFloat = 296

    var body: some View {
        // Today moves on at midnight while it is open.
        TimelineView(.everyMinute) { context in
            let grid = MonthGrid(containing: model.month, calendar: .current, today: context.date)
            VStack(spacing: PcModeStyle.spaceSM) {
                HStack(spacing: PcModeStyle.spaceXS) {
                    Text(grid.start.formatted(.dateTime.month(.wide).year()))
                        .font(PcModeStyle.titleMd)
                        .foregroundColor(PcModeStyle.onSurface)
                        .lineLimit(1)
                        .padding(.leading, PcModeStyle.spaceSM)
                    Spacer(minLength: 0)
                    step("chevron_left", "Previous month", by: -1)
                    step("chevron_right", "Next month", by: 1)
                }
                HStack(spacing: 0) {
                    ForEach(grid.weekdays.indices, id: \.self) { i in
                        Text(grid.weekdays[i])
                            .font(PcModeStyle.labelSm)
                            .foregroundColor(PcModeStyle.onSurfaceVariant)
                            .frame(maxWidth: .infinity, minHeight: 24)
                    }
                }
                .accessibilityHidden(true)
                VStack(spacing: PcModeStyle.spaceXS) {
                    ForEach(0..<6, id: \.self) { week in
                        HStack(spacing: 0) {
                            ForEach(week * 7..<week * 7 + 7, id: \.self) { i in
                                day(grid.days[i], isToday: grid.isToday(i))
                                    .frame(maxWidth: .infinity)
                            }
                        }
                    }
                }
            }
        }
        .frame(width: Self.width - 2 * PcModeStyle.spaceLG)
        .pcModePopoverBody()
    }

    private func day(_ day: MonthGrid.Day, isToday: Bool) -> some View {
        Text("\(day.number)")
            .font(PcModeStyle.labelMd.monospacedDigit())
            .foregroundColor(isToday ? PcModeStyle.onActive : day.isInMonth ? PcModeStyle.onSurface : PcModeStyle.onSurfaceVariant.opacity(0.6))
            .frame(width: 30, height: 30)
            .background(Circle().fill(isToday ? PcModeStyle.active : .clear))
            .accessibilityLabel(isToday ? "\(day.number), today" : "\(day.number)")
            .accessibilityHidden(!day.isInMonth)
    }

    private func step(_ icon: String, _ title: String, by months: Int) -> some View {
        Button {
            model.month = MonthGrid.month(model.month, by: months, calendar: .current)
        } label: {
            PixelIcon(icon, size: 18)
                .foregroundColor(PcModeStyle.onSurface)
                .frame(width: 30, height: 30)
        }
        .buttonStyle(PcModeFlatButtonStyle())
        .help(title)
        .accessibilityLabel(title)
    }
}

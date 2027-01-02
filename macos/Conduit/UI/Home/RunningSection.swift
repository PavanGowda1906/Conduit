import ConduitHelpers
import SwiftUI

/// What runs on the phone, one line each. Observes only its own list: a download reports four times a second.
struct RunningSection: View {
    @Environment(\.pixelPalette) private var palette
    @ObservedObject var list: RunningList
    /// Its apps' icons, by package.
    let icons: [String: NSImage]
    let press: (RunningOnPhone, UInt8) -> Void
    let open: (RunningOnPhone) -> Void
    @State private var isOpen = false

    var body: some View {
        let most = RunningOnPhone.shown(of: list.items.count, isOpen: isOpen)
        let shown = Array(list.items.prefix(most.count))
        if !shown.isEmpty {
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 4) {
                    Text(RunningOnPhone.heading)
                        .font(PixelTypography.titleMedium)
                        .foregroundStyle(palette.onSurface)
                        .accessibilityAddTraits(.isHeader)
                    Spacer()
                    if let button = most.button {
                        HomeTextButton(title: button) { isOpen.toggle() }
                    }
                }
                PixelSegmentedGroup {
                    ForEach(Array(shown.enumerated()), id: \.element.key) { at, item in
                        PixelGroupRow(position: .position(index: at, count: shown.count)) {
                            RunningRow(item: item, icon: icons[item.package], press: { press(item, $0) }, open: { open(item) })
                        }
                        .transition(PixelAlertTransition.card)
                    }
                }
                .animation(PixelMotion.defaultSpatial, value: shown.map(\.key))
            }
            .onChange(of: most.button == nil) { if $0 { isOpen = false } }
        }
    }
}

struct RunningRow: View {
    @Environment(\.pixelPalette) private var palette
    @Environment(\.pixelMotion) private var motion
    let item: RunningOnPhone
    let icon: NSImage?
    let press: (UInt8) -> Void
    let open: () -> Void
    /// Moved on when the clock's second changes, and not at all without one.
    @State private var now = Date()

    private struct Clock: Equatable {
        let at: Date?
        let isVisible: Bool
    }

    var body: some View {
        HStack(spacing: 12) {
            picture
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 8) {
                    VStack(alignment: .leading, spacing: 1) {
                        Text(item.name)
                            .font(PixelTypography.labelLarge)
                            .foregroundStyle(palette.onSurface)
                        if !item.detail.isEmpty {
                            Text(item.detail)
                                .font(PixelTypography.labelSmall)
                                .foregroundStyle(palette.onSurfaceVariant)
                        }
                    }
                    .lineLimit(1)
                    Spacer(minLength: 0)
                    if let value = item.value(at: now) {
                        Text(value)
                            .font(PixelTypography.numeric(14, weight: .semibold))
                            .foregroundStyle(palette.onSurface)
                            .lineLimit(1)
                            .layoutPriority(1)
                    }
                }
                if let percent = item.percent { bar(percent) }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(item.spoken(at: now))
            HStack(spacing: 4) {
                ForEach(item.buttons, id: \.index) { button in
                    HomeTextButton(title: AlertsList.short(button.title), isFilled: true) { press(button.index) }
                }
                HomeIconButton(icon: "smartphone", label: "Open on the phone", help: "Open \(item.app) on the phone", action: open)
            }
        }
        .task(id: Clock(at: item.clockAt, isVisible: motion.isWindowVisible)) {
            now = Date()
            while motion.isWindowVisible, let next = item.nextChange(after: Date()) {
                try? await Task.sleep(nanoseconds: UInt64(max(next.timeIntervalSinceNow, 0.01) * 1_000_000_000))
                guard !Task.isCancelled else { return }
                now = Date()
            }
        }
    }

    private var picture: some View {
        ZStack {
            if let icon {
                Image(nsImage: icon)
                    .resizable()
                    .interpolation(.high)
                    .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
            } else {
                Circle().fill(palette.surfaceContainerLow)
                PixelIcon(item.symbol, size: 18, isFilled: true)
                    .foregroundStyle(palette.onSurfaceVariant)
            }
        }
        .frame(width: 36, height: 36)
        .accessibilityHidden(true)
    }

    private func bar(_ percent: Int) -> some View {
        GeometryReader { proxy in
            ZStack(alignment: .leading) {
                Capsule().fill(palette.onSurface.opacity(0.12))
                Capsule().fill(palette.primary)
                    .frame(width: percent == 0 ? 0 : max(proxy.size.width * CGFloat(percent) / 100, 4))
            }
        }
        .frame(height: 4)
    }
}

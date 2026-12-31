import ConduitHelpers
import SwiftUI

/// Layout constants shared by the Workspace screens so content clears the floating pill.
enum PixelLayout {
    /// Bottom inset that keeps cards, lists and FABs clear of the floating navigation pill
    /// (18pt margin + 56pt capsule + breathing room).
    static let floatingNavClearance: CGFloat = 88
}

/// The bar at the bottom: every place with its icon and word, and beside it the phone's pill. Icons alone only where
/// the words don't fit.
struct PixelFloatingNavPill: View {
    let selection: WorkspaceView.Section
    let alertCount: Int
    let onSelect: (WorkspaceView.Section) -> Void

    var body: some View {
        ViewThatFits(in: .horizontal) {
            bar(hasWords: true)
            bar(hasWords: false)
        }
    }

    private func bar(hasWords: Bool) -> some View {
        HStack(spacing: 10) {
            PixelNavBar(selection: selection, alertCount: alertCount, hasWords: hasWords, onSelect: onSelect)
            PixelCompanionStatusPill()
        }
    }
}

private struct PixelNavBar: View {
    @Environment(\.pixelPalette) private var palette
    let selection: WorkspaceView.Section
    let alertCount: Int
    let hasWords: Bool
    let onSelect: (WorkspaceView.Section) -> Void

    /// One for each bar: `ViewThatFits` makes both, and the glide must not go from one to the other.
    @Namespace private var namespace
    /// Tooltips show each section's current shortcut (the Go menu performs it).
    @ObservedObject private var shortcuts = ShortcutStore.shared

    var body: some View {
        HStack(spacing: 2) {
            ForEach(WorkspaceView.Section.allCases) { item in
                PixelNavDestination(
                    item: item,
                    shortcut: shortcuts.combo(for: item.shortcutAction)?.displayString,
                    isSelected: selection == item,
                    badgeCount: item == .alerts ? alertCount : 0,
                    hasWord: hasWords,
                    namespace: namespace
                ) {
                    onSelect(item)
                }
            }
        }
        .padding(6)
        .pixelFloatingCapsule(palette: palette)
        .animation(PixelMotion.defaultSpatial, value: selection)
    }
}

// MARK: - Destination

private struct PixelNavDestination: View {
    @Environment(\.pixelPalette) private var palette
    @Environment(\.pixelGlass) private var glass
    @State private var hovering = false

    let item: WorkspaceView.Section
    /// `⌘1`; nil when unassigned.
    let shortcut: String?
    let isSelected: Bool
    let badgeCount: Int
    let hasWord: Bool
    let namespace: Namespace.ID
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            // The same size chosen or not: nothing moves but the fill behind it.
            HStack(spacing: 7) {
                PixelMorphIcon(item.icon, size: 20, isFilled: isSelected, weight: .medium)
                    .overlay(alignment: .topTrailing) { badge }
                if hasWord {
                    Text(item.title)
                        .font(PixelTypography.labelLarge)
                        .lineLimit(1)
                        .fixedSize()
                }
            }
            .foregroundStyle(isSelected ? palette.strong.text : palette.onSurfaceVariant)
            .padding(.horizontal, hasWord ? 14 : 12)
            .frame(height: 44)
            .background {
                if isSelected {
                    Capsule()
                        .fill(palette.strong.color)
                        .matchedGeometryEffect(id: "pixel.nav.active", in: namespace)
                } else {
                    Capsule()
                        .fill(palette.onSurface.opacity(hovering ? 0.08 : 0))
                        .animation(PixelMotion.fastEffects, value: hovering)
                }
            }
            .animation(PixelMotion.fastSpatial, value: badgeCount > 0)
            .contentShape(Capsule())
        }
        .buttonStyle(PixelTactileButtonStyle(pressedScale: 0.94, haptic: true))
        .onHover { hovering = $0 }
        .help(shortcut.map { "\(item.title) (\($0))" } ?? item.title)
        .accessibilityLabel(item.title)
        .accessibilityValue(badgeCount > 0 ? "\(badgeCount)" : "")
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }

    @ViewBuilder
    private var badge: some View {
        if badgeCount > 0 {
            Text(badgeCount > 99 ? "99+" : "\(badgeCount)")
                .font(PixelTypography.numeric(10, weight: .bold))
                .pixelNumericTransition(value: badgeCount)
                .foregroundStyle(isSelected ? palette.strong.color : palette.onPrimary)
                .padding(.horizontal, 4)
                .frame(minWidth: 15, minHeight: 15)
                .background(isSelected ? palette.strong.text : palette.primary, in: Capsule())
                // A gap around it, in the colour of what is behind.
                .padding(1.5)
                .background(isSelected ? palette.strong.color : glass?.theme.surfaceContainerHigh ?? palette.surfaceContainerHigh, in: Capsule())
                .fixedSize()
                .offset(x: 7, y: -7)
                .transition(PixelMotion.pop(0.2))
        }
    }
}

// MARK: - The phone's pill

/// Beside the bar: `Cable · 82%`, `Wi-Fi · 82%`, `Connecting…` or `Not connected`. A click opens the phone's panel,
/// where Disconnect is; the pill itself never ends anything.
struct PixelCompanionStatusPill: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette
    @State private var hovering = false
    @State private var isOpen = false

    private var isActive: Bool { env.tunnel.state == .active }
    /// A link that broke off a moment ago. Looking for a phone that is away goes on for hours: that is "Not connected".
    private var isConnecting: Bool { !isActive && env.homePage == .connected }

    var body: some View {
        // Battery presence comes with the app-wide store change; the level only re-renders the
        // label below (Task 11).
        let hasBattery = isActive && env.telemetry.battery != nil
        let label = isActive ? env.linkWay.name : isConnecting ? "Connecting…" : env.homePage == .loading ? "One moment…" : "Not connected"
        let icon = isActive ? env.linkWay.icon : "link_off"

        Button { isOpen.toggle() } label: {
            HStack(spacing: 8) {
                PixelPulseDot(
                    color: isActive ? palette.primary : (isConnecting ? palette.accent : palette.outline),
                    size: 8,
                    isPulsing: isConnecting
                )
                .frame(width: 12, height: 12)

                PixelIcon(icon, size: 16, isFilled: isActive, weight: .medium)
                    .foregroundStyle(isActive ? palette.primary : palette.onSurfaceVariant)
                    .id(icon)
                    .transition(PixelMotion.pop(0.5))

                Text(label)
                    .font(PixelTypography.labelLarge)
                    .foregroundStyle(palette.onSurface)
                    .lineLimit(1)
                    .fixedSize()

                Observing(env.telemetry.batteryModel) { model in
                    if isActive, let battery = model.battery.map({ Int($0.levelPct) }) {
                        Text("·")
                            .font(PixelTypography.labelLarge)
                            .foregroundStyle(palette.outline)
                            .accessibilityHidden(true)
                        Text(PhoneLine.percent(battery))
                            .font(PixelTypography.numeric(13, weight: .semibold))
                            .foregroundStyle(palette.onSurface)
                            .pixelNumericTransition(value: battery)
                            .fixedSize()
                    }
                }
            }
            .padding(.leading, 10)
            .padding(.trailing, 16)
            .frame(height: 56)
            .background {
                Capsule()
                    .fill(palette.onSurface.opacity(hovering ? 0.06 : 0))
                    .animation(PixelMotion.fastEffects, value: hovering)
            }
            .pixelFloatingCapsule(palette: palette)
            .contentShape(Capsule())
            .animation(PixelMotion.defaultSpatial, value: label)
            .animation(PixelMotion.defaultSpatial, value: hasBattery)
        }
        .buttonStyle(PixelTactileButtonStyle(pressedScale: 0.94, haptic: true))
        .onHover { hovering = $0 }
        .contextMenu { PhonePillMenu() }
        .popover(isPresented: $isOpen, arrowEdge: .top) {
            PhoneListView { isOpen = false }
                .environmentObject(env)
                .modifier(SolidInGlass())
        }
        .help("\(env.phoneInUse): connection, other phones, Disconnect")
        .accessibilityHint("Opens the phone's panel")
    }
}

// MARK: - Floating capsule surface

extension View {
    /// `surfaceContainerHigh` capsule with a 1px `outlineVariant` stroke and soft tonal elevation.
    func pixelFloatingCapsule(palette: PixelPalette) -> some View {
        background { FloatingCapsuleFill(palette: palette) }
        .overlay {
            Capsule()
                .strokeBorder(palette.outlineVariant.opacity(0.28), lineWidth: 1)
        }
    }
}

private struct FloatingCapsuleFill: View {
    @Environment(\.pixelGlass) private var glass
    let palette: PixelPalette

    var body: some View {
        if glass == nil {
            Capsule()
                .fill(palette.surfaceContainerHigh)
                .shadow(color: Color.black.opacity(palette.isDark ? 0.36 : 0.14), radius: 16, x: 0, y: 6)
                .shadow(color: Color.black.opacity(palette.isDark ? 0.20 : 0.06), radius: 2, x: 0, y: 1)
        } else {
            // Glass has its own shadow; one of a see-through fill would show inside it.
            PixelSurfaceFill(palette.surfaceContainerHigh, in: Capsule())
        }
    }
}

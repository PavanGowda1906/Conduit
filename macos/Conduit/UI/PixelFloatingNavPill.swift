import ConduitHelpers
import SwiftUI

/// Layout constants shared by the Workspace screens so content clears the floating pill.
enum PixelLayout {
    /// Bottom inset that keeps cards, lists and FABs clear of the floating navigation pill
    /// (18pt margin + 56pt capsule + breathing room).
    static let floatingNavClearance: CGFloat = 88
}

/// Floating Material 3 Expressive capsule navigation bar plus the detached companion status pill.
struct PixelFloatingNavPill: View {
    @Environment(\.pixelPalette) private var palette

    let selection: WorkspaceView.Section
    let alertCount: Int
    let onSelect: (WorkspaceView.Section) -> Void

    @Namespace private var namespace
    /// Tooltips show each section's current shortcut (the Go menu performs it).
    @ObservedObject private var shortcuts = ShortcutStore.shared

    var body: some View {
        HStack(spacing: 10) {
            HStack(spacing: 4) {
                ForEach(WorkspaceView.Section.allCases) { item in
                    PixelNavDestination(
                        item: item,
                        shortcut: shortcuts.combo(for: item.shortcutAction)?.displayString,
                        isSelected: selection == item,
                        badgeCount: item == .alerts ? alertCount : 0,
                        namespace: namespace
                    ) {
                        onSelect(item)
                    }
                }
            }
            .padding(6)
            .pixelFloatingCapsule(palette: palette)
            .animation(PixelMotion.defaultSpatial, value: selection)

            PixelCompanionStatusPill()
        }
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
    let namespace: Namespace.ID
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                PixelMorphIcon(item.icon, size: 20, isFilled: isSelected, weight: .medium)
                if isSelected {
                    Text(item.rawValue)
                        .font(PixelTypography.labelLarge)
                        .lineLimit(1)
                        .fixedSize()
                        .transition(.scale(scale: 0.6, anchor: .leading).combined(with: .opacity))
                }
            }
            .foregroundStyle(isSelected ? palette.onPrimaryContainer : palette.onSurfaceVariant)
            .padding(.horizontal, isSelected ? 16 : 0)
            .frame(minWidth: 44)
            .frame(height: 44)
            .background {
                if isSelected {
                    Capsule()
                        .fill(palette.primaryContainer)
                        .matchedGeometryEffect(id: "pixel.nav.active", in: namespace)
                } else {
                    Circle()
                        .fill(palette.onSurface.opacity(hovering ? 0.08 : 0))
                        .animation(PixelMotion.fastEffects, value: hovering)
                }
            }
            .overlay(alignment: .topTrailing) {
                if badgeCount > 0 {
                    Text(badgeCount > 99 ? "99+" : "\(badgeCount)")
                        .font(PixelTypography.numeric(10, weight: .bold))
                        .pixelNumericTransition(value: badgeCount)
                        .foregroundStyle(palette.onPrimary)
                        .padding(.horizontal, 5)
                        .frame(minWidth: 18, minHeight: 18)
                        .background(palette.primary, in: Capsule())
                        .overlay(Capsule().strokeBorder(glass?.theme.surfaceContainerHigh ?? palette.surfaceContainerHigh, lineWidth: 1.5))
                        .offset(x: isSelected ? 4 : 2, y: -2)
                        .transition(.scale(scale: 0.2).combined(with: .opacity))
                }
            }
            .animation(PixelMotion.fastSpatial, value: badgeCount > 0)
            .contentShape(Capsule())
        }
        .buttonStyle(PixelTactileButtonStyle(pressedScale: 0.94, haptic: true))
        .onHover { hovering = $0 }
        .help(shortcut.map { "\(item.rawValue) (\($0))" } ?? item.rawValue)
        .accessibilityLabel(item.rawValue)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }
}

// MARK: - Companion Status Pill

/// Compact capsule beside the nav pill: live connection dot + `USB · 88%`, `Wi-Fi · 88%`, or
/// `Offline`. Click toggles Connect / Disconnect, or opens QR pairing for an unpaired Mac.
struct PixelCompanionStatusPill: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette
    @State private var hovering = false

    private var state: ConnState { env.tunnel.state }
    private var isActive: Bool { state == .active }
    private var isConnecting: Bool { state != .active && state != .disconnected }

    private var routeLabel: String {
        if isActive { return env.tunnel.routeShortName }
        if isConnecting { return "Connecting" }
        return "Offline"
    }

    private var routeIcon: String {
        if isActive { return env.tunnel.routeIconName }
        return "link_off"
    }

    private var needsPairing: Bool {
        state == .disconnected && env.pairing.isMetadataLoaded && !env.pairing.isPaired && !env.tunnel.usbAdbAttached
    }

    var body: some View {
        // Battery presence comes with the app-wide store change; the level only re-renders the
        // label below (Task 11).
        let hasBattery = isActive && env.telemetry.battery != nil

        Button(action: toggle) {
            HStack(spacing: 8) {
                PixelPulseDot(
                    color: isActive ? palette.primary : (isConnecting ? palette.primaryContainer : palette.outline),
                    size: 8,
                    isPulsing: isConnecting
                )
                .frame(width: 12, height: 12)

                PixelIcon(routeIcon, size: 16, isFilled: isActive, weight: .medium)
                    .foregroundStyle(isActive ? palette.primary : palette.onSurfaceVariant)
                    .id(routeIcon)
                    .transition(.scale(scale: 0.5).combined(with: .opacity))

                Text(routeLabel)
                    .font(PixelTypography.labelLarge)
                    .foregroundStyle(palette.onSurface)
                    .lineLimit(1)
                    .fixedSize()

                Observing(env.telemetry.batteryModel) { model in
                    if isActive, let battery = model.battery.map({ Int($0.levelPct) }) {
                        Text("·")
                            .font(PixelTypography.labelLarge)
                            .foregroundStyle(palette.outline)
                        Text("\(battery)%")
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
            .animation(PixelMotion.defaultSpatial, value: routeLabel)
            .animation(PixelMotion.defaultSpatial, value: hasBattery)
        }
        .buttonStyle(PixelTactileButtonStyle(pressedScale: 0.94, haptic: true))
        .onHover { hovering = $0 }
        .contextMenu { PhonePillMenu() }
        .help(helpText)
    }

    private var helpText: String {
        if needsPairing { return "Pair your phone via QR" }
        if state == .disconnected { return "Connect to your phone" }
        return "Disconnect from your phone"
    }

    private func toggle() {
        if needsPairing {
            env.pairing.presentQrPairing()
        } else if state == .disconnected {
            env.tunnel.connect()
        } else {
            env.tunnel.disconnect()
        }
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

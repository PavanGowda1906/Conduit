import ConduitHelpers
import ConduitScrcpy
import SwiftUI

/// The Game Mode switch among the Mirror's switches.
struct GameModeRow: View {
    @ObservedObject var gameMode: GameModeController
    /// The Mirror's switches for the next start.
    let options: ScrcpyScreenOptions
    @Environment(\.pixelPalette) private var palette

    var body: some View {
        PixelGroupRow(position: .middle, baseColor: palette.surfaceContainer, padding: EdgeInsets(top: 12, leading: 14, bottom: 12, trailing: 14)) {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Game Mode")
                        .font(PixelTypography.labelLarge)
                        .foregroundStyle(palette.onSurface)
                    Text(subtitle)
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.onSurfaceVariant)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer()
                PixelSwitch(isOn: Binding(get: { gameMode.isOn }, set: { gameMode.set($0) }))
                    .disabled(gameMode.isSwitching)
            }
        }
    }

    private var subtitle: String {
        guard gameMode.isOn else {
            return "For games that take a mouse and keyboard; many phone games take only touch or a controller. Locks the pointer in the window. A running mirror may restart"
        }
        if let problem = gameMode.problem(with: options) { return problem }
        guard let combo = ShortcutStore.shared.combo(for: .mirrorGameMode) else { return GameModeController.howToLeave }
        return GameModeController.howToLeave + " \(combo.displayString) ends Game Mode."
    }
}

/// The measured numbers of a running window; takes no room while they are off or not known yet.
struct StreamNumbersLine: View {
    @ObservedObject var meter: StreamMeterController
    let key: ScrcpySessionKey
    @Environment(\.pixelPalette) private var palette
    @Environment(\.pixelMotion) private var motion

    var body: some View {
        ZStack(alignment: .leading) {
            if let line = meter.lines[key] {
                Text(line)
                    .font(PixelTypography.numeric(11, weight: .medium))
                    .foregroundStyle(palette.primary)
                    .help("Pictures per second, bit rate and route, measured on this Mac")
            }
        }
        .task(id: meter.isWanted && motion.isWindowVisible) {
            guard meter.isWanted, motion.isWindowVisible else { return }
            await meter.measure(key)
        }
    }
}

/// Settings: controllers and stream numbers.
struct MirrorPreferencesSection: View {
    @ObservedObject var gameMode: GameModeController
    @ObservedObject var meter: StreamMeterController
    @ObservedObject var link: LinkQualityController
    @ObservedObject var mouse: TrueMouseController
    @AppStorage(DefaultsKey.mirrorStartOnOpen.rawValue) private var startsOnOpen = false
    @Environment(\.pixelPalette) private var palette

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("MIRROR")
                .font(PixelTypography.labelSmall)
                .foregroundStyle(palette.onSurfaceVariant)
            PixelSegmentedGroup {
                row("Start When I Open Mirror", subtitle: "The phone's screen opens with the Mirror & Camera page, over USB or Wireless scrcpy",
                    icon: "screen_share", position: .first, isOn: $startsOnOpen)
                row("Game Controllers", subtitle: "A controller connected to this Mac also works on the phone while a window of the phone is in front. App Windows, PC Mode and Flex Display need Android 15. Counts from a window's next start",
                    icon: "sports_esports", position: .middle, isOn: $gameMode.passesControllers)
                if link.isAvailable {
                    row("Follow the Connection", subtitle: "Over Wi-Fi the Mirror gets a lighter picture while the connection can't keep up, and the better one later. Each time its window closes and opens again. Counts from the next start",
                        icon: "wifi", position: .middle, isOn: $link.isWanted)
                }
                if mouse.isAvailable {
                    row("Mouse Instead of Touch", subtitle: "Dragging selects text, as with a mouse at the phone. Off, or with a rotation lock: dragging scrolls, as a finger does",
                        icon: "mouse", position: .middle, isOn: $mouse.isWantedInMirror)
                }
                row("Show Stream Numbers", subtitle: "Frame rate, bit rate and route of a running Mirror or PC Mode, on Mirror & Camera. The frame rate counts from the next start",
                    icon: "speed", position: .last, isOn: $meter.isWanted)
            }
        }
    }

    private func row(_ title: String, subtitle: String, icon: String, position: PixelSegmentPosition, isOn: Binding<Bool>) -> some View {
        SettingsSwitchRow(title: title, subtitle: subtitle, icon: icon, position: position, isOn: isOn)
    }
}

/// In Settings › PC Mode.
struct TrueMouseRow: View {
    @ObservedObject var mouse: TrueMouseController

    var body: some View {
        SettingsSwitchRow(title: "True Mouse", subtitle: "Dragging selects text in PC Mode, App Windows and Flex Display, and apps see Ctrl and Shift with a click. Off: dragging scrolls, as a finger does",
                          icon: "mouse", position: .middle, isOn: $mouse.isWantedInPcMode)
    }
}

private struct SettingsSwitchRow: View {
    let title: String
    let subtitle: String
    let icon: String
    let position: PixelSegmentPosition
    let isOn: Binding<Bool>
    @Environment(\.pixelPalette) private var palette

    var body: some View {
        PixelGroupRow(position: position) {
            HStack(spacing: 14) {
                ZStack {
                    Circle()
                        .fill(palette.surfaceContainerLow)
                        .frame(width: 40, height: 40)
                    PixelIcon(icon, size: 19, isFilled: isOn.wrappedValue)
                        .foregroundStyle(isOn.wrappedValue ? palette.primary : palette.onSurfaceVariant)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .font(PixelTypography.titleMedium)
                        .foregroundStyle(palette.onSurface)
                    Text(subtitle)
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
                Spacer()
                PixelSwitch(isOn: isOn)
            }
        }
        .settingsRow(title)
    }
}

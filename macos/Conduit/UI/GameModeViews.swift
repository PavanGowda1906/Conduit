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
                    Text("Game mode")
                        .font(PixelTypography.labelLarge)
                        .foregroundStyle(palette.onSurface)
                    Text(subtitle)
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.onSurfaceVariant)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer()
                PixelSwitch("Game mode", isOn: Binding(get: { gameMode.isOn }, set: { gameMode.set($0) }))
                    .disabled(gameMode.isSwitching)
            }
        }
    }

    private var subtitle: String {
        guard gameMode.isOn else {
            return "For games that take a mouse and keyboard; many take only touch or a controller. Keeps the pointer in the window, which may open again for this"
        }
        if let problem = gameMode.problem(with: options) { return problem }
        guard let combo = ShortcutStore.shared.combo(for: .mirrorGameMode) else { return GameModeController.howToLeave }
        return GameModeController.howToLeave + " \(combo.displayString) ends it."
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
    @AppStorage(DefaultsKey.mirrorWhenAppOpens.rawValue) private var startsWithApp = false
    @AppStorage(DefaultsKey.mirrorStartOnOpen.rawValue) private var startsOnOpen = false
    @Environment(\.pixelPalette) private var palette

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Phone screen")
                .font(PixelTypography.labelLarge)
                .foregroundStyle(palette.onSurfaceVariant)
                .accessibilityAddTraits(.isHeader)
            PixelSegmentedGroup {
                row("Turn on Mirror when app opens", subtitle: "Open Conduit, and the phone's screen comes by itself once the phone is connected. Also after you log in, if Conduit opens then",
                    icon: "smartphone", position: .first, isOn: $startsWithApp)
                row("Start with the Mirror page", subtitle: "The phone's screen opens as soon as you go to that page",
                    icon: "open_in_new", position: .middle, isOn: $startsOnOpen)
                row("Game controllers", subtitle: "One connected to this Mac also works on the phone while a window of the phone is in front. App windows, PC Mode and Flex Display need Android 15. Works from the next window you open",
                    icon: "sports_esports", position: .middle, isOn: $gameMode.passesControllers)
                if link.isAvailable {
                    row("Follow the connection", subtitle: "Over Wi-Fi the picture gets lighter while the connection can't keep up, and better again later. Each time its window closes and opens again. Works from the next time you open it",
                        icon: "wifi", position: .middle, isOn: $link.isWanted)
                }
                if mouse.isAvailable {
                    row("Mouse drag selects text", subtitle: "As with a mouse at the phone. Off, or with a fixed rotation: dragging scrolls, as a finger does",
                        icon: "mouse", position: .middle, isOn: $mouse.isWantedInMirror)
                }
                row("Show frame rate", subtitle: "Pictures per second and bit rate of the phone's screen and PC Mode, on the Mirror page. Works from the next time you open them",
                    icon: "speed", position: .last, isOn: $meter.isWanted)
            }
        }
    }

    private func row(_ title: String, subtitle: String, icon: String, position: PixelSegmentPosition, isOn: Binding<Bool>) -> some View {
        SettingsSwitchRow(title: title, subtitle: subtitle, icon: icon, position: position, isOn: isOn)
    }
}

/// In Settings › Mirror and PC Mode.
struct TrueMouseRow: View {
    @ObservedObject var mouse: TrueMouseController

    var body: some View {
        SettingsSwitchRow(title: "Mouse drag selects text in PC Mode", subtitle: "Also in app windows and with Flex Display, and apps see Ctrl and Shift with a click. Off: dragging scrolls, as a finger does",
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
                PixelSwitch(title, isOn: isOn)
            }
        }
        .settingsRow(title)
    }
}

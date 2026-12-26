import ConduitHelpers
import SwiftUI

/// Where the phone's sound plays, as in Control Center: click it and pick the phone or this Mac.
struct SoundOutputButton: View {
    @ObservedObject var sound: PhoneSoundController
    let phoneName: String
    let ink: NowPlayingCard.Ink
    @State private var isOpen = false
    @State private var hovering = false

    var body: some View {
        let isOnMac = sound.output == .mac
        Button { isOpen.toggle() } label: {
            Image(systemName: "airplayaudio")
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(isOnMac ? ink.selectedText : ink.text)
                .frame(width: 28, height: 28)
                .background(isOnMac ? ink.text : hovering ? ink.buttonHover : ink.chip, in: Circle())
                .contentShape(Circle())
        }
        .buttonStyle(PixelTactileButtonStyle(focusShape: .circle))
        .onHover { hovering = $0 }
        .animation(PixelMotion.fastEffects, value: hovering)
        .animation(PixelMotion.defaultEffects, value: isOnMac)
        .help("Sound output")
        .accessibilityLabel("Sound output")
        .accessibilityValue(isOnMac ? "This Mac" : phoneName)
        .popover(isPresented: $isOpen, arrowEdge: .bottom) {
            SoundOutputPicker(sound: sound, phoneName: phoneName) { isOpen = false }
                .modifier(SolidInGlass())
        }
    }
}

private struct SoundOutputPicker: View {
    @Environment(\.pixelPalette) private var palette
    @ObservedObject var sound: PhoneSoundController
    let phoneName: String
    let close: () -> Void
    @State private var macOutput: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("Play the phone's sound on")
                .font(PixelTypography.labelMedium)
                .foregroundStyle(palette.onSurfaceVariant)
                .padding(.horizontal, 10)
                .padding(.vertical, 4)
            // A window that was opened with its own sound keeps it until it closes.
            SoundOutputRow(icon: "smartphone", name: phoneName, detail: "The phone itself", isOn: sound.output == .phone) {
                pick(.phone)
            }
            .disabled(sound.isCarried)
            SoundOutputRow(icon: "laptop_mac", name: "This Mac", detail: macOutput ?? " ", isOn: sound.output == .mac) {
                pick(.mac)
            }
            .disabled(sound.output == .phone && !sound.isAvailable)
            if let note {
                Text(note)
                    .font(PixelTypography.labelSmall)
                    .foregroundStyle(palette.onSurfaceVariant)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 6)
            }
        }
        .padding(8)
        .frame(width: 264)
        .background(palette.surfaceContainerHigh)
        .task {
            macOutput = await Task.detached { PhoneSoundController.macOutputName() }.value
        }
    }

    private var note: String? {
        if sound.isCarried { return "An open phone window plays the sound here until you close it." }
        if sound.output == .phone, !sound.isAvailable { return "This Mac needs USB or Wireless scrcpy for the phone's sound." }
        return nil
    }

    private func pick(_ output: PhoneSound.Output) {
        if sound.output != output { sound.choose(output) }
        close()
    }
}

private struct SoundOutputRow: View {
    @Environment(\.pixelPalette) private var palette
    @Environment(\.isEnabled) private var isEnabled
    @State private var hovering = false
    let icon: String
    let name: String
    let detail: String
    let isOn: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 12) {
                PixelIcon(icon, size: 18, isFilled: isOn)
                    .foregroundStyle(isOn ? palette.onPrimaryContainer : palette.onSurface)
                    .frame(width: 34, height: 34)
                    .background(isOn ? palette.primaryContainer : palette.surfaceContainerHighest, in: Circle())
                VStack(alignment: .leading, spacing: 1) {
                    Text(name)
                        .font(PixelTypography.labelLarge)
                        .foregroundStyle(palette.onSurface)
                    Text(detail)
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
                .lineLimit(1)
                Spacer(minLength: 0)
                if isOn {
                    PixelIcon("check", size: 18)
                        .foregroundStyle(palette.primary)
                }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 7)
            .background(hovering && isEnabled ? palette.surfaceContainerHighest : .clear,
                        in: RoundedRectangle(cornerRadius: 14, style: .continuous))
            .contentShape(Rectangle())
        }
        .buttonStyle(PixelTactileButtonStyle())
        .opacity(isEnabled ? 1 : 0.45)
        .onHover { hovering = $0 }
        .animation(PixelMotion.fastEffects, value: hovering)
        .accessibilityLabel(name)
        .accessibilityValue(detail)
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }
}

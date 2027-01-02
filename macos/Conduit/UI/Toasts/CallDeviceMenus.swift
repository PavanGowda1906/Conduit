import ConduitHelpers
import SwiftUI

/// Which microphone and which speakers of this Mac a call uses: in the call and in Settings. A choice counts at once, and for later calls.
struct CallDeviceMenus: View {
    @ObservedObject var devices: CallDevices

    var body: some View {
        HStack(spacing: 8) {
            CallDeviceMenu(title: "Microphone", icon: "mic", choice: devices.microphones) { devices.listen(with: $0) }
            CallDeviceMenu(title: "Speaker", icon: "volume_up", choice: devices.speakers) { devices.play(on: $0) }
        }
        .onAppear { devices.start() }
    }
}

private struct CallDeviceMenu: View {
    @Environment(\.pixelPalette) private var palette
    let title: String
    let icon: String
    let choice: SoundDeviceChoice
    let choose: (SoundDevice?) -> Void
    @State private var isHovered = false

    var body: some View {
        Menu {
            item(choice.usualTitle, isOn: choice.wanted == nil, nil)
            Divider()
            ForEach(choice.all) { item($0.name, isOn: $0.id == choice.wanted?.id, $0) }
            if let missing = choice.missingTitle {
                Toggle(missing, isOn: .constant(true)).disabled(true)
            }
        } label: {
            HStack(spacing: 8) {
                PixelIcon(icon, size: 18, isFilled: true)
                VStack(alignment: .leading, spacing: 1) {
                    Text(title)
                        .font(PixelFonts.uiFont(size: 11, weight: .regular))
                        .foregroundStyle(palette.onSurfaceVariant)
                    Text(choice.short)
                        .font(PixelFonts.uiFont(size: 12.5, weight: .semibold))
                }
                .lineLimit(1)
                Spacer(minLength: 0)
                PixelIcon("expand_more", size: 16)
                    .foregroundStyle(palette.onSurfaceVariant)
            }
            .foregroundStyle(palette.onSurface)
            .padding(.leading, 12)
            .padding(.trailing, 8)
            .frame(maxWidth: .infinity)
            .frame(height: 46)
            .background(palette.onSurface.opacity(isHovered ? 0.17 : 0.10), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
            .contentShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .onHover { isHovered = $0 }
        .animation(PixelMotion.fastEffects, value: isHovered)
        .help(choice.name)
        .accessibilityLabel("\(title): \(choice.name)")
    }

    private func item(_ name: String, isOn: Bool, _ device: SoundDevice?) -> some View {
        Toggle(name, isOn: Binding(get: { isOn }, set: { if $0 { choose(device) } }))
    }
}

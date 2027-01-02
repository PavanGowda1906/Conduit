import AppKit
import SwiftUI

/// "Send URL / File to Phone": paste an http(s) link or pick a file. Both travel over the
/// encrypted tunnel (USB or Wi-Fi); the phone shows a notification that opens the item.
struct SendToPhoneSheet: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette
    @Environment(\.dismiss) private var dismiss
    @State private var link = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(spacing: 12) {
                ZStack {
                    Circle().fill(palette.primaryContainer).frame(width: 40, height: 40)
                    PixelIcon("upload_file", size: 20, isFilled: true)
                        .foregroundStyle(palette.onPrimaryContainer)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text("Send to phone")
                        .font(PixelTypography.titleMedium)
                        .foregroundStyle(palette.onSurface)
                    Text("Links open from a notification. Files land in Download/Conduit.")
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
            }

            HStack(spacing: 10) {
                TextField("https://…", text: $link)
                    .textFieldStyle(.plain)
                    .font(PixelTypography.bodyMedium)
                    .foregroundStyle(palette.onSurface)
                    .padding(.horizontal, 14)
                    .frame(height: 38)
                    .background(palette.surfaceContainerLow, in: Capsule())
                    .onSubmit(sendLink)
                PixelPillButton("Send Link", icon: "link", role: .primary, height: 38) { sendLink() }
                    .disabled(link.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || env.handoff.isSending)
            }

            HStack(spacing: 10) {
                PixelPillButton("Choose File…", icon: "upload_file", role: .surface, height: 38) { chooseFile() }
                    .disabled(env.handoff.isSending)
                Text("or drop a file on the Home screen")
                    .font(PixelTypography.labelMedium)
                    .foregroundStyle(palette.onSurfaceVariant)
                Spacer()
                PixelPillButton("Close", role: .surface, height: 38) { dismiss() }
            }

            if let line = env.handoff.statusLine {
                Text(line)
                    .font(PixelTypography.labelMedium)
                    .foregroundStyle(palette.onSurfaceVariant)
            }
        }
        .padding(24)
        .frame(width: 480)
        .background(palette.surfaceContainerHigh)
    }

    private func sendLink() {
        let value = link
        Task {
            if await env.handoff.sendURL(value) { link = "" }
        }
    }

    private func chooseFile() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        panel.prompt = "Send"
        let phone = env.pairing.pairedPeerId
        Task {
            guard await Dialogs.choose(panel, on: .workspace), let url = panel.url else { return }
            // Conduit can switch to another phone by itself meanwhile.
            guard phone == env.pairing.pairedPeerId else { return env.handoff.say(FileBrowserStore.otherPhone) }
            await env.handoff.sendFile(url)
        }
    }
}

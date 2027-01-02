import ConduitHelpers
import SwiftUI

/// "Call a number": it closes by itself once the phone has the call, which then shows like any other.
struct CallNumberSheet: View {
    @ObservedObject var starter: CallStarter
    @Environment(\.pixelPalette) private var palette
    @Environment(\.dismiss) private var dismiss
    @FocusState private var isTyping: Bool

    var body: some View {
        let number = PhoneNumber(starter.text)
        VStack(alignment: .leading, spacing: 16) {
            HStack(spacing: 12) {
                ZStack {
                    Circle().fill(palette.primaryContainer).frame(width: 40, height: 40)
                    PixelIcon("call", size: 20, isFilled: true)
                        .foregroundStyle(palette.onPrimaryContainer)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text(OwnCall.title)
                        .font(PixelTypography.titleMedium)
                        .foregroundStyle(palette.onSurface)
                    Text(OwnCall.detail)
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
            }

            TextField("Phone number", text: $starter.text)
                .textFieldStyle(.plain)
                .font(PixelTypography.titleMedium)
                .foregroundStyle(palette.onSurface)
                .padding(.horizontal, 16)
                .frame(height: 44)
                .background(palette.surfaceContainerLow, in: Capsule())
                .focused($isTyping)
                .disabled(starter.isBusy)
                .onSubmit(call)
                .onChange(of: starter.text) { _ in starter.forgetStatus() }

            if let status = starter.status {
                ToastStatusLine(status: status, lines: 4)
            }

            HStack(spacing: 10) {
                Spacer()
                PixelPillButton("Close", role: .surface, height: 38) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                PixelPillButton("Call", icon: "call", role: .primary, height: 38, action: call)
                    .disabled(number == nil || starter.isBusy)
            }
        }
        .padding(24)
        .frame(width: 420)
        .background(palette.surfaceContainerHigh)
        .onAppear { isTyping = true }
        .onDisappear {
            starter.forgetStatus()
            if !starter.isBusy { starter.text = "" }
        }
        .onChange(of: starter.own.isUp) { if $0 { dismiss() } }
    }

    private func call() {
        guard let number = PhoneNumber(starter.text) else { return NSSound.beep() }
        starter.call(number)
    }
}

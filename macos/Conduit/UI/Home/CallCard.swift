import ConduitHelpers
import SwiftUI

/// The call that is ringing or running, on Home: everything the call panel has, also after that was closed.
struct CallCard: View {
    @Environment(\.pixelPalette) private var palette
    @EnvironmentObject private var env: AppEnvironment
    let call: CallInfo
    @ObservedObject var here: CallSoundController
    @State private var status: ToastStatus?

    private var rings: Bool { call.phase == .ringing && call.isIncoming }

    var body: some View {
        PixelCard(radius: 24, padding: 18, surfaceColor: palette.surfaceContainerHigh) {
            VStack(alignment: .leading, spacing: 14) {
                HStack(spacing: 14) {
                    ZStack {
                        Circle()
                            .fill(palette.primaryContainer)
                            .frame(width: 44, height: 44)
                        PixelIcon(call.phase == .ringing ? "phone_in_talk" : "call", size: 22, isFilled: true)
                            .foregroundStyle(palette.onPrimaryContainer)
                    }

                    VStack(alignment: .leading, spacing: 2) {
                        let state = call.phase == .ringing ? (call.isIncoming ? "Incoming call" : "Outgoing call") : "Call in progress"
                        Text(env.caller ?? state)
                            .font(PixelTypography.titleMedium)
                            .foregroundStyle(palette.onSurface)
                            .lineLimit(1)
                        if call.phase == .offHook, let started = env.telemetry.callStarted {
                            CallTimeLine(started: started, buttons: buttons, detail: call.canControl ? env.phoneName ?? "your phone" : "End it on the phone",
                                         sound: here.sound)
                        } else {
                            let todo = call.canControl ? (rings ? "Answer or decline it here" : "End it here or on the phone") : "Take it on the phone"
                            Text(env.caller == nil ? todo : "\(state) · \(todo)")
                                .font(PixelTypography.bodyMedium)
                                .foregroundStyle(palette.onSurfaceVariant)
                        }
                    }

                    Spacer()

                    if call.canControl {
                        if rings {
                            PixelPillButton("Answer", icon: "call", role: .primary, height: 36) { env.telemetry.answerCall() }
                        }
                        PixelPillButton(rings ? "Decline" : "End", icon: "call_end", role: .destructive, height: 36) { env.telemetry.endCall() }
                    }
                }
                if call.phase == .offHook, let buttons {
                    CallButtonRow(buttons: here.sound.buttons(buttons) ?? buttons, run: here.runs { env.telemetry.callCommand($0) }, allowMore: allowMore)
                        .frame(maxWidth: 520)
                }
                if call.phase == .offHook || here.sound.isActive { CallSoundRow(here: here).frame(maxWidth: 520, alignment: .leading) }
                if let status { ToastStatusLine(status: status) }
            }
        }
    }

    private var buttons: CallButtons? { env.telemetry.callControls.map(CallButtons.init) }

    private func allowMore() {
        status = .working("Asking the phone…")
        Task {
            let trouble = await PhoneSetupController.allowCallHandover()
            status = trouble.map { .problem($0) } ?? .done(CallHandover.done)
        }
    }
}

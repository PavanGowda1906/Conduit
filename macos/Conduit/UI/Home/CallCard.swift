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
                        if let initials = CallPopup.initials(of: env.caller) {
                            Text(initials)
                                .font(PixelFonts.uiFont(size: initials.count > 1 ? 16 : 20, weight: .bold))
                                .foregroundStyle(palette.onPrimaryContainer)
                        } else {
                            PixelIcon(call.phase == .ringing ? "call" : "phone_in_talk", size: 22, isFilled: true)
                                .foregroundStyle(palette.onPrimaryContainer)
                        }
                    }
                    .accessibilityHidden(true)

                    VStack(alignment: .leading, spacing: 2) {
                        let state = call.phase == .ringing ? (call.isIncoming ? "Incoming call" : "Outgoing call") : "On a call"
                        CallTitle(title: env.caller ?? state, font: PixelTypography.titleMedium, sound: here.sound)
                        if call.phase == .offHook, let started = env.telemetry.callStarted {
                            CallTimeLine(started: started, buttons: buttons, detail: call.canControl ? env.phoneName ?? "your phone" : "End it on the phone",
                                         ends: call.canControl, sound: here.sound)
                        } else {
                            let todo = call.canControl ? (rings ? "Answer or decline it here" : "End it here or on the phone") : "Take it on the phone"
                            Text(env.caller == nil ? todo : "\(state) · \(todo)")
                                .font(PixelTypography.bodyMedium)
                                .foregroundStyle(palette.onSurfaceVariant)
                        }
                    }

                    Spacer()

                    if call.canControl {
                        ToastButton(title: rings ? "Decline" : "End", icon: "call_end", role: .bad, height: 36) { env.telemetry.endCall() }
                        if rings {
                            ToastButton(title: "Answer", icon: "call", role: .good, height: 36) { env.telemetry.answerCall() }
                        }
                    }
                }
                if call.phase == .offHook || here.sound.isActive {
                    CallControls(buttons: call.phase == .offHook ? buttons : nil, here: here, isWide: true,
                                 run: { env.telemetry.callCommand($0) }, allowMore: allowMore)
                    CallStatusLines(own: status, here: here)
                }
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

import AppKit
import ConduitHelpers

/// The panel with Answer and Decline while a call rings, also with the window closed. It stays until the
/// ringing ends or the user closes it. Who is calling stands in the call's alert (`AppEnvironment.caller`).
@MainActor
final class CallToastController {
    private let environment: AppEnvironment
    private var keeper = CallPopupKeeper()
    private var panel: HandoffToastPanel?

    init(environment: AppEnvironment) {
        self.environment = environment
    }

    /// After every change of the app's state.
    func update() {
        let env = environment
        let call = env.tunnel.state == .active ? env.telemetry.call : nil
        let popup = CallMenu.isWanted() ? CallPopup(call, phone: env.phoneName, caller: env.caller) : nil
        env.notifications.callIsShown = popup != nil
        switch keeper.update(popup, isLive: call != nil) {
        case .none: break
        case .hide: hide()
        case .show(let popup): show(popup)
        case .change(let popup): panel?.setContent(title: popup.title, detail: popup.detail)
        }
    }

    func hide() {
        panel?.hidePanel()
        panel = nil
    }

    private func show(_ popup: CallPopup) {
        hide()
        let panel = HandoffToastPanel(icon: "call", title: popup.title, detail: popup.detail)
        panel.staysUntilClosed = true
        panel.corner = .topCentre
        panel.onDidDismiss = { [weak self] in
            self?.keeper.close()
            self?.panel = nil
        }
        if popup.canControl {
            let telemetry = environment.telemetry
            panel.setButtons([
                .init(title: "Decline", style: .decline) { [weak panel] in
                    panel?.setBusy(true)
                    telemetry.endCall { panel?.finished($0) }
                },
                .init(title: "Answer", style: .answer) { [weak panel] in
                    panel?.setBusy(true)
                    telemetry.answerCall { panel?.finished($0) }
                },
            ])
        }
        self.panel = panel
        panel.show()
    }
}

private extension HandoffToastPanel {
    /// The call's state on the phone takes the panel away, not the answer to the button.
    func finished(_ error: String?) {
        setBusy(false)
        showStatus(error.map { .problem("Call control failed: \($0)") })
    }
}

private extension CallPopup {
    init?(_ call: CallInfo?, phone: String?, caller: String?) {
        guard let call else { return nil }
        self.init(phase: call.phase == .ringing ? .ringing : .idle, isIncoming: call.isIncoming, canControl: call.canControl,
                  isShared: call.supported && call.permissionGranted && call.enabled, phone: phone, caller: caller)
    }
}

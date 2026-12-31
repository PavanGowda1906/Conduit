import AppKit
import ConduitHelpers

/// The panel of a call that rang here, also with the window closed: Answer and Decline, then the clock and the call's
/// buttons until it ends or the user closes it. Who is calling stands in the call's alert (`AppEnvironment.caller`).
@MainActor
final class CallToastController {
    private let environment: AppEnvironment
    private var keeper = CallPopupKeeper()
    private var panel: CallPanel?

    init(environment: AppEnvironment) {
        self.environment = environment
    }

    /// After every change of the app's state.
    func update() {
        let env = environment
        let call = env.tunnel.state == .active ? env.telemetry.call : nil
        let isHeardHere = env.callSound.sound.isActive
        let popup = CallMenu.isWanted() ? CallPopup(call, phone: env.phoneName, caller: env.caller, isOurs: isHeardHere || env.callStarter.own.isUp) : nil
        env.notifications.callIsShown = popup != nil
        switch keeper.update(popup, isLive: call != nil, isHeardHere: isHeardHere) {
        case .none: break
        case .hide: hide()
        case .show(let popup): show(popup)
        case .change(let popup): panel?.change(popup)
        }
        panel?.model.buttons = env.telemetry.callControls.map(CallButtons.init)
        if let started = env.telemetry.callStarted { panel?.model.started = started }
    }

    func hide() {
        panel?.hidePanel()
        panel = nil
    }

    private func show(_ popup: CallPopup) {
        hide()
        let telemetry = environment.telemetry
        let model = CallPanelModel(popup)
        let panel = CallPanel(model, here: environment.callSound, actions: .init(
            answer: { [weak self] in self?.panel?.wait { telemetry.answerCall(done: $0) } },
            end: { [weak self] in self?.panel?.wait { telemetry.endCall(done: $0) } },
            allowMore: { [weak self] in self?.allowMore() },
            close: { [weak self] in self?.panel?.dismiss() },
            run: { [weak model] command in telemetry.callCommand(command) { model?.status = $0.map { .problem($0) } } }
        ))
        panel.onDidDismiss = { [weak self] in
            self?.keeper.close()
            self?.panel = nil
        }
        self.panel = panel
        panel.show()
    }

    private func allowMore() {
        guard let model = panel?.model, model.status != .working(Self.asking) else { return }
        model.status = .working(Self.asking)
        Task {
            let trouble = await PhoneSetupController.allowCallHandover()
            model.status = trouble.map { .problem($0) } ?? .done(CallHandover.done)
        }
    }

    private static let asking = "Asking the phone…"
}

/// At the top of the screen, clear of every other toast.
@MainActor
final class CallPanel: ConduitToastPanel {
    let model: CallPanelModel
    private static let margin: CGFloat = 14
    private static let slide = CGVector(dx: 0, dy: 14)

    init(_ model: CallPanelModel, here: CallSoundController, actions: CallPanelView.Actions) {
        self.model = model
        PixelFonts.registerIfNeeded()
        super.init(contentRect: NSRect(x: 0, y: 0, width: ToastMetrics.width, height: 100))
        appearance = PixelThemeStore.shared.nsAppearance
        show(card: CallPanelView(model: model, here: here, actions: actions))
        place = { [weak self] in
            guard let self else { return }
            self.move(to: self.target)
        }
    }

    override var canBecomeKey: Bool { false }

    /// It goes with the call, or when the user closes it.
    override var canAutoDismiss: Bool { false }

    override func hoverChanged(_ inside: Bool) {
        model.isHovered = inside
        super.hoverChanged(inside)
    }

    func change(_ popup: CallPopup) {
        // What was said about ringing doesn't hold for talking.
        if model.popup.isTalking != popup.isTalking { model.status = nil }
        model.popup = popup
    }

    /// The call's state on the phone takes the panel further, not the answer to the button.
    func wait(for work: (@escaping (String?) -> Void) -> Void) {
        model.isBusy = true
        work { [model] error in
            model.isBusy = false
            model.status = error.map { .problem("Call control failed: \($0)") }
        }
    }

    func show() {
        markShown()
        fitCard()
        setFrame(target, display: true)
        orderFrontRegardless()
        PixelPanelMotion.springIn(self, offset: Self.slide, scale: 0.95)
    }

    override func hideAnimated() {
        guard isVisible else { return }
        PixelPanelMotion.springOut(self, offset: Self.slide, scale: 0.96) {
            // Strong capture: the owner drops its reference right away; keep alive until hidden.
            self.orderOut(nil)
        }
    }

    private var target: NSRect {
        guard let visible = (NSScreen.main ?? NSScreen.screens.first)?.visibleFrame else { return frame }
        return NSRect(origin: NSPoint(x: (visible.midX - cardSize.width / 2).rounded(), y: visible.maxY - Self.margin - cardSize.height), size: cardSize)
    }
}

private extension CallPopup {
    init?(_ call: CallInfo?, phone: String?, caller: String?, isOurs: Bool) {
        guard let call else { return nil }
        self.init(phase: .init(call.phase), isIncoming: call.isIncoming, canControl: call.canControl,
                  isShared: call.supported && call.permissionGranted && call.enabled, phone: phone, caller: caller,
                  isOurs: isOurs)
    }
}

extension CallMenu.Phase {
    init(_ phase: CallPhase?) {
        switch phase {
        case .ringing?: self = .ringing
        case .offHook?: self = .talking
        case .idle?, nil: self = .idle
        }
    }
}

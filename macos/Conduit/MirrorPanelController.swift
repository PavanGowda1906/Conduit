import ConduitHelpers
import Foundation

/// Carries out `PanelPower` for the Mirror session: signals scrcpy, lights the panel, remembers a
/// dark one across a crash, and wakes the phone when the mirror ends so its screen is never left
/// dark. Never uses a display power command. Phone commands run one after another, off the main actor.
@MainActor
final class MirrorPanelController {
    private let scrcpy: ScrcpySessionManager
    private var panel = PanelPower()
    private let queue = SerialTaskQueue()
    private var running = false
    /// The phone the session was started on.
    private var serial: String?
    /// The ended session's process, until its relight has waited for it.
    private var exit: ProcessExitSignal?
    private var recovering = false
    private var lastRecovery: Date?
    var announce: ((PanelPower.Outcome) -> Void)?
    var onChange: (() -> Void)?

    /// Time for scrcpy's server to confirm an "off" before it is sent again.
    private static let confirmationDeadline: Duration = .seconds(2)
    /// After scrcpy exits its phone-side cleanup still touches the panel for a moment.
    private static let cleanupSettle: Duration = .milliseconds(300)

    init(scrcpy: ScrcpySessionManager) { self.scrcpy = scrcpy }

    var isOff: Bool { panel.isOff }

    /// False when no mirror runs or its client cannot switch the panel.
    @discardableResult
    func request(off: Bool) -> Bool {
        guard scrcpy.canSetPhonePanel() else { return false }
        handle(.request(off: off))
        return true
    }

    /// The phone's own glass was double-tapped, so it is lit now, and is to go dark.
    func doubleTapped() {
        guard scrcpy.canSetPhonePanel() else { return }
        handle(.doubleTapped)
    }

    /// Lights a panel the Mirror darkened; false when it did not.
    func lightIfDark() -> Bool { isOff && request(off: false) }

    func reported(on: Bool) { handle(.reported(on: on)) }

    /// Called on every scrcpy change; only a real start or end does anything.
    func sessionChanged(running now: Bool) {
        guard now != running else { return }
        running = now
        if now {
            serial = AdbTarget.shared.streamingSerial
            handle(.sessionStarted)
            return
        }
        exit = scrcpy.exitSignal(for: .screen)
        handle(.sessionEnded)
    }

    /// Lights a panel an earlier session left dark (crash, link lost while quitting) once the phone
    /// is reachable. A sleeping phone is left alone: it lights by itself when it is next woken.
    func recoverIfNeeded() {
        guard !running, panel.phase == .on, !recovering, UserDefaults.standard.bool(forKey: Self.darkKey),
              let serial = AdbTarget.shared.streamingSerial else { return }
        // Called on every connection change: at most one try every 30 s.
        if let lastRecovery, Date().timeIntervalSince(lastRecovery) < 30 { return }
        lastRecovery = Date()
        recovering = true
        queue.enqueue { [weak self] in
            let lit = (try? await PhoneScreenPower.light(serial: serial, wakeIfAsleep: false)) != nil
            guard let self else { return }
            self.recovering = false
            if lit, !self.running { Self.remember(dark: false) }
        }
    }

    /// App termination: blocks for at most a few seconds. Call before scrcpy is terminated.
    func lightBlocking() {
        guard running, let serial, let adb = TunnelModel.locateADB() else { return }
        if panel.phase != .on { scrcpy.setPhonePanel(on: true) }
        let lit = AdbRunner.runBlocking(adbPath: adb,
                                        arguments: ["-s", serial, "shell"] + PhoneShellCommand.lightScreen(wakeIfAsleep: true),
                                        timeout: 4)
        if let lit, lit.succeeded, PhoneShellOutput.refusal(in: lit.output) == nil { Self.remember(dark: false) }
    }

    private static let darkKey = DefaultsKey.mirrorPanelDark.rawValue
    private static func remember(dark: Bool) { UserDefaults.standard.set(dark, forKey: darkKey) }

    private func handle(_ event: PanelPower.Event) {
        let wasOff = panel.isOff
        let effects = panel.handle(event)
        // Only a change is published: PC Mode and the plain shortcut share the flag.
        if panel.isOff != wasOff { PhoneScreenPower.shared.isOff = panel.isOff }
        effects.forEach(perform)
        onChange?()
    }

    private func perform(_ effect: PanelPower.Effect) {
        switch effect {
        case .rememberDark:
            Self.remember(dark: true)
        case .signal(let on):
            scrcpy.setPhonePanel(on: on)
        case .awaitConfirmation(let token):
            Task { [weak self] in
                try? await Task.sleep(for: Self.confirmationDeadline)
                self?.handle(.confirmationTimedOut(token: token))
            }
        case .relight:
            guard let serial else { return handle(.relit(false)) }
            let exit = exit
            self.exit = nil
            queue.enqueue { [weak self] in
                // scrcpy's phone-side cleanup gives the panel its power back; the light comes after.
                if let exit {
                    _ = await exit.wait(timeout: .seconds(3))
                    try? await Task.sleep(for: Self.cleanupSettle)
                }
                let ok = (try? await PhoneScreenPower.light(serial: serial, wakeIfAsleep: true)) != nil
                if ok { Self.remember(dark: false) }
                self?.handle(.relit(ok))
            }
        case .announce(let outcome):
            announce?(outcome)
        }
    }
}

import AppKit
import ConduitHelpers

/// Fills the command search (⌘K) with what can be done now, and does what is picked.
@MainActor
final class CommandCenter {
    /// What only the app delegate can do.
    struct Hooks {
        var toggleConnection: () -> Void
        var pairViaCode: () -> Void
        var quit: () -> Void
    }

    private let environment: AppEnvironment
    private let shortcuts: ShortcutCoordinator
    private let hooks: Hooks

    init(environment: AppEnvironment, shortcuts: ShortcutCoordinator, hooks: Hooks) {
        self.environment = environment
        self.shortcuts = shortcuts
        self.hooks = hooks
        environment.commands.searchCommands = { [weak self] in self?.commands() ?? [] }
        environment.commands.run = { [weak self] in self?.run($0) }
    }

    private func commands() -> [SearchCommand] {
        let env = environment
        var now = CommandSituation()
        now.isConnected = env.tunnel.state == .active
        now.isMirroring = env.isMirroring
        now.isCameraRunning = env.isCameraRunning
        now.isPcModeActive = env.pcMode.isActive
        now.isMounted = env.mounts.mountedURL != nil
        now.isClipboardSyncOn = env.clipboard.autoSyncEnabled
        now.isRinging = env.telemetry.isRinging
        now.hasPairedPhone = env.pairing.isPaired
        now.isPairing = env.pairing.isPairing
        now.canContinueHere = env.streamRoute.isScrcpy
        now.movesApps = env.continueHere.movesApps
        now.otherPhones = env.pairing.otherPhones.map { .init(peerId: $0.peerId, name: env.pairing.name(of: $0.peerId)) }
        return CommandSearch.commands(now, canPerform: shortcuts.canPerform,
                                      keys: { self.shortcuts.store.combo(for: $0)?.displayString })
    }

    private func run(_ act: SearchCommand.Act) {
        let env = environment
        switch act {
        case .shortcut(let action): shortcuts.perform(action)
        case .settings(let part): env.commands.showSettings(part)
        case .phone(let peerId): Task { await env.pairing.switchPhone(to: peerId) }
        case .connect: hooks.toggleConnection()
        case .pairQr: env.pairing.presentQrPairing()
        case .pairCode: hooks.pairViaCode()
        case .ring: env.telemetry.toggleRing()
        case .sendToPhone: env.commands.sheet = .sendToPhone
        case .recentClips: env.commands.sheet = .recentClips
        case .continueHere: env.continueHere.start()
        case .callNumber: env.commands.sheet = .callNumber
        case .call(let number):
            // Only filled in: Return in a search must not place a call.
            env.callStarter.text = number.shown
            env.commands.sheet = .callNumber
        case .whatsNew: env.commands.sheet = .whatsNew
        case .quit: hooks.quit()
        }
    }
}

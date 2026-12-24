import ConduitHelpers
import ConduitScrcpy
import Foundation

/// A double-tap on the phone's home screen while the Mirror runs, on the glass or in the mirror,
/// switches only the panel, as vivo Office Kit does, instead of locking the phone.
/// `DoubleTapTakeover` holds vivo's own setting off meanwhile; this class connects it to adb, to
/// scrcpy's double-click line and to the panel.
@MainActor
final class MirrorDoubleTap {
    private let scrcpy: ScrcpySessionManager
    private let panel: MirrorPanelController
    private let takeover: DoubleTapTakeover
    /// The phone the running mirror was started on.
    private var serial: String?
    /// One home screen check at a time: clicks during it belong to the same gesture.
    private var checking = false

    init(scrcpy: ScrcpySessionManager, panel: MirrorPanelController) {
        self.scrcpy = scrcpy
        self.panel = panel
        takeover = DoubleTapTakeover(
            run: { try await PhoneShell.run(serial: $0, $1) },
            open: { await Self.open(serial: $0, $1, onLine: $2, onExit: $3) },
            current: { AdbTarget.shared.streamingSerial },
            load: { UserDefaults.standard.stringArray(forKey: Self.heldKey) ?? [] },
            save: { UserDefaults.standard.set($0, forKey: Self.heldKey) })
        takeover.onEvent = { [weak self] in self?.handle($0) }
    }

    /// Called on every scrcpy change; only a mirror that starts or ends does anything. Without
    /// Conduit's own scrcpy client nothing could replace vivo's gesture, so it is left alone.
    func sessionChanged() {
        if scrcpy.canReplaceDoubleTap {
            serial = serial ?? AdbTarget.shared.streamingSerial
        } else {
            serial = nil
        }
        takeover.hold(on: serial)
    }

    /// The mirrored picture was double-clicked. A Flex Display mirror shows a screen of its own,
    /// never the phone's home screen.
    func doubleClicked() {
        guard scrcpy.virtualDisplay(for: .screen) == nil else { return }
        handle(.mirrorDoubleClick)
    }

    /// Puts back what an earlier session could not, once the phone is reachable.
    func recoverIfNeeded() { takeover.recover() }

    /// App termination. The phone puts the setting back by itself when the watcher's connection
    /// ends; this makes sure while the Mac still can, blocking for at most two seconds.
    func restoreBlocking() {
        let serial = serial
        let wasHeld = takeover.isHeld
        takeover.closeNow()
        guard wasHeld, let serial, let adb = TunnelModel.locateADB() else { return }
        for serialNo in UserDefaults.standard.stringArray(forKey: Self.heldKey) ?? [] {
            guard let command = try? PhoneShellCommand.giveBackDoubleTap(serialNo: serialNo),
                  let r = AdbRunner.runBlocking(adbPath: adb, arguments: ["-s", serial, "shell"] + command, timeout: 2),
                  r.succeeded, PhoneShellOutput.refusal(in: r.output) == nil else { continue }
            let left = (UserDefaults.standard.stringArray(forKey: Self.heldKey) ?? []).filter { $0 != serialNo }
            UserDefaults.standard.set(left, forKey: Self.heldKey)
        }
    }

    private static let heldKey = DefaultsKey.mirrorDoubleTapHeld.rawValue

    private func handle(_ event: GlassEvent) {
        // A screen that the shortcut turned off before the mirror started comes back on the same way.
        let offByShell = PhoneScreenPower.shared.isOff && !panel.isOff
        guard takeover.isHeld, !offByShell, let serial, let response = event.response(panelOff: panel.isOff) else { return }
        switch response {
        case .darken:
            panel.doubleTapped()
        case .light:
            panel.request(off: false)
        case .ifHome(let off):
            guard !checking else { return }
            checking = true
            Task { [weak self] in
                let answer = try? await PhoneShell.run(serial: serial, PhoneShellCommand.homeInFront)
                guard let self else { return }
                self.checking = false
                // The mirror may have ended, or the shortcut been faster, while the phone answered.
                guard let answer, GlassEvent.isHome(answer: answer), self.takeover.isHeld, self.serial == serial,
                      self.panel.isOff != off else { return }
                self.panel.request(off: off)
            }
        }
    }

    /// Launched off the main actor; lines and the exit arrive on it, in order.
    nonisolated private static func open(serial: String, _ command: [String], onLine: @escaping @MainActor (String) -> Void,
                                         onExit: @escaping @MainActor () -> Void) async -> DoubleTapWatcher? {
        guard ScrcpyCommandBuilder.isValidSerial(serial), let adb = TunnelModel.locateADB() else { return nil }
        return await Task.detached(priority: .userInitiated) {
            LineProcess(adb, ["-s", serial, "shell"] + command,
                        onLine: { line in DispatchQueue.main.async { MainActor.assumeIsolated { onLine(line) } } },
                        onExit: { DispatchQueue.main.async { MainActor.assumeIsolated { onExit() } } })
        }.value
    }
}

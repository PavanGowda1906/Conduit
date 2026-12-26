import ConduitHelpers
import ConduitScrcpy
import Foundation

/// "Mouse Instead of Touch": scrcpy makes a finger of every left click and drag, so dragging scrolls. With this
/// on, a helper on the phone (`TrueMouseHelper`) gives it a true mouse, and dragging selects text. It can be
/// switched while a window is open. Off until the user turns it on.
@MainActor
final class TrueMouseController: ObservableObject {
    /// PC Mode, App Windows and Flex Display: a display of its own.
    @Published var isWantedInPcMode: Bool {
        didSet { save(isWantedInPcMode, .pcModeTrueMouse) }
    }
    /// The phone's own screen in the Mirror.
    @Published var isWantedInMirror: Bool {
        didSet { save(isWantedInMirror, .mirrorTrueMouse) }
    }
    /// Only the bundled client can send it.
    var isAvailable: Bool { scrcpy.sendsTrueMouse }
    /// It did not start, or stopped.
    var announce: (_ title: String, _ detail: String) -> Void = { _, _ in }

    private let scrcpy: ScrcpySessionManager
    private var windows: [ScrcpySessionKey: ScrcpyMouseWindow] = [:]
    private var helpers: [ScrcpySessionKey: TrueMouseHelper] = [:]
    /// The gates of windows whose helper was lost. They wait until the switch is off once.
    private var lostGates: Set<String> = []

    init(scrcpy: ScrcpySessionManager) {
        self.scrcpy = scrcpy
        isWantedInPcMode = UserDefaults.standard.bool(forKey: DefaultsKey.pcModeTrueMouse.rawValue)
        isWantedInMirror = UserDefaults.standard.bool(forKey: DefaultsKey.mirrorTrueMouse.rawValue)
        scrcpy.onMouseWindow = { [weak self] key, window in
            // The same display can be reported twice.
            guard let self, self.windows[key]?.gate != window.gate else { return }
            self.end(key)
            self.windows[key] = window
            self.update()
            Task { [weak self] in
                while await !window.exit.wait(timeout: .seconds(3600)) {}
                guard let self else { return }
                self.lostGates.remove(window.gate)
                guard self.windows[key]?.gate == window.gate else { return }
                self.windows[key] = nil
                self.helpers.removeValue(forKey: key)?.stop(windowIsGone: true)
            }
        }
        scrcpy.onTrueMouseStuck = { [weak self] key in self?.lost(key) }
    }

    private func save(_ on: Bool, _ key: DefaultsKey) {
        UserDefaults.standard.set(on, forKey: key.rawValue)
        update()
    }

    private func update() {
        for (key, window) in windows {
            let wanted = window.display == 0 ? isWantedInMirror : isWantedInPcMode
            if !wanted {
                lostGates.remove(window.gate)
                end(key)
            } else if helpers[key] == nil, !lostGates.contains(window.gate), let adb = scrcpy.adbPath {
                let helper = TrueMouseHelper(adb: adb, serial: window.serial, display: window.display, gate: window.gate)
                helpers[key] = helper
                helper?.onLost = { [weak self] in self?.lost(key) }
                if let helper { Task { await helper.start() } }
            }
        }
    }

    /// The window goes on with scrcpy's mouse, until the switch is used again or it is opened again.
    private func lost(_ key: ScrcpySessionKey) {
        guard let window = windows[key], helpers[key] != nil else { return }
        end(key)
        lostGates.insert(window.gate)
        Task { [weak self] in
            // With the phone gone the helper ends first, and scrcpy's window a little later.
            guard await !window.exit.wait(timeout: .seconds(4)), let self, self.lostGates.contains(window.gate) else { return }
            self.announce("Mouse instead of touch is unavailable",
                          "The mouse works as touch in this window. Turn the switch off and on to try again.")
        }
    }

    private func end(_ key: ScrcpySessionKey) {
        helpers.removeValue(forKey: key)?.stop(windowIsGone: false)
    }
}

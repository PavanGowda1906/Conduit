import AppKit
import ConduitHelpers

/// Phone controls behind the Mirror Mode and Actions & Toggles shortcuts when PC Mode does not
/// handle them: Back / Home / Recents and volume keys, a screenshot to the Mac clipboard, the
/// phone's own screen off, and the Quick Settings toggles. Every command is a validated
/// `PhoneShellCommand` / `PhoneSystemCommand` sent through `PhoneTaskClient` off the main actor, in
/// key-press order. Results show in a non-activating toast. Screenshot bytes stay in memory and go
/// only to the pasteboard; nothing here is logged.
@MainActor
final class PhoneQuickActions {
    private let environment: AppEnvironment
    private let tasks = PhoneTaskClient()
    let toast = ShortcutToast()
    /// Commands reach the phone one after another, in key-press order (R-32: one cancellable queue
    /// instead of a hand-rolled Task chain).
    private let queue = SerialTaskQueue()
    private var screenshotInFlight = false

    /// The phone's own screen is off (shared with PC Mode, R-33).
    private var isScreenOff: Bool {
        get { PhoneScreenPower.shared.isOff }
        set { PhoneScreenPower.shared.isOff = newValue }
    }
    /// Turned off while mirroring: it comes back on when the mirror stops.
    private var screenOffWithMirror = false
    /// The panel while the Mirror runs, switched through scrcpy itself.
    let mirrorPanel: MirrorPanelController
    /// A double-tap on the home screen while the Mirror runs switches that panel.
    let doubleTap: MirrorDoubleTap

    /// Largest screenshot taken (the clipboard's own cap).
    private static let maxScreenshotBytes = 16 * 1024 * 1024

    init(environment: AppEnvironment) {
        self.environment = environment
        mirrorPanel = MirrorPanelController(scrcpy: environment.scrcpy)
        doubleTap = MirrorDoubleTap(scrcpy: environment.scrcpy, panel: mirrorPanel)
        mirrorPanel.announce = { [weak self] in self?.announce($0) }
        doubleTap.isScreenBroken = { [weak environment] in environment?.isScreenBroken ?? false }
        doubleTap.say = { [weak self] in self?.toast.show(icon: "mobile_off", title: $0, detail: $1, seconds: 8) }
    }

    private var serial: String? { AdbTarget.shared.streamingSerial }

    // MARK: Keys

    /// Back, Home or Recents on `display`, or a volume key. Only failures are shown.
    func sendKey(_ key: PhoneShellCommand.NavigationKey, display: Int) {
        run("\(Self.keyTitle(key)) did not reach the phone") { tasks, serial in
            try await tasks.sendKey(serial: serial, key, display: display)
            return nil
        }
    }

    nonisolated private static func keyTitle(_ key: PhoneShellCommand.NavigationKey) -> String {
        switch key {
        case .back: return "Back"
        case .home: return "Home"
        case .appSwitch: return "Recents"
        case .volumeUp, .volumeDown: return "Volume"
        }
    }

    // MARK: Screenshot

    /// Copies `display` (nil: the phone's own screen) to the Mac clipboard as a PNG. Auto-Sync
    /// does not send it back to the phone.
    func copyScreenshot(display: Int?) {
        guard !screenshotInFlight else { return }
        guard let serial else { return showUnreachable() }
        screenshotInFlight = true
        let clipboard = environment.clipboard
        Task { [weak self] in
            let png = await PhoneTaskClient.capturePNG(serial: serial, display: display, maxBytes: Self.maxScreenshotBytes)
            guard let self else { return }
            self.screenshotInFlight = false
            if let png, await clipboard.copyImageToPasteboard(png) {
                if let size = PngProbe.dimensions(of: png) {
                    self.environment.activity.record(.screenCopy(width: size.width, height: size.height, bytes: png.count))
                }
                self.toast.show(icon: "screenshot", title: "Screenshot copied", detail: "The phone screen is on the Mac clipboard.")
            } else {
                self.toast.show(icon: "error", title: "Screenshot failed", detail: "The phone could not capture its screen.")
            }
        }
    }

    // MARK: Screen off

    /// Powers the phone's own screen off or back on. `mirroring`: the Mirror window is open, so
    /// the screen comes back on when it closes.
    func toggleScreenOff(mirroring: Bool) {
        guard serial != nil else { return showUnreachable() }
        // While mirroring, scrcpy's own display-power message: the panel goes dark, the phone stays
        // unlocked and the mirror keeps streaming. `cmd display power-off` would freeze the mirror;
        // a screen already off that way (before the mirror started) comes back on the same way.
        let offByShell = isScreenOff && !mirrorPanel.isOff
        if mirroring, !offByShell, mirrorPanel.request(off: !mirrorPanel.isOff) { return }
        let on = !isScreenOff
        isScreenOff = on
        screenOffWithMirror = on && mirroring
        applyScreenPower(screenOn: !on, announce: true)
    }

    /// The Mirror tab's live switch: the same path as the shortcut. False when no mirror runs.
    @discardableResult
    func setMirrorPanel(off: Bool) -> Bool { mirrorPanel.request(off: off) }

    private func announce(_ outcome: PanelPower.Outcome) {
        switch outcome {
        case .turnedOff:
            toast.show(icon: "mobile_off", title: "Phone screen off",
                       detail: "Mirroring keeps streaming and the phone stays unlocked. Press again to turn it back on.")
        case .turnedOn:
            toast.show(icon: "smartphone", title: "Phone screen on")
        case .offFailed:
            toast.show(icon: "error", title: "Could not turn the phone screen off", detail: "The phone did not confirm it. Try again.")
        case .onFailed:
            toast.show(icon: "error", title: "Could not turn the phone screen on", detail: "The phone did not answer. Press again to retry.")
        }
    }

    /// The Mirror session started or ended: a screen that is dark or asleep when it ends comes back on.
    func mirrorSessionChanged(running: Bool) {
        mirrorPanel.sessionChanged(running: running)
        doubleTap.sessionChanged()
        guard !running, isScreenOff, screenOffWithMirror else { return }
        isScreenOff = false
        screenOffWithMirror = false
        applyScreenPower(screenOn: true, announce: false)
    }

    private func applyScreenPower(screenOn: Bool, announce: Bool) {
        let failure = screenOn ? "Could not turn the phone screen on" : "Could not turn the phone screen off"
        run(failure, onFailure: { [weak self] in
            // A refused change leaves the screen as it was.
            self?.isScreenOff = screenOn
        }) { _, serial in
            // Journaled like PC Mode's Screen Off, so a crash still gets the display back (R-33).
            try await PhoneScreenPower.apply(off: !screenOn, serial: serial)
            guard announce else { return nil }
            return screenOn ? Message(icon: "smartphone", title: "Phone screen on")
                : Message(icon: "mobile_off", title: "Phone screen off", detail: "Mirroring keeps streaming. Press the shortcut again to turn it back on.")
        }
    }

    /// App termination: turns a screen this class switched off back on, best effort within a few
    /// seconds, blocking the calling thread (as PC Mode's restore does). A mirror that closes with the
    /// app leaves the phone lit; one that is only asleep is woken.
    /// The journal replay powers it on with the same fallback PC Mode uses (audit 4.2 collapse).
    func restoreScreenBlocking() {
        let offByShell = isScreenOff && !mirrorPanel.isOff
        guard offByShell else { return mirrorPanel.lightBlocking() }
        guard let serial else { return }
        isScreenOff = false
        FreeformSettingsGuard.restoreBlocking(serial: serial)
    }

    // MARK: Quick Settings toggles

    /// Flips Wi-Fi, mobile data, Bluetooth, Do Not Disturb or location after reading its state.
    /// Turning Wi-Fi off while Conduit reaches the phone over Wi-Fi would cut the connection, so
    /// that is refused.
    func toggleSystem(_ toggle: PhoneSystemToggle) {
        guard let serial else { return showUnreachable() }
        let overWifi = environment.tunnel.isWifiRoute || WirelessScrcpy.isBridgeSerial(serial)
        let hotspot = environment.isPhoneHotspotLink
        run("\(toggle.title) did not change") { tasks, serial in
            let state = try await tasks.systemState(serial: serial)
            guard let current = state[toggle] else { throw PhoneShellError.failed("The phone did not report \(toggle.title)") }
            let on = !current
            // R-34: on the phone's hotspot this holds over USB too (the Mac's own link depends on it).
            if toggle == .wifi && toggle.needsLinkConfirmation(turningOn: on, phoneHotspot: hotspot, wirelessSession: overWifi) {
                return on
                    ? Message(icon: "wifi", title: "Wi-Fi stays off",
                              detail: "This Mac is on the phone's Mobile Hotspot; turning Wi-Fi on can stop the hotspot.")
                    : Message(icon: "wifi", title: "Wi-Fi stays on",
                              detail: "Conduit reaches the phone over Wi-Fi; turning it off would disconnect it.")
            }
            try await tasks.setSystemToggle(serial: serial, toggle, on: on)
            return Message(icon: Self.icon(toggle, on: on), title: "\(toggle.title) \(on ? "on" : "off")")
        }
    }

    /// Ring, Vibrate, Mute, Ring.
    func cycleRinger() {
        run("The ringer did not change") { tasks, serial in
            let state = try await tasks.systemState(serial: serial)
            guard let current = state.ringer else { throw PhoneShellError.failed("The phone did not report its ringer") }
            let next = current.next
            try await tasks.setRinger(serial: serial, next)
            return Message(icon: next == .normal ? "ring_volume" : (next == .vibrate ? "vibration" : "volume_off"),
                           title: "Ringer: \(next.title)")
        }
    }

    nonisolated private static func icon(_ toggle: PhoneSystemToggle, on: Bool) -> String {
        switch toggle {
        case .wifi: return on ? "wifi" : "wifi_off"
        case .mobileData: return on ? "signal_cellular_alt" : "mobiledata_off"
        case .bluetooth: return on ? "bluetooth" : "bluetooth_disabled"
        case .airplane: return on ? "airplanemode_active" : "airplanemode_inactive"
        case .doNotDisturb: return "do_not_disturb_on"
        case .location: return on ? "location_on" : "location_off"
        }
    }

    // MARK: Plumbing

    struct Message: Sendable {
        let icon: String
        let title: String
        var detail: String = ""
    }

    func showUnreachable() {
        toast.show(icon: "link_off", title: "Phone not reachable",
                   detail: "Plug in the cable, or turn on Screen over Wi-Fi in Settings.")
    }

    /// Runs `op` after every earlier command; its message (if any) or the failure shows in the toast.
    private func run(_ failure: String, onFailure: (@MainActor () -> Void)? = nil,
                     _ op: @escaping @Sendable (PhoneTaskClient, String) async throws -> Message?) {
        guard let serial else {
            onFailure?()
            return showUnreachable()
        }
        let tasks = self.tasks
        queue.enqueue({ [weak self] in
            // The phone the key was pressed for must still be the one connected (R-32).
            guard let self, !Task.isCancelled, self.serial == serial else {
                onFailure?()
                return
            }
            do {
                if let message = try await op(tasks, serial) {
                    self.toast.show(icon: message.icon, title: message.title, detail: message.detail)
                }
            } catch {
                onFailure?()
                self.toast.show(icon: "error", title: failure, detail: error.localizedDescription)
            }
        }, onDrop: { onFailure?() })
    }
}

/// One reusable non-activating PixelOS toast (bottom-left) for shortcut results.
@MainActor
final class ShortcutToast {
    private var panel: HandoffToastPanel?

    func show(icon: String, title: String, detail: String = "", seconds: Double = 3) {
        // Reused; it hides itself when dismissed (R-39).
        let panel = self.panel ?? HandoffToastPanel(icon: icon, title: title, detail: detail)
        self.panel = panel
        panel.setButtons([])
        panel.setContent(icon: icon, title: title, detail: detail)
        panel.show(autoDismiss: seconds)
    }

    /// Stays for a minute, or until it is answered or closed.
    func ask(icon: String, title: String, detail: String, button: String, action: @escaping () -> Void) {
        let panel = HandoffToastPanel(icon: icon, title: title, detail: detail)
        question?.dismiss()
        question = panel
        panel.setButtons([
            .init(title: button, style: .primary) { [weak panel] in
                panel?.dismiss()
                action()
            },
            .init(title: "Cancel", style: .tonal) { [weak panel] in panel?.dismiss() },
        ])
        panel.show(autoDismiss: 60)
    }

    private var question: HandoffToastPanel?
}

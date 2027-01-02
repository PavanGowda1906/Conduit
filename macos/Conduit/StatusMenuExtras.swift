import AppKit
import ConduitHelpers

/// The rows of the menu bar menu that are only there when there is something to do: a call, the phone
/// controlling this Mac, a recording, what runs on the phone, and the other phones.
@MainActor
final class StatusMenuExtras: NSObject {
    private let environment: AppEnvironment
    private let controlledItem = NSMenuItem(title: "", action: nil, keyEquivalent: "")
    private lazy var stopControlItem = item("Stop remote control", #selector(stopControl))
    private lazy var stopRecordingItem = item("● Stop screen recording", #selector(stopRecording))
    private lazy var stopCameraRecordingItem = item("", #selector(stopCameraRecording))
    private lazy var stopCallRecordingItem = item("", #selector(stopCallRecording))
    private let callItem = NSMenuItem(title: "", action: nil, keyEquivalent: "")
    private lazy var answerItem = item("Answer call", #selector(answerCall))
    private lazy var muteItem = item("", #selector(muteCall))
    private lazy var endItem = item("End call", #selector(endCall))
    private lazy var runningItems = (0..<RunningOnPhone.mostShown).map { _ in item("", #selector(showRunning)) }
    /// Opens Home, where the lines have their buttons.
    var openHome: () -> Void = {}
    let phonesItem = NSMenuItem(title: StatusMenu.phones.title(), action: nil, keyEquivalent: "")
    /// What the submenu was built from: rebuilt only when that changes, also while it is open.
    private var shownPhones: [String] = []

    init(environment: AppEnvironment) {
        self.environment = environment
        super.init()
        phonesItem.submenu = NSMenu(title: StatusMenu.phones.title())
    }

    /// Under the status line.
    var liveItems: [NSMenuItem] {
        [controlledItem, stopControlItem, stopRecordingItem, stopCameraRecordingItem, callItem, stopCallRecordingItem, answerItem, muteItem, endItem]
            + runningItems
    }

    /// A clock in the open menu ticks.
    var hasClock: Bool { running.contains { $0.clockAt != nil } }

    /// Without the apps whose alerts the user has silenced here.
    private var running: ArraySlice<RunningOnPhone> {
        guard environment.tunnel.state == .active else { return [] }
        return environment.notifications.running.items.filter { !environment.notifications.muted.contains($0.package) }.prefix(RunningOnPhone.mostShown)
    }

    private func refreshRunning() {
        let now = Date(), running = Array(running)
        for (at, item) in runningItems.enumerated() {
            let title = at < running.count ? running[at].menuTitle(at: now) : ""
            if item.title != title { item.title = title }
            item.isHidden = title.isEmpty
        }
    }

    func refresh() {
        let env = environment
        let controlled = env.remotePc.controlling
        controlledItem.title = "Controlled by \(env.phoneName ?? "your phone")"
        controlledItem.isHidden = !controlled
        stopControlItem.isHidden = !controlled
        stopRecordingItem.isHidden = env.screenRecording.phase != .recording
        let camera = env.cameraRecording
        stopCameraRecordingItem.title = "● Stop camera recording · \(CameraRecordingPlanner.formatElapsed(camera.elapsed))"
            + " · \(CameraRecordingPlanner.formatLiveSize(camera.liveBytes))"
        stopCameraRecordingItem.isHidden = camera.phase != .recording

        let call = CallMenu(env.tunnel.state == .active && CallMenu.isWanted() ? env.telemetry.call : nil, caller: env.caller,
                            buttons: env.callSound.sound.buttons(env.telemetry.callControls.map(CallButtons.init)))
        stopCallRecordingItem.title = "● Stop call recording"
        stopCallRecordingItem.isHidden = !env.callSound.sound.isRecording
        for (item, title) in [(callItem, call.title), (answerItem, call.answer), (muteItem, call.mute), (endItem, call.end)] {
            item.title = title ?? ""
            item.isHidden = title == nil
        }
        refreshRunning()
        refreshPhones()
    }

    private func refreshPhones() {
        let phones = environment.phones.phones
        phonesItem.isHidden = phones.count < 2
        phonesItem.isEnabled = !environment.pairing.isBusy
        let shown = phones.map { "\($0.peerId)|\($0.isInUse)|\(PhoneSwitching.menuTitle($0))" }
        guard shown != shownPhones, let menu = phonesItem.submenu else { return }
        shownPhones = shown
        menu.removeAllItems()
        for phone in phones {
            let row = item(phone.isInUse ? phone.name : PhoneSwitching.menuTitle(phone), #selector(usePhone(_:)))
            row.representedObject = phone.peerId
            row.state = phone.isInUse ? .on : .off
            menu.addItem(row)
        }
    }

    private func item(_ title: String, _ action: Selector) -> NSMenuItem {
        let item = NSMenuItem(title: title, action: action, keyEquivalent: "")
        item.target = self
        return item
    }

    @objc private func showRunning() { openHome() }
    @objc private func stopControl() { environment.remotePc.stopHere() }
    @objc private func stopRecording() { environment.screenRecording.stop() }
    @objc private func stopCameraRecording() { if environment.cameraRecording.phase == .recording { environment.cameraRecording.toggle() } }
    @objc private func answerCall() { environment.telemetry.answerCall() }
    @objc private func muteCall() {
        guard let controls = environment.telemetry.callControls else { return }
        let here = environment.callSound
        here.mute(here.sound.place == .phone ? !controls.isMuted : !here.sound.isMuted)
    }
    @objc private func stopCallRecording() { environment.callSound.stopRecording() }
    @objc private func endCall() { environment.telemetry.endCall() }
    @objc private func usePhone(_ sender: NSMenuItem) {
        guard let peerId = sender.representedObject as? String else { return }
        environment.phones.use(peerId)
    }
}

extension CallMenu {
    init(_ call: CallInfo?, caller: String?, buttons: CallButtons?) {
        self.init(phase: .init(call?.phase), isIncoming: call?.isIncoming ?? false, canControl: call?.canControl ?? false,
                  isShared: call.map { $0.supported && $0.permissionGranted && $0.enabled } ?? false, caller: caller, buttons: buttons)
    }
}

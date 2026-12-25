import AppKit
import ConduitHelpers

/// PC Mode's volume and brightness shortcuts and the bar they show above the taskbar. The bar moves with
/// the key (`LevelKeys`); the phone follows, and of several presses only the newest level is sent.
@MainActor
final class PcModeLevelController {
    private unowned let taskbar: PcModeTaskbarController
    private let tray: PcModeTrayController
    private let pcMode: PcModeController
    private let model = LevelBarModel()
    /// The toast's panel fits as it is: it takes no clicks and no focus, fades, and hides after a while.
    private var panel: TaskbarToastPanel?
    private var keys = LevelKeys()
    private var reading: Set<LevelKind> = []
    private var wantedBrightness: Int?
    private var brightnessTask: Task<Void, Never>?
    /// Answers for an ended session are dropped.
    private var session = 0

    init(taskbar: PcModeTaskbarController, tray: PcModeTrayController, pcMode: PcModeController) {
        self.taskbar = taskbar
        self.tray = tray
        self.pcMode = pcMode
    }

    func press(_ kind: LevelKind, _ step: LevelStep) {
        if let level = keys.press(kind, step, now: Date()) {
            apply(kind, level)
        } else {
            ask(kind)
        }
    }

    func endSession() {
        session += 1
        keys = LevelKeys()
        reading = []
        wantedBrightness = nil
        brightnessTask?.cancel()
        brightnessTask = nil
        panel?.hide(animated: false)
    }

    private func apply(_ kind: LevelKind, _ level: PhoneLevel) {
        show(kind, level)
        switch kind {
        case .volume: sendVolume(level.value)
        case .brightness: sendBrightness(level.value)
        }
    }

    private func answered(_ kind: LevelKind, _ level: PhoneLevel) {
        if let next = keys.answered(kind, level, now: Date()) { apply(kind, next) }
    }

    /// The phone's answer to the last level sent: the bar shows what it took.
    private func settled(_ kind: LevelKind, _ level: PhoneLevel) {
        if let next = keys.settled(kind, level, now: Date()) {
            apply(kind, next)
        } else {
            model.settle(kind, level)
        }
    }

    private func failed(_ kind: LevelKind, _ message: String) {
        keys.failed(kind)
        panel?.hide()
        taskbar.showToast(message)
    }

    // MARK: Phone

    /// The level is not known, or was read too long ago.
    private func ask(_ kind: LevelKind) {
        guard reading.insert(kind).inserted else { return }
        let pcMode = self.pcMode
        let session = self.session
        Task { [weak self] in
            let level = kind == .volume ? await pcMode.volumeLevel().map(PhoneLevel.init) : await pcMode.brightnessLevel()
            guard let self, self.session == session else { return }
            self.reading.remove(kind)
            if let level {
                self.answered(kind, level)
            } else {
                self.failed(kind, kind == .volume ? "Couldn't read the phone's volume" : "Couldn't read the phone's brightness")
            }
        }
    }

    /// Through the tray, whose volume keys must not overtake it.
    private func sendVolume(_ level: Int) {
        let session = self.session
        tray.setVolume(to: level) { [weak self] answer, error in
            guard let self, self.session == session else { return }
            if let error {
                self.failed(.volume, error)
            } else if let answer {
                if self.tray.hasWaitingVolume {
                    self.answered(.volume, PhoneLevel(answer))
                } else {
                    self.settled(.volume, PhoneLevel(answer))
                }
            }
        }
    }

    private func sendBrightness(_ level: Int) {
        wantedBrightness = level
        guard brightnessTask == nil else { return }
        let pcMode = self.pcMode
        let session = self.session
        brightnessTask = Task { [weak self] in
            var failure: String?
            do {
                while let next = self?.takeBrightness(session) {
                    try await pcMode.setBrightness(to: next)
                }
            } catch {
                failure = "Brightness did not reach the phone: \(error.localizedDescription)"
            }
            let answer = failure == nil ? await pcMode.brightnessLevel() : nil
            guard let self, self.session == session else { return }
            self.brightnessTask = nil
            if let failure {
                self.wantedBrightness = nil
                self.failed(.brightness, failure)
            } else if let newer = self.wantedBrightness {
                self.sendBrightness(newer)
            } else if let answer {
                self.settled(.brightness, answer)
            }
        }
    }

    private func takeBrightness(_ session: Int) -> Int? {
        guard self.session == session else { return nil }
        defer { wantedBrightness = nil }
        return wantedBrightness
    }

    // MARK: Bar

    private func show(_ kind: LevelKind, _ level: PhoneLevel) {
        guard var strip = taskbar.strip else { return }
        model.set(kind, level)
        let panel = self.panel ?? TaskbarToastPanel(rootView: LevelBarView(model: model))
        self.panel = panel
        // A message stays readable under it.
        if taskbar.isToastVisible { strip.origin.y += 56 }
        panel.show(centerX: strip.midX, above: strip, duration: LevelKeys.stays)
    }
}

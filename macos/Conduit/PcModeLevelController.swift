import AppKit
import ConduitHelpers

/// PC Mode's volume and brightness: the shortcuts, the bar they show above the taskbar, and the sliders in
/// Quick Settings. The bar moves with the key (`LevelKeys`); the phone follows, and of several changes only
/// the newest level is sent.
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
    /// The newest level that is not on its way yet.
    private var wanted: [LevelKind: Int] = [:]
    private var sending: [LevelKind: Task<Void, Never>] = [:]
    /// Answers for an ended session are dropped.
    private var session = 0

    init(taskbar: PcModeTaskbarController, tray: PcModeTrayController, pcMode: PcModeController) {
        self.taskbar = taskbar
        self.tray = tray
        self.pcMode = pcMode
        tray.levels = self
    }

    /// Quick Settings opened: its sliders start where the phone is.
    func load() {
        LevelKind.allCases.forEach(ask)
    }

    /// A slider in Quick Settings was moved. It shows the level itself, so no bar comes up.
    func slide(_ kind: LevelKind, to level: PhoneLevel) {
        keys.slid(kind, level, now: Date())
        tray.show(kind, level)
        send(kind, level.value)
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
        wanted = [:]
        sending.values.forEach { $0.cancel() }
        sending = [:]
        LevelKind.allCases.forEach { tray.show($0, nil) }
        panel?.hide(animated: false)
    }

    private func apply(_ kind: LevelKind, _ level: PhoneLevel) {
        show(kind, level)
        tray.show(kind, level)
        send(kind, level.value)
    }

    /// The phone's answer to the last level sent: the bar shows what it took.
    private func settled(_ kind: LevelKind, _ level: PhoneLevel) {
        if let next = keys.settled(kind, level, now: Date()) {
            apply(kind, next)
        } else {
            model.settle(kind, level)
            tray.show(kind, level)
        }
    }

    private func failed(_ kind: LevelKind, _ message: String) {
        keys.failed(kind)
        panel?.hide()
        tray.report(message)
        // The slider goes back to where the phone is.
        if tray.isQuickSettingsOpen { ask(kind) }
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
            let now = Date()
            if let level {
                if let next = self.keys.answered(kind, level, now: now) {
                    self.apply(kind, next)
                } else {
                    self.tray.show(kind, self.keys.level(kind, now: now))
                }
            } else if self.keys.waiting.contains(where: { $0.kind == kind }) {
                self.failed(kind, "Couldn't read the phone's \(kind == .volume ? "volume" : "brightness")")
            }
        }
    }

    private func send(_ kind: LevelKind, _ level: Int) {
        wanted[kind] = level
        guard sending[kind] == nil else { return }
        let pcMode = self.pcMode
        let session = self.session
        sending[kind] = Task { [weak self] in
            var failure: String?
            var answer: PhoneLevel?
            do {
                while let next = self?.takeWanted(kind, session) {
                    switch kind {
                    case .volume: answer = try await pcMode.setVolume(to: next).map(PhoneLevel.init)
                    case .brightness: try await pcMode.setBrightness(to: next)
                    }
                }
                if kind == .brightness { answer = await pcMode.brightnessLevel() }
            } catch {
                failure = "\(kind == .volume ? "Volume" : "Brightness") did not reach the phone: \(error.localizedDescription)"
            }
            guard let self, self.session == session else { return }
            self.sending[kind] = nil
            if let failure {
                self.wanted[kind] = nil
                self.failed(kind, failure)
            } else if let newer = self.wanted[kind] {
                self.send(kind, newer)
            } else if let answer {
                self.settled(kind, answer)
            }
        }
    }

    private func takeWanted(_ kind: LevelKind, _ session: Int) -> Int? {
        self.session == session ? wanted.removeValue(forKey: kind) : nil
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

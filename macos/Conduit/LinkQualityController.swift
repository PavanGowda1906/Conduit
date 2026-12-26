import AppKit
import ConduitHelpers
import ConduitScrcpy

/// Gives a Mirror over Wi-Fi a lighter picture while the connection cannot keep up, and the chosen one again
/// later. Off until the user turns it on: scrcpy decides about its picture when it starts, so every change
/// closes the window and opens it again at the same place.
///
/// It leaves alone what that would harm: a recording, Game Mode, a display of its own (Flex Display) with
/// the apps on it, and a window that is not in front, which would come to the front.
@MainActor
final class LinkQualityController: ObservableObject {
    @Published var isWanted: Bool {
        didSet { UserDefaults.standard.set(isWanted, forKey: DefaultsKey.mirrorFollowsLink.rawValue) }
    }
    /// Only the bundled client says how late pictures come.
    var isAvailable: Bool { scrcpy.reportsPictureDelay }

    private let scrcpy: ScrcpySessionManager
    private let gameMode: GameModeController
    private var follower = LinkFollower()
    private var latest: (ms: Int, at: TimeInterval)?
    /// The window the follower knows.
    private var window: Int32?
    private var watching: Task<Void, Never>?

    /// The client says it once a second, as long as pictures come.
    private static let delayLasts: TimeInterval = 1.5

    init(scrcpy: ScrcpySessionManager, gameMode: GameModeController) {
        self.scrcpy = scrcpy
        self.gameMode = gameMode
        isWanted = UserDefaults.standard.bool(forKey: DefaultsKey.mirrorFollowsLink.rawValue)
        scrcpy.wantsPictureDelay = { [weak self] in self?.isWanted ?? false }
        scrcpy.onPictureDelay = { [weak self] key, ms in
            guard let self, key == .screen else { return }
            self.latest = (ms, ProcessInfo.processInfo.systemUptime)
            self.watch()
        }
    }

    /// Every second until the Mirror is closed.
    private func watch() {
        guard watching == nil else { return }
        watching = Task { [weak self] in
            while let self, self.isWanted, self.scrcpy.isRunning(.screen) {
                await self.look()
                try? await Task.sleep(for: .seconds(1))
            }
            self?.watching = nil
        }
    }

    private func look() async {
        guard let config = scrcpy.requested(for: .screen), case .screen(let options) = config.mode,
              scrcpy.isOverBridge(.screen) == true, !options.flexDisplay, options.recordPath == nil,
              !gameMode.isOn, !gameMode.isSwitching, !gameMode.isRecording(),
              let pid = scrcpy.pid(for: .screen), NSWorkspace.shared.frontmostApplication?.processIdentifier == pid else {
            return follower.forget()
        }
        let now = ProcessInfo.processInfo.systemUptime
        if window != pid {
            window = pid
            follower.opened(at: now)
        }
        let late = latest.flatMap { now - $0.at < Self.delayLasts ? $0.ms : nil }
        guard let change = follower.tick(now: now, lateMs: late, current: options) else { return }
        latest = nil
        let open = await gameMode.reopenAsSwitch { config in
            guard case .screen(let current) = config.mode else { return }
            var next = change.options
            next.screenOff = current.screenOff
            config.mode = .screen(next)
        }
        guard open else { return }
        if change.step == .down {
            gameMode.announce("Lighter picture", "The connection can't keep up. The better one comes back by itself.")
        } else {
            gameMode.announce("Better picture again", "")
        }
    }
}

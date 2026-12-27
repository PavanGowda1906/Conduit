import ConduitHelpers
import Foundation

/// App icons on the PC Mode desktop. Conduit on the phone draws them, below its windows, and keeps them;
/// this side switches them on for a session, adds and removes apps, and tells the phone where the windows
/// are, so that a click on an open app's icon shows its window where it is.
@MainActor
final class PcModeDesktopIcons {
    /// Switches a running desktop at once.
    var isWanted: Bool {
        didSet {
            guard isWanted != oldValue else { return }
            UserDefaults.standard.set(isWanted, forKey: DefaultsKey.pcModeDesktopIcons.rawValue)
            // Icons that come back know no windows.
            sentWindows = []
            if let session { ask(isWanted ? .show(display: session.display) : .hide, failure: "Could not switch the desktop icons") }
            onChange?()
        }
    }
    /// The phone app of this session can draw them.
    private(set) var isSupported = false
    /// The user never had icons on this phone: it wants the first ones (`putFirst`).
    var wantsFirst: Bool { isWanted && answer == .unset && !firstAsked }
    /// What is on the desktop; nil when no icons are shown.
    var packages: [String]? {
        guard isWanted, case .packages(let all) = answer else { return nil }
        return all
    }

    var onChange: (() -> Void)?
    var onError: ((String) -> Void)?

    private struct Session: Equatable {
        let serial: String
        let display: Int
    }

    private let tasks: PhoneTaskClient
    private var session: Session?
    private var answer: DesktopIconsAnswer?
    private var firstAsked = false
    private var queue = SerialTaskQueue()
    private var windows: [DesktopIconWindow] = []
    private var sentWindows: [DesktopIconWindow] = []

    init(tasks: PhoneTaskClient) {
        self.tasks = tasks
        isWanted = UserDefaults.standard.object(forKey: DefaultsKey.pcModeDesktopIcons.rawValue) as? Bool ?? true
    }

    /// The desktop is there.
    func begin(serial: String, display: Int) {
        end()
        session = Session(serial: serial, display: display)
        // Asked in any case: the switch is only there for a phone that can.
        ask(isWanted ? .show(display: display) : .hide)
    }

    func end() {
        queue.cancelAll()
        queue = SerialTaskQueue()
        session = nil
        answer = nil
        isSupported = false
        firstAsked = false
        windows = []
        sentWindows = []
    }

    /// Reads them again: the user may have removed some on the desktop itself.
    func refresh() {
        guard let session, isSupported, isWanted else { return }
        ask(.show(display: session.display))
    }

    func putFirst(_ packages: [String]) {
        guard wantsFirst else { return }
        firstAsked = true
        if !packages.isEmpty { ask(.replace(packages)) }
    }

    func toggle(_ package: String) {
        guard let packages else { return }
        ask(packages.contains(package) ? .remove(package) : .add(package), failure: "Could not change the desktop icons")
    }

    /// Every poll of the windows, top first.
    func windowsAre(_ all: [PhoneTask]) {
        windows = all.filter { AndroidName.isValidPackage($0.package) }.map { DesktopIconWindow(package: $0.package, bounds: $0.bounds) }
        guard packages != nil, windows != sentWindows else { return }
        enqueue { [weak self] session in
            // Several polls may have come and gone.
            guard let self, self.windows != self.sentWindows else { return }
            let now = self.windows
            guard let answer = try? await self.tasks.desktopIcons(serial: session.serial, .windows(now)),
                  self.session == session else { return }
            self.sentWindows = now
            self.take(answer)
        }
    }

    private func ask(_ request: DesktopIconsRequest, failure: String? = nil) {
        enqueue { [weak self] session in
            guard let self else { return }
            do {
                let answer = try await self.tasks.desktopIcons(serial: session.serial, request)
                guard self.session == session else { return }
                self.isSupported = answer != nil
                self.take(answer)
            } catch {
                guard self.session == session, let failure else { return }
                self.onError?("\(failure): \(error.localizedDescription)")
            }
        }
    }

    private func enqueue(_ job: @escaping @MainActor (Session) async -> Void) {
        guard let session else { return }
        queue.enqueue { [weak self] in
            guard !Task.isCancelled, self?.session == session else { return }
            await job(session)
        }
    }

    private func take(_ next: DesktopIconsAnswer?) {
        if let next { answer = next }
        onChange?()
    }
}

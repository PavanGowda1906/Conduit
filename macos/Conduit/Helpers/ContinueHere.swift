import Foundation

/// "Continue here": the app that is open on the phone moves, still running, into a window on this computer. Closing the
/// window sends it back. `continue_here.rs` on Linux has the same rules and test cases.
///
/// The window is scrcpy's own display on the phone, as large and as dense as its screen, and with a touch panel like it
/// (`ScreenTwin`): otherwise Android builds the app's page anew at each move, and a half-typed text or a playing video is
/// gone. Where a phone does not allow that, its whole screen is shown instead, and the app stays where it is.
public enum ContinueHere {
    public static let title = "Continue here"
    public static let detail = "The app that is open on the phone moves to this Mac"
    /// On Home's button, and there from the click until the app is here.
    public static let line = "The app open on the phone"
    public static let moving = "Moving it here…"
    /// Where the app can't move without starting over (`ScrcpyNeeds.canMoveRunningApps`).
    public static let wholeScreenLine = "Shows the phone's whole screen, with the app that is open"
    public static let wholeScreenTitle = "The phone's whole screen is on this Mac"
    public static let wholeScreenDetail = "In a window of its own the app would start over on this phone"
    public static let wholeScreenOnce = "Moving the app alone did not work this time"
    public static let backToPhone = "Back to phone"
    /// The app has a window here already.
    public static func isHereAlready(_ app: String) -> String { "\(app) is open on this Mac already" }

    /// The app in front on the phone's own screen.
    public struct App: Equatable, Sendable {
        public let package: String
        public let taskId: Int
        /// What Android moves: the task's own, never one it shares with another app.
        public let rootTaskId: Int

        public init(package: String, taskId: Int, rootTaskId: Int) {
            self.package = package
            self.taskId = taskId
            self.rootTaskId = rootTaskId
        }
    }

    /// Why nothing moves.
    public enum Obstacle: Error, Equatable, Sendable, CaseIterable {
        case locked, nothingOpen, sharesScreen, hidesItself, conduit, unreadable

        public var title: String {
            switch self {
            case .locked: return "The phone is locked"
            case .nothingOpen: return "No app is open on the phone"
            case .sharesScreen: return "Two apps share the phone's screen"
            case .hidesItself: return "This app stays on the phone"
            case .conduit: return "That is Conduit itself"
            case .unreadable: return "The phone did not say which app is open"
            }
        }

        public var detail: String {
            switch self {
            case .locked: return "Unlock it, then try again"
            case .nothingOpen: return "Open one there, or pick one under Apps"
            case .sharesScreen: return "Make one of them full screen first"
            case .hidesItself: return "It hides its page from computers, so its window would stay black"
            case .conduit: return "Open another app on the phone first"
            case .unreadable: return "Try again"
            }
        }
    }

    // MARK: What the phone says

    static let lockMark = "@@CONDUIT-LOCK@@"
    static let listMark = "@@CONDUIT-APPS@@"

    /// The output of `PhoneShellCommand.appInFront`: what is in front, whether a PIN is due, and the open apps, topmost first.
    public static func appInFront(_ output: String) -> Result<App, Obstacle> {
        guard let lock = output.range(of: lockMark), let list = output.range(of: listMark), lock.upperBound <= list.lowerBound else {
            return .failure(.unreadable)
        }
        let front = output[..<lock.lowerBound].split(whereSeparator: \.isNewline).last.map(String.init)
        // A phone that sleeps may still be open to everyone: only the lock itself counts.
        if front == "LOCKED" || output[lock.upperBound..<list.lowerBound].contains("deviceLocked=1") { return .failure(.locked) }
        if front == "HOME" { return .failure(.nothingOpen) }
        let roots = roots(output[list.upperBound...])
        guard !roots.isEmpty else { return .failure(.unreadable) }
        // A video in a small floating picture lies above the app that is meant.
        guard let top = roots.first(where: { $0.display == 0 && !$0.tasks.isEmpty && $0.mode != "pinned" }) else { return .failure(.nothingOpen) }
        if let type = top.type, type != "standard", type != "undefined" { return .failure(.nothingOpen) }
        guard top.tasks.count == 1, top.mode == nil || top.mode == "fullscreen" || top.mode == "undefined" else { return .failure(.sharesScreen) }
        let task = top.tasks[0]
        guard let package = AndroidName.package(ofComponent: task.component) else { return .failure(.unreadable) }
        if package == companion { return .failure(.conduit) }
        if front == "HIDDEN" { return .failure(.hidesItself) }
        return .success(App(package: package, taskId: task.id, rootTaskId: top.id))
    }

    /// The display a task is on; nil: it is gone. `output`: of `PhoneShellCommand.openApps`.
    public static func display(ofTask taskId: Int, in output: String) -> Int? {
        roots(output[...]).first { root in root.tasks.contains { $0.id == taskId } }?.display
    }

    /// Whether `output` lists anything at all: a phone always has at least its home screen.
    public static func isReadable(_ output: String) -> Bool { !roots(output[...]).isEmpty }

    static let companion = "com.conduit.companion"

    private struct Root {
        let id: Int
        let display: Int
        var mode: String?
        var type: String?
        var tasks: [(id: Int, component: String)] = []
    }

    private static func roots(_ text: Substring) -> [Root] {
        var roots: [Root] = []
        for raw in text.split(whereSeparator: \.isNewline) {
            let line = raw.drop(while: { $0 == " " })
            func value(_ key: String) -> Int? {
                line.split(separator: " ").first { $0.hasPrefix(key) }.flatMap { Int($0.dropFirst(key.count)) }
            }
            if line.hasPrefix("RootTask ") || line.hasPrefix("Stack ") {
                if let id = value("id="), let display = value("displayId=") { roots.append(Root(id: id, display: display)) }
            } else if roots.isEmpty {
                continue
            } else if line.hasPrefix("mWindowingMode=") {
                roots[roots.count - 1].mode = String(line.dropFirst("mWindowingMode=".count))
            } else if line.hasPrefix("mActivityType=") {
                roots[roots.count - 1].type = String(line.dropFirst("mActivityType=".count))
            } else if line.hasPrefix("taskId=") {
                let parts = line.dropFirst("taskId=".count).split(separator: ":", maxSplits: 1)
                guard parts.count == 2, let id = Int(parts[0]) else { continue }
                roots[roots.count - 1].tasks.append((id, String(parts[1].drop(while: { $0 == " " }).prefix(while: { $0 != " " }))))
            }
        }
        return roots
    }

    // MARK: How it went

    public enum Arrival: Equatable, Sendable {
        case here
        /// Android left it where it was.
        case stayed
        /// It ended on the way.
        case ended

        public func title(_ app: String) -> String {
            switch self {
            case .here: return "\(app) is on this Mac now"
            case .stayed: return "\(app) stays on the phone"
            case .ended: return "\(app) had to start again"
            }
        }

        public var detail: String {
            switch self {
            case .here: return "Close its window and it goes back to the phone"
            case .stayed: return "It could not be moved to another screen"
            case .ended: return "It closed on the way to this Mac"
            }
        }
    }

    /// `output`: of `PhoneShellCommand.openApps`, read after the move. Nil: it can't be told yet.
    public static func arrival(ofTask taskId: Int, on display: Int, in output: String) -> Arrival? {
        guard isReadable(output) else { return nil }
        switch self.display(ofTask: taskId, in: output) {
        case display: return .here
        case nil: return .ended
        default: return .stayed
        }
    }
}

import Foundation

// Pure parsers for the phone's window-manager shell output (PC Mode / App Windows). No I/O.
// Formats are the ones verified on Android 16 / OriginOS 6 (scripts/probes/results/V2437-OriginOS6.md).

/// Launcher activities looked up so far. Each phone has its own: the same app may be another build there.
public struct LauncherCache: Equatable, Sendable {
    private var phones: [String: [String: String]] = [:]

    public init() {}

    public subscript(serial: String, package: String) -> String? {
        get { phones[serial]?[package] }
        set { phones[serial, default: [:]][package] = newValue }
    }

    /// Whether anything was forgotten.
    public mutating func forget(_ serial: String) -> Bool {
        phones.removeValue(forKey: serial)?.isEmpty == false
    }
}

/// Android package and component name grammar. Anything that reaches `adb shell` (which the
/// phone's `sh` parses) must pass these checks, so only `[A-Za-z0-9_.]` and one `/` get through; a name
/// with a `$` only within the quotes `PhoneShellCommand` puts around it.
public enum AndroidName {
    /// >= 2 dot-separated segments of `[A-Za-z][A-Za-z0-9_]*`, at most 255 bytes.
    public static func isValidPackage(_ name: String) -> Bool {
        guard !name.isEmpty, name.utf8.count <= 255 else { return false }
        let segments = name.split(separator: ".", omittingEmptySubsequences: false)
        guard segments.count >= 2 else { return false }
        return segments.allSatisfy(isIdentifier)
    }

    /// `pkg/fully.qualified.Class` or the short form `pkg/.Class`. No `$`: the device shell would
    /// expand it, so inner-class activities are rejected.
    public static func isValidComponent(_ component: String) -> Bool {
        !component.contains("$") && isListedComponent(component)
    }

    /// A name as the phone lists it: also an inner class, like `Settings$WifiSettingsActivity`.
    public static func isListedComponent(_ component: String) -> Bool {
        guard component.utf8.count <= 511 else { return false }
        let parts = component.split(separator: "/", omittingEmptySubsequences: false)
        guard parts.count == 2, isValidPackage(String(parts[0])) else { return false }
        var cls = Substring(parts[1])
        if cls.hasPrefix(".") { cls = cls.dropFirst() }
        guard !cls.isEmpty else { return false }
        return cls.split(omittingEmptySubsequences: false) { $0 == "." || $0 == "$" }.allSatisfy(isIdentifier)
    }

    public static func package(ofComponent component: String) -> String? {
        guard isListedComponent(component), let slash = component.firstIndex(of: "/") else { return nil }
        return String(component[..<slash])
    }

    private static func isIdentifier(_ seg: Substring) -> Bool {
        guard let first = seg.unicodeScalars.first, isLetter(first) else { return false }
        return seg.unicodeScalars.allSatisfy { isLetter($0) || ("0"..."9").contains($0) || $0 == "_" }
    }

    private static func isLetter(_ c: Unicode.Scalar) -> Bool {
        ("a"..."z").contains(c) || ("A"..."Z").contains(c)
    }
}

/// A rectangle in Android display pixels, `[left,top][right,bottom]` with right and bottom exclusive.
public struct PixelRect: Equatable, Hashable, Sendable {
    public static let coordinateLimit = 16_384

    public let left: Int
    public let top: Int
    public let right: Int
    public let bottom: Int

    /// `nil` unless every edge is within +-16384 and the rectangle is not empty.
    public init?(left: Int, top: Int, right: Int, bottom: Int) {
        let range = -Self.coordinateLimit...Self.coordinateLimit
        guard range.contains(left), range.contains(top), range.contains(right), range.contains(bottom),
              right > left, bottom > top else { return nil }
        self.left = left
        self.top = top
        self.right = right
        self.bottom = bottom
    }

    public var width: Int { right - left }
    public var height: Int { bottom - top }

    /// `[754,174][1166,906]` as printed by `cmd activity stack list`.
    public static func parseBracketed(_ s: Substring) -> PixelRect? {
        let numbers = s.split(whereSeparator: { $0 == "[" || $0 == "]" || $0 == "," })
        guard numbers.count == 4 else { return nil }
        let v = numbers.compactMap { Int($0) }
        guard v.count == 4 else { return nil }
        return PixelRect(left: v[0], top: v[1], right: v[2], bottom: v[3])
    }
}

public enum TaskWindowingMode: String, Sendable {
    case undefined
    case fullscreen
    case pinned
    case freeform
    case multiWindow = "multi-window"
}

public enum TaskActivityType: String, Sendable {
    case undefined
    case standard
    case home
    case recents
    case assistant
    case dream
}

/// One task from `cmd activity stack list`, optionally enriched with `dumpsys` details.
public struct PhoneTask: Equatable, Sendable {
    public let taskId: Int
    public let rootTaskId: Int
    public let displayId: Int
    /// Base activity, `pkg/fully.qualified.Class`.
    public let component: String
    public let bounds: PixelRect
    public let isVisible: Bool
    /// Position of the task's root on its display: 0 is the top of the z-order.
    public let zOrder: Int
    /// From `dumpsys activity activities`; `nil` when that part of the snapshot was missing.
    public var windowingMode: TaskWindowingMode?
    /// Activity type of the task's root (`home` for launcher tasks).
    public var rootActivityType: TaskActivityType?

    public var package: String { AndroidName.package(ofComponent: component) ?? "" }

    /// The same task at other bounds (R-38: a raise re-sends the tiler's pending target, not the
    /// bounds from the last poll).
    public func withBounds(_ newBounds: PixelRect) -> PhoneTask {
        PhoneTask(taskId: taskId, rootTaskId: rootTaskId, displayId: displayId, component: component, bounds: newBounds,
                  isVisible: isVisible, zOrder: zOrder, windowingMode: windowingMode, rootActivityType: rootActivityType)
    }

    public init(taskId: Int, rootTaskId: Int, displayId: Int, component: String, bounds: PixelRect,
                isVisible: Bool, zOrder: Int, windowingMode: TaskWindowingMode? = nil,
                rootActivityType: TaskActivityType? = nil) {
        self.taskId = taskId
        self.rootTaskId = rootTaskId
        self.displayId = displayId
        self.component = component
        self.bounds = bounds
        self.isVisible = isVisible
        self.zOrder = zOrder
        self.windowingMode = windowingMode
        self.rootActivityType = rootActivityType
    }
}

/// One `* Task{...}` line of `dumpsys activity activities`. Its `A=` field is the task affinity,
/// not the package, so details are joined to tasks by id only.
public struct TaskDetail: Equatable, Sendable {
    public let taskId: Int
    /// `nil` for root tasks.
    public let rootTaskId: Int?
    public let displayId: Int
    public let activityType: TaskActivityType?
    public let windowingMode: TaskWindowingMode?
    public let isVisible: Bool?
}

public enum PhoneTaskParser {
    /// Tasks with a real component, in listing order (top of each display first). Lines that do not
    /// parse are skipped.
    public static func parse(stackList text: String) -> [PhoneTask] {
        var tasks: [PhoneTask] = []
        var root: (id: Int, display: Int, order: Int)?
        var rootsPerDisplay: [Int: Int] = [:]
        for raw in text.split(whereSeparator: \.isNewline) {
            let line = raw.drop(while: { $0 == " " })
            if isRoot(line) {
                root = nil
                let fields = keyValues(line)
                guard let id = fields["id"].flatMap({ Int($0) }),
                      let display = fields["displayId"].flatMap({ Int($0) }), display >= 0 else { continue }
                let order = rootsPerDisplay[display, default: 0]
                rootsPerDisplay[display] = order + 1
                root = (id, display, order)
            } else if line.hasPrefix("taskId="), let root {
                guard let task = parseTaskLine(line, root: root) else { continue }
                tasks.append(task)
            }
        }
        return tasks
    }

    /// `RootTask` lines that carry an id and a display.
    public static func rootTaskCount(stackList text: String) -> Int {
        var count = 0
        for raw in text.split(whereSeparator: \.isNewline) {
            let line = raw.drop(while: { $0 == " " })
            guard isRoot(line) else { continue }
            let fields = keyValues(line)
            if fields["id"].flatMap({ Int($0) }) != nil, fields["displayId"].flatMap({ Int($0) }) != nil { count += 1 }
        }
        return count
    }

    /// Root (2-space) and child (4-space) `* Task{` lines inside `Display #N` sections. The deeper
    /// repeats `dumpsys` prints further down are ignored.
    public static func parse(dumpsysActivities text: String) -> [TaskDetail] {
        var details: [TaskDetail] = []
        var display: Int?
        for raw in text.split(whereSeparator: \.isNewline) {
            if raw.hasPrefix("Display #") {
                display = Int(raw.dropFirst("Display #".count).prefix(while: \.isNumber))
                continue
            }
            guard let display else { continue }
            let indent = raw.prefix(while: { $0 == " " }).count
            let line = raw.dropFirst(indent)
            guard indent == 2 || indent == 4, line.hasPrefix("* Task{") else {
                if indent < 2 { break }
                continue
            }
            guard let hash = line.firstIndex(of: "#"),
                  let id = Int(line[line.index(after: hash)...].prefix(while: \.isNumber)) else { continue }
            let fields = keyValues(line)
            details.append(TaskDetail(
                taskId: id,
                rootTaskId: fields["rootTaskId"].flatMap { Int($0) },
                displayId: fields["displayId"].flatMap { Int($0) } ?? display,
                activityType: fields["type"].flatMap { TaskActivityType(rawValue: String($0)) },
                windowingMode: fields["mode"].flatMap { TaskWindowingMode(rawValue: String($0)) },
                isVisible: fields["visible"].map { $0 == "true" }
            ))
        }
        return details
    }

    /// Adds each task's windowing mode and its root's activity type.
    public static func merge(_ tasks: [PhoneTask], details: [TaskDetail]) -> [PhoneTask] {
        var byId: [Int: TaskDetail] = [:]
        for d in details where byId[d.taskId] == nil { byId[d.taskId] = d }
        return tasks.map { t in
            var t = t
            t.windowingMode = byId[t.taskId]?.windowingMode
            t.rootActivityType = byId[t.rootTaskId]?.activityType ?? byId[t.taskId]?.activityType
            return t
        }
    }

    // MARK: Helpers

    /// Android 12 renamed `Stack` to `RootTask`; the fields are the same.
    private static func isRoot(_ line: Substring) -> Bool {
        line.hasPrefix("RootTask ") || line.hasPrefix("Stack ")
    }

    private static func parseTaskLine(_ line: Substring, root: (id: Int, display: Int, order: Int)) -> PhoneTask? {
        let body = line.dropFirst("taskId=".count)
        guard let colon = body.firstIndex(of: ":"), let id = Int(body[..<colon]), id > 0 else { return nil }
        let rest = body[body.index(after: colon)...].drop(while: { $0 == " " })
        let component = String(rest.prefix(while: { $0 != " " }))
        guard AndroidName.isListedComponent(component) else { return nil }
        let fields = keyValues(rest)
        guard let boundsText = fields["bounds"], let bounds = PixelRect.parseBracketed(boundsText) else { return nil }
        return PhoneTask(taskId: id, rootTaskId: root.id, displayId: root.display, component: component,
                         bounds: bounds, isVisible: fields["visible"] == "true", zOrder: root.order)
    }

    /// `key=value` tokens separated by spaces (or a trailing `}`); the first occurrence wins.
    private static func keyValues(_ line: Substring) -> [Substring: Substring] {
        var out: [Substring: Substring] = [:]
        for token in line.split(separator: " ") {
            guard let eq = token.firstIndex(of: "=") else { continue }
            let key = token[..<eq]
            var value = token[token.index(after: eq)...]
            while value.hasSuffix("}") || value.hasSuffix(",") { value = value.dropLast() }
            if out[key] == nil { out[key] = value }
        }
        return out
    }
}

/// The PC Mode task poll: `cmd activity stack list` and the filtered `dumpsys` Task lines in one
/// `adb shell` round trip, separated by `marker`.
public enum PhoneTaskSnapshot {
    public static let marker = "@@CONDUIT-TASK-MODES@@"

    public static func parse(_ output: String) -> [PhoneTask] {
        guard let range = output.range(of: marker) else {
            return PhoneTaskParser.parse(stackList: output)
        }
        let tasks = PhoneTaskParser.parse(stackList: String(output[..<range.lowerBound]))
        let details = PhoneTaskParser.parse(dumpsysActivities: String(output[range.upperBound...]))
        return PhoneTaskParser.merge(tasks, details: details)
    }

    public enum ParseError: Error, Equatable, Sendable {
        /// The second half (windowing modes) never arrived.
        case markerMissing
        /// The stack-list half has no `RootTask` line. A real phone always has at least one, so
        /// this is a failed read, not "no windows".
        case noRootTasks
    }

    /// `parse`, but a snapshot that cannot be a real phone's throws instead of returning `[]` (R-30):
    /// an empty first half used to empty the taskbar and start a desktop repair that hid every window.
    public static func parseChecked(_ output: String) throws -> [PhoneTask] {
        guard let range = output.range(of: marker) else { throw ParseError.markerMissing }
        let stackList = String(output[..<range.lowerBound])
        guard PhoneTaskParser.rootTaskCount(stackList: stackList) > 0 else { throw ParseError.noRootTasks }
        let details = PhoneTaskParser.parse(dumpsysActivities: String(output[range.upperBound...]))
        return PhoneTaskParser.merge(PhoneTaskParser.parse(stackList: stackList), details: details)
    }
}

/// Which tasks on the PC Mode display are user windows.
public enum PcModeTasks {
    /// Conduit's desktop (wallpaper, clock, status pill) that sits fullscreen behind the freeform windows.
    public static let desktopComponent = "com.conduit.companion/com.conduit.companion.DesktopActivity"

    /// Conduit's launch-with-bounds trampoline. It finishes at once but can show up for one poll.
    public static let launchTrampolineComponent = "com.conduit.companion/com.conduit.companion.DesktopLaunchActivity"

    /// App windows on `display`, top first. Leaves out the desktop, the launch trampoline, launcher
    /// (home) tasks, and tasks whose windowing mode is known and not freeform or fullscreen.
    public static func windows(in tasks: [PhoneTask], display: Int) -> [PhoneTask] {
        tasks
            .filter { $0.displayId == display }
            .filter { $0.component != desktopComponent && $0.component != launchTrampolineComponent }
            .filter { $0.rootActivityType != .home && $0.rootActivityType != .recents }
            .filter { t in
                guard let mode = t.windowingMode else { return true }
                return mode == .freeform || mode == .fullscreen
            }
            .sorted { $0.zOrder < $1.zOrder }
    }

    /// Where window number `index` opens on `display`: half its width and 72 % of its height, each a
    /// little further down and right (DesktopWindowBounds.kt). `nil` without Conduit's desktop, whose
    /// size is the display's.
    public static func cascade(in tasks: [PhoneTask], display: Int, index: Int) -> PixelRect? {
        guard let desktop = tasks.first(where: { $0.component == desktopComponent && $0.displayId == display }) else { return nil }
        let w = Double(desktop.bounds.width), h = Double(desktop.bounds.height)
        let width = max(w * 0.5, min(w, 480)), height = max(h * 0.72, min(h, 480))
        let step = Double(index % 6) * h * 0.04
        let left = Int(max(0, min(w * 0.12 + step, w - width)).rounded())
        let top = Int(max(0, min(h * 0.06 + step, h - height)).rounded())
        return PixelRect(left: left, top: top, right: left + Int(width.rounded()), bottom: top + Int(height.rounded()))
    }
}

/// Follows the apps on a phone whose display can't be told to open windows (stock Android up to 15). Each one is
/// asked to be a window when it starts; only the list of windows tells what became of it.
public struct OldPhoneWindows: Equatable, Sendable {
    public enum News: Equatable, Sendable {
        /// Apps are windows after all.
        case windows
        /// Apps stay full screen.
        case fullScreenOnly
        /// An app that was open on the phone came over as it was: Android makes no window of it.
        case cameFullScreen
    }

    private var onPhone: Set<String> = []
    /// Apps that were open on the phone's own screen, and whether that was said.
    private var cameOver: [String: Bool] = [:]
    private var windows: Bool?

    public init() {}

    /// The user opens `package`.
    public mutating func opening(_ package: String) {
        cameOver[package] = onPhone.contains(package) ? false : nil
    }

    public mutating func polled(_ all: [PhoneTask], display: Int) -> [News] {
        onPhone = Set(PcModeTasks.windows(in: all, display: 0).map(\.package))
        let here = PcModeTasks.windows(in: all, display: display)
        var news: [News] = []
        let full = here.filter { $0.windowingMode == .fullscreen }.map(\.package)
        for package in full where cameOver[package] == false {
            cameOver[package] = true
            news.append(.cameFullScreen)
        }
        if here.contains(where: { $0.windowingMode == .freeform }), windows != true {
            windows = true
            news.append(.windows)
        } else if windows == nil, full.contains(where: { cameOver[$0] == nil }) {
            windows = false
            news.append(.fullScreenOnly)
        }
        return news
    }
}

/// `[server] INFO: New display: 1920x1080/160 (id=37)`, printed by the scrcpy server.
public struct VirtualDisplayInfo: Equatable, Sendable {
    public let width: Int
    public let height: Int
    public let dpi: Int
    public let displayId: Int

    public init(width: Int, height: Int, dpi: Int, displayId: Int) {
        self.width = width
        self.height = height
        self.dpi = dpi
        self.displayId = displayId
    }

    public static func parse(line: String) -> VirtualDisplayInfo? {
        guard let start = line.range(of: "New display: ") else { return nil }
        let rest = line[start.upperBound...]
        guard let x = rest.firstIndex(of: "x"), let slash = rest.firstIndex(of: "/"),
              let open = rest.range(of: " (id="), let close = rest.firstIndex(of: ")"),
              x < slash, slash < open.lowerBound, open.upperBound <= close,
              let w = Int(rest[..<x]), let h = Int(rest[rest.index(after: x)..<slash]),
              let dpi = Int(rest[rest.index(after: slash)..<open.lowerBound]),
              let id = Int(rest[open.upperBound..<close]),
              (1...16_384).contains(w), (1...16_384).contains(h), (1...2_000).contains(dpi), id > 0 else { return nil }
        return VirtualDisplayInfo(width: w, height: h, dpi: dpi, displayId: id)
    }
}

/// Last line of `cmd package resolve-activity --brief ... <package>`, e.g. `com.android.settings/.Settings`.
public enum LauncherComponent {
    public static func parse(resolveActivityOutput output: String, package: String) -> String? {
        guard let last = output.split(whereSeparator: \.isNewline).last?.trimmingCharacters(in: .whitespaces),
              AndroidName.isValidComponent(last), AndroidName.package(ofComponent: last) == package else { return nil }
        return last
    }
}

public enum DisplayWindowingMode: Int, Sendable {
    case fullscreen = 1
    case freeform = 5

    /// `display windowing mode=freeform for displayId=50`.
    public static func parse(reply: String) -> (mode: TaskWindowingMode, displayId: Int)? {
        guard let m = reply.range(of: "display windowing mode="), let d = reply.range(of: " for displayId=") else { return nil }
        guard m.upperBound <= d.lowerBound,
              let mode = TaskWindowingMode(rawValue: String(reply[m.upperBound..<d.lowerBound])),
              let id = Int(reply[d.upperBound...].prefix(while: \.isNumber)) else { return nil }
        return (mode, id)
    }
}

/// `dumpsys SurfaceFlinger` lines `Display <id> (virtual, "scrcpy")` and
/// `layerFilter={layerStack=<n> ...}`. `screencap -d` wants the SurfaceFlinger id, and a virtual
/// display's layer stack equals its logical display id.
public enum SurfaceFlingerDisplays {
    public static func parse(_ text: String) -> [Int: UInt64] {
        var out: [Int: UInt64] = [:]
        var current: UInt64?
        for raw in text.split(whereSeparator: \.isNewline) {
            let line = raw.drop(while: { $0 == " " })
            if line.hasPrefix("Display ") {
                let rest = line.dropFirst("Display ".count)
                let digits = rest.prefix(while: \.isNumber)
                current = rest.dropFirst(digits.count).hasPrefix(" (") ? UInt64(digits) : nil
            } else if let id = current, let r = line.range(of: "layerStack=") {
                if let stack = Int(line[r.upperBound...].prefix(while: \.isNumber)), out[stack] == nil {
                    out[stack] = id
                }
                current = nil
            }
        }
        return out
    }
}

/// `[V] volume is 7 in range [0..15]` from `cmd media_session volume --stream 3 --get`.
public struct MediaVolume: Equatable, Sendable {
    public let level: Int
    public let min: Int
    public let max: Int

    public init(level: Int, min: Int, max: Int) {
        self.level = level
        self.min = min
        self.max = max
    }
    public static func parse(_ output: String) -> MediaVolume? {
        for line in output.split(whereSeparator: \.isNewline).reversed() {
            guard let r = line.range(of: "volume is ") else { continue }
            let rest = line[r.upperBound...]
            guard let inRange = rest.range(of: " in range ["), let dots = rest.range(of: ".."),
                  let close = rest.lastIndex(of: "]"), inRange.upperBound <= dots.lowerBound, dots.upperBound <= close,
                  let level = Int(rest[..<inRange.lowerBound]),
                  let lo = Int(rest[inRange.upperBound..<dots.lowerBound]),
                  let hi = Int(rest[dots.upperBound..<close]),
                  lo <= level, level <= hi else { return nil }
            return MediaVolume(level: level, min: lo, max: hi)
        }
        return nil
    }
}

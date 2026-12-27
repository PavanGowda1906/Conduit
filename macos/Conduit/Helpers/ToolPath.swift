import Foundation

/// adb and scrcpy on this Mac: the path the user typed in Settings, else the usual places. A path is only
/// looked at, never run to find out what it is.
public enum ToolPath: String, CaseIterable, Sendable {
    case adb, scrcpy

    public enum Check: Equatable, Sendable {
        /// Nothing typed: the usual places.
        case automatic
        case usable(String)
        /// Why not, in words for the row.
        case refused(String)
    }

    public var key: DefaultsKey { self == .adb ? .toolAdbPath : .toolScrcpyPath }

    public static func check(_ text: String, home: String = NSHomeDirectory(), files: FileManager = .default) -> Check {
        var path = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !path.isEmpty else { return .automatic }
        if path == "~" || path.hasPrefix("~/") { path = home + path.dropFirst() }
        guard path.hasPrefix("/"), !path.contains("\0") else { return .refused("Type the whole path, starting with /") }
        var isFolder: ObjCBool = false
        guard files.fileExists(atPath: path, isDirectory: &isFolder) else { return .refused("There is nothing at this path") }
        guard !isFolder.boolValue else { return .refused("This is a folder. Add the program's name") }
        guard files.isExecutableFile(atPath: path) else { return .refused("This file is not a program") }
        return .usable(path)
    }

    /// The typed path while it can be used; a tool that was moved or removed falls back to the usual places.
    public func custom(in defaults: UserDefaults = .standard) -> String? {
        guard let text = defaults.string(forKey: key.rawValue), case .usable(let path) = Self.check(text) else { return nil }
        return path
    }

    /// Empty goes back to finding it. A path that can't be used is not stored.
    @discardableResult
    public func store(_ text: String, in defaults: UserDefaults = .standard) -> Check {
        let check = Self.check(text)
        switch check {
        case .automatic: defaults.removeObject(forKey: key.rawValue)
        case .usable(let path): defaults.set(path, forKey: key.rawValue)
        case .refused: break
        }
        return check
    }

    public func find(_ usual: [String], in defaults: UserDefaults = .standard) -> String? {
        custom(in: defaults) ?? usual.first { FileManager.default.isExecutableFile(atPath: $0) }
    }
}

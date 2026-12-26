import Foundation

// Rules of the Files tab that need neither the phone nor a view (same rules as the Linux app's
// `ui/phonefs`), unit-tested by `swift test`. File names appear in texts for the user, never in logs.

/// One file or folder on the phone. The app's `FileItem` conforms.
public protocol PhoneFile: Sendable {
    /// Virtual path; `/` is the phone's shared storage.
    var path: String { get }
    var name: String { get }
    var isDir: Bool { get }
    var size: UInt64 { get }
    var mtimeMs: Int64 { get }
    var mime: String { get }
}

public enum PhoneFiles {
    // MARK: Names and paths

    /// `4812` -> `4,812`.
    public static func grouped(_ n: Int) -> String {
        var out = ""
        for (i, digit) in String(n).reversed().enumerated() {
            if i > 0, i % 3 == 0, digit != "-" { out.append(",") }
            out.append(digit)
        }
        return String(out.reversed())
    }

    public static func itemsText(_ n: Int) -> String { n == 1 ? "1 item" : "\(grouped(n)) items" }

    public static func filesText(_ n: Int) -> String { n == 1 ? "1 file" : "\(grouped(n)) files" }

    /// `photo.jpg` or `12 items`.
    public static func title(count: Int, first: String?) -> String {
        if count == 1, let first { return first }
        return itemsText(count)
    }

    /// The name split for numbering: `("a", ".txt")`; dot files and folders stay whole.
    public static func split(_ name: String) -> (stem: String, ending: String) {
        guard let dot = name.lastIndex(of: "."), dot != name.startIndex else { return (name, "") }
        return (String(name[..<dot]), String(name[dot...]))
    }

    /// `name`, or `name (2)` and so on until nothing in `taken` (lower-cased) has it: the phone's
    /// storage ignores case.
    public static func freeName(_ name: String, taken: Set<String>) -> String {
        guard taken.contains(name.lowercased()) else { return name }
        let (stem, ending) = split(name)
        var n = 2
        while taken.contains("\(stem) (\(n))\(ending)".lowercased()) { n += 1 }
        return "\(stem) (\(n))\(ending)"
    }

    public static func join(_ dir: String, _ name: String) -> String {
        dir == "/" ? "/\(name)" : "\(dir)/\(name)"
    }

    /// One plain path component: a name from the phone or this Mac can never lead elsewhere.
    public static func isPlain(_ name: String) -> Bool {
        !name.isEmpty && name != "." && name != ".." && !name.contains("/") && !name.contains("\0")
    }

    /// A phone file inside the mounted storage; nil when its path would lead out of it.
    public static func url(of path: String, below mount: URL) -> URL? {
        let parts = path.split(separator: "/").map(String.init)
        guard !parts.isEmpty, parts.allSatisfy(isPlain) else { return nil }
        return parts.reduce(mount) { $0.appendingPathComponent($1) }
    }

    /// A folder as it is called in a sentence.
    public static func folderName(_ path: String) -> String {
        path.split(separator: "/").last.map(String.init) ?? "the top of the phone's storage"
    }

    // MARK: Moving and deleting

    public struct Move: Equatable, Sendable {
        public let from: String
        public let to: String

        public init(from: String, to: String) {
            self.from = from
            self.to = to
        }

        public var undone: Move { Move(from: to, to: from) }
    }

    /// Where each item lands when `items` move into `dest`. Ones that cannot move are left out:
    /// already there, a folder into itself, a storage root.
    public static func moves(_ items: [some PhoneFile], into dest: String) -> [Move] {
        items.compactMap { item in
            guard !FormatHelpers.isProtectedRoot(item.path), isPlain(item.name),
                  FormatHelpers.parentPath(of: item.path) != dest,
                  item.path != dest, !dest.hasPrefix(item.path + "/") else { return nil }
            return Move(from: item.path, to: join(dest, item.name))
        }
    }

    /// All or nothing: with one storage root among them, nothing may be deleted.
    public static func mayDelete(_ items: [some PhoneFile]) -> Bool {
        !items.isEmpty && !items.contains { FormatHelpers.isProtectedRoot($0.path) }
    }

    public static func deleteQuestion(_ items: [some PhoneFile]) -> String {
        if items.count == 1, let one = items.first {
            return "Delete \"\(one.name)\"\(one.isDir ? " and everything in it" : "")? This cannot be undone."
        }
        let folders = items.contains(where: \.isDir) ? " Folders go with everything in them." : ""
        return "Delete \(itemsText(items.count))?\(folders) This cannot be undone."
    }

    // MARK: Wording

    /// `3 selected · 24 MB`; a single one by its name. Folders have no size to add.
    public static func selectionText(_ items: [some PhoneFile]) -> String {
        let bytes = items.filter { !$0.isDir }.reduce(UInt64(0)) { $0 &+ $1.size }
        if items.count == 1, let one = items.first {
            return one.isDir ? one.name : "\(one.name) · \(FormatHelpers.formatBytes(bytes))"
        }
        let count = "\(grouped(items.count)) selected"
        return bytes == 0 ? count : "\(count) · \(FormatHelpers.formatBytes(bytes))"
    }

    /// `"a.txt" is already there` and what is in the way.
    public static func conflictQuestion(names: [String], folder: String) -> (title: String, message: String) {
        let place = folder == "/" ? "The phone's storage" : folderName(folder)
        if names.count == 1, let one = names.first {
            return ("\"\(one)\" is already there", "\(place) has something with this name.")
        }
        let some = names.prefix(3).map { "\"\($0)\"" }.joined(separator: ", ")
        return ("\(itemsText(names.count)) are already there",
                "\(place) has things named \(some)\(names.count > 3 ? " and more" : "").")
    }

    public static func usedText(used: UInt64, total: UInt64) -> String {
        "\(FormatHelpers.formatBytes(used)) used of \(FormatHelpers.formatBytes(total))"
    }
}

// MARK: - Selection

/// The selected files, by path, with Finder's rules for a click with ⌘ or ⇧.
public struct FileSelection: Equatable, Sendable {
    public private(set) var paths: Set<String> = []
    /// Where a ⇧-click counts from.
    private var anchor: String?

    public init() {}

    public var isEmpty: Bool { paths.isEmpty }
    public var count: Int { paths.count }
    public func contains(_ path: String) -> Bool { paths.contains(path) }

    /// `order` is the list as shown.
    public mutating func click(_ path: String, command: Bool = false, shift: Bool = false, in order: [String]) {
        if shift, let anchor, let from = order.firstIndex(of: anchor), let to = order.firstIndex(of: path) {
            let range = Set(order[min(from, to)...max(from, to)])
            paths = command ? paths.union(range) : range
        } else if command {
            if paths.remove(path) == nil {
                paths.insert(path)
                anchor = path
            } else if anchor == path {
                anchor = nil
            }
        } else {
            paths = [path]
            anchor = path
        }
    }

    public mutating func selectAll(_ order: [String]) {
        paths = Set(order)
        if anchor.map(paths.contains) != true { anchor = order.first }
    }

    public mutating func clear() {
        paths = []
        anchor = nil
    }

    /// The list changed: what is no longer in it is no longer selected.
    public mutating func keep(only order: [String]) {
        guard !paths.isEmpty else { return }
        paths.formIntersection(order)
        if let anchor, !paths.contains(anchor) { self.anchor = nil }
    }
}

/// A mouse press on a file, as Finder takes it: it selects at once, except on a file that is
/// already selected, where a drag of the whole selection may follow.
public struct FilePress: Equatable, Sendable {
    /// Points the mouse may move before a press is a drag.
    public static let dragDistance = 4.0

    public let command: Bool
    public let shift: Bool
    public let selectsOnDown: Bool
    /// The second click of a double-click opens when the button is let go.
    public let opensOnUp: Bool

    public init(isSelected: Bool, command: Bool, shift: Bool, clicks: Int) {
        self.command = command
        self.shift = shift
        opensOnUp = clicks == 2 && !command && !shift
        selectsOnDown = !isSelected || shift
    }
}

/// What a key does on the Files page.
public enum FilesKey: Equatable, Sendable {
    case selectAll, clearSelection, quickLook, delete

    public struct Context: Equatable, Sendable {
        /// The cursor is in a text field, or a sheet or question is open: every key is theirs.
        public var isBusyElsewhere = false
        /// The user walks the controls with Tab and arrows: Space presses the control in focus.
        public var isKeyboardNavigating = false
        public var hasItems = false
        public var hasSelection = false

        public init(isBusyElsewhere: Bool = false, isKeyboardNavigating: Bool = false,
                    hasItems: Bool = false, hasSelection: Bool = false) {
            self.isBusyElsewhere = isBusyElsewhere
            self.isKeyboardNavigating = isKeyboardNavigating
            self.hasItems = hasItems
            self.hasSelection = hasSelection
        }
    }

    /// `character` ignores modifiers; nil lets the key go on its way.
    public static func action(keyCode: UInt16, character: String?, command: Bool, otherModifiers: Bool,
                              in context: Context) -> FilesKey? {
        guard !context.isBusyElsewhere, !otherModifiers else { return nil }
        if command {
            if character?.lowercased() == "a" { return context.hasItems ? .selectAll : nil }
            // ⌘⌫, as in Finder. The question comes first.
            return keyCode == 0x33 && context.hasSelection ? .delete : nil
        }
        guard context.hasSelection else { return nil }
        switch keyCode {
        case 0x35: return .clearSelection
        case 0x31: return context.isKeyboardNavigating ? nil : .quickLook
        default: return nil
        }
    }
}

// MARK: - List or tiles

public enum FilesLayout: String, Sendable, CaseIterable {
    case list, tiles

    public var other: FilesLayout { self == .list ? .tiles : .list }

    public static func stored(_ key: DefaultsKey, in defaults: UserDefaults, fallback: FilesLayout) -> FilesLayout {
        defaults.string(forKey: key.rawValue).flatMap(FilesLayout.init) ?? fallback
    }

    public func store(_ key: DefaultsKey, in defaults: UserDefaults) {
        defaults.set(rawValue, forKey: key.rawValue)
    }
}

// MARK: - Small pictures

/// A picture is known by its path and by what it held: a replaced file gets a new one.
public struct FileThumbKey: Hashable, Sendable {
    /// Longest edge asked for in rows and in tiles (the phone allows at most 256).
    public static let row: UInt16 = 96
    public static let tile: UInt16 = 256

    public let path: String
    public let mtimeMs: Int64
    public let size: UInt64
    public let px: UInt16

    /// nil for what has no picture.
    public init?(_ file: some PhoneFile, px: UInt16) {
        guard !file.isDir, file.mime.hasPrefix("image/") || file.mime.hasPrefix("video/") else { return nil }
        path = file.path
        mtimeMs = file.mtimeMs
        size = file.size
        self.px = px
    }
}

/// Which pictures are asked for next: the newest wish first, a few at a time. One that scrolled
/// away before its turn costs nothing.
public struct ThumbQueue<Key: Hashable> {
    public let limit: Int
    private var wishes: [Key: Int] = [:]
    private var line: [Key] = []
    private var running: Set<Key> = []

    public init(limit: Int) { self.limit = limit }

    public mutating func want(_ key: Key) {
        wishes[key, default: 0] += 1
        guard wishes[key] == 1, !running.contains(key) else { return }
        line.append(key)
    }

    public mutating func drop(_ key: Key) {
        guard let n = wishes[key] else { return }
        wishes[key] = n > 1 ? n - 1 : nil
        if n == 1 { line.removeAll { $0 == key } }
    }

    /// The next one to fetch, or nil while enough are on their way.
    public mutating func next() -> Key? {
        guard running.count < limit, let key = line.popLast() else { return nil }
        running.insert(key)
        return key
    }

    public mutating func finished(_ key: Key) {
        running.remove(key)
        wishes[key] = nil
    }

    /// Another phone: nothing asked for so far matters. What runs is waited for by nobody.
    public mutating func clear() {
        wishes = [:]
        line = []
        running = []
    }
}

public enum ThumbBudget {
    public static let bytes = 48 * 1024 * 1024

    /// Which of `(key, last use, bytes)` to let go so that the rest fits, oldest first.
    public static func evict<Key>(_ held: [(key: Key, used: UInt64, bytes: Int)], budget: Int = bytes) -> [Key] {
        var sum = held.reduce(0) { $0 + $1.bytes }
        var out: [Key] = []
        for entry in held.sorted(by: { $0.used < $1.used }) {
            guard sum > budget else { break }
            sum -= entry.bytes
            out.append(entry.key)
        }
        return out
    }
}

// MARK: - Quick Look

public enum FilePreview {
    /// Files up to this size are read without a transfer of their own (the core's cap).
    public static let smallBytes: UInt64 = 16 * 1024 * 1024
    /// The whole file has to come over first: more than this is no quick look.
    public static let maxBytes: UInt64 = 1024 * 1024 * 1024
    /// Text is shown up to this size.
    public static let maxTextBytes: UInt64 = 1024 * 1024

    private static let shown: Set<String> = [
        "jpg", "jpeg", "png", "gif", "heic", "heif", "webp", "bmp", "tif", "tiff", "dng", "avif",
        "mp4", "m4v", "mov", "mp3", "m4a", "aac", "wav", "aif", "aiff", "caf", "flac",
        "pdf", "rtf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "pages", "numbers", "key",
    ]
    private static let text: Set<String> = [
        "txt", "text", "log", "md", "csv", "tsv", "json", "xml", "yml", "yaml", "ini", "cfg", "conf", "srt", "vtt",
        "html", "htm", "xhtml", "css", "js", "ts", "sh", "py", "java", "kt", "c", "h", "cpp", "rs", "swift", "sql",
    ]

    /// The name of the temporary copy Quick Look gets, or nil when there is nothing to show.
    ///
    /// Decided by the name's ending alone, because that is what Quick Look goes by. Web pages and
    /// scripts become plain text, so nothing in them runs or loads anything; formats that point to
    /// other addresses (playlists, SVG, web archives) are left out.
    public static func copyName(for file: some PhoneFile) -> String? {
        guard !file.isDir, file.size > 0, file.size <= maxBytes else { return nil }
        let name = HandoffFileNames.sanitize(file.name, fallback: "File")
        let ending = (name as NSString).pathExtension.lowercased()
        if shown.contains(ending) { return name }
        guard text.contains(ending) || (ending.isEmpty && file.mime.hasPrefix("text/")),
              file.size <= maxTextBytes else { return nil }
        return ending == "txt" ? name : "\(name).txt"
    }
}

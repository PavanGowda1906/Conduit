import Foundation

/// Pure policy for wireless handoff (no I/O, no logging): URL scheme allowlist, safe file names,
/// the jailed `~/Downloads/Conduit/` destination planner, and how an incoming phone share is
/// described to the user. Shared between the app and `ConduitHelpersTests`.
public enum HandoffUrlPolicy {
    public static let maxLength = 2048

    /// Returns a URL only for `http`/`https` with a non-empty host, no whitespace or control
    /// characters, and a bounded length. Everything else (`file`, `javascript`, `intent`,
    /// `data`, custom schemes…) is rejected.
    public static func validated(_ raw: String) -> URL? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, trimmed.utf8.count <= maxLength else { return nil }
        for scalar in trimmed.unicodeScalars {
            if CharacterSet.whitespacesAndNewlines.contains(scalar) || CharacterSet.controlCharacters.contains(scalar) {
                return nil
            }
        }
        guard let url = URL(string: trimmed),
              let scheme = url.scheme?.lowercased(),
              scheme == "http" || scheme == "https",
              let host = url.host, !host.isEmpty
        else { return nil }
        return url
    }
}

public enum HandoffFileNames {
    public static let maxNameBytes = 180

    /// Reduces a phone-supplied name to one safe path component: no directories, no control
    /// characters, no leading dots, bounded length with the extension kept.
    public static func sanitize(_ raw: String, fallback: String = "Shared File") -> String {
        var name = raw.replacingOccurrences(of: "\\", with: "/")
        name = name.split(separator: "/", omittingEmptySubsequences: true).last.map(String.init) ?? ""
        name = String(name.unicodeScalars.filter { !CharacterSet.controlCharacters.contains($0) })
        name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        while name.hasPrefix(".") { name.removeFirst() }
        if name.isEmpty || name == ".." { return fallback }

        let ext = (name as NSString).pathExtension
        var base = (name as NSString).deletingPathExtension
        let suffix = ext.isEmpty ? "" : "." + ext
        while (base + suffix).utf8.count > maxNameBytes, !base.isEmpty { base.removeLast() }
        if base.isEmpty { return fallback }
        return base + suffix
    }
}

extension HandoffFileNames {
    /// Extensions that launch code or installers when opened. Files with these are only revealed in
    /// Finder, never opened straight from a handoff toast.
    /// F-58: also scripts for other shells and runtimes, AppleScript, system plug-ins and
    /// bundles, disk images, configuration profiles and local web pages (they run script with
    /// `file://` access).
    private static let riskyExtensions: Set<String> = [
        "app", "command", "sh", "zsh", "bash", "csh", "ksh", "tcsh", "fish", "tool", "pkg", "mpkg",
        "dmg", "iso", "img", "sparseimage", "sparsebundle", "scpt", "scptd", "applescript", "osax",
        "workflow", "action", "jar", "class", "exe", "bat", "cmd", "com", "msi", "pif", "terminal",
        "webloc", "url", "inetloc", "fileloc", "py", "pyc", "pl", "rb", "php", "lua", "tcl", "swift",
        "js", "jse", "vbs", "ps1", "apk", "kext", "prefpane", "plugin", "bundle", "framework",
        "dylib", "so", "service", "qlgenerator", "saver", "mobileconfig", "configprofile",
        "html", "htm", "xhtml", "shtml", "svg", "xml", "desktop", "lnk", "scr", "hta", "wsf",
    ]

    public static func isRiskyToOpen(_ name: String) -> Bool {
        riskyExtensions.contains((name as NSString).pathExtension.lowercased())
    }

    /// A phone screenshot's file name for the Mac (F-58): sanitized like every handoff name, and
    /// always ending in the image extension its MIME type implies, so a hostile name can never
    /// save something that opens as code.
    public static func screenshotName(_ raw: String, mime: String) -> String {
        let ext = mime.lowercased() == "image/jpeg" ? "jpg" : "png"
        let safe = sanitize(raw, fallback: "Screenshot.\(ext)")
        let current = (safe as NSString).pathExtension.lowercased()
        if ["png", "jpg", "jpeg", "heic", "heif", "webp", "avif"].contains(current) { return safe }
        let base = (safe as NSString).deletingPathExtension
        return (base.isEmpty ? "Screenshot" : base) + "." + ext
    }
}

public enum HandoffDestination {
    /// Conduit's own folder in Downloads.
    public static let folderName = "Conduit"

    /// Where a file from the phone is, in words: `Downloads/Conduit`, or `Downloads`.
    public static func place(of file: URL) -> String {
        let folder = file.deletingLastPathComponent().lastPathComponent
        return folder == folderName ? "Downloads/\(folderName)" : folder
    }

    /// A not-yet-existing file below `root`, adding " (2)", " (3)"… instead of overwriting.
    /// Returns nil if the resolved path would leave `root`.
    public static func unique(in root: URL, name: String, exists: (URL) -> Bool) -> URL? {
        let safe = HandoffFileNames.sanitize(name)
        let ns = safe as NSString
        let base = ns.deletingPathExtension
        let ext = ns.pathExtension
        let rootPath = root.standardizedFileURL.path
        for index in 1...999 {
            let leaf = index == 1 ? safe : (ext.isEmpty ? "\(base) (\(index))" : "\(base) (\(index)).\(ext)")
            let candidate = root.appendingPathComponent(leaf, isDirectory: false).standardizedFileURL
            guard candidate.path.hasPrefix(rootPath + "/"), candidate.deletingLastPathComponent().path == rootPath else {
                return nil
            }
            if !exists(candidate) { return candidate }
        }
        return nil
    }
}

/// A share the phone pushed, with FFI types flattened so the policy stays testable.
public enum IncomingShare: Equatable, Sendable {
    case url(String)
    case text(String)
    case clipboard(String)
    case files([IncomingFile])
}

public struct IncomingFile: Equatable, Sendable {
    public let name: String
    public let mime: String
    public let sizeBytes: UInt64

    public init(name: String, mime: String, sizeBytes: UInt64) {
        self.name = name
        self.mime = mime
        self.sizeBytes = sizeBytes
    }
}

public enum HandoffAction: Equatable, Sendable {
    case open
    case copy
    case reveal
}

public struct HandoffPresentation: Equatable, Sendable {
    public enum Kind: Equatable, Sendable { case link, text, clipboard, files }

    public let kind: Kind
    public let title: String
    public let detail: String
    public let actions: [HandoffAction]
    /// Validated URL for `.link`.
    public let url: URL?
    /// Sanitized file names for `.files`, in order.
    public let safeNames: [String]
}

public enum HandoffPlanner {
    public static let maxClipboardBytes = 64 * 1024
    public static let maxFileBytes: UInt64 = 4 * 1024 * 1024 * 1024
    public static let maxFiles = 32

    /// Returns nil for anything that must be dropped (non-http(s) URL, empty text, bad file list).
    public static func present(_ share: IncomingShare) -> HandoffPresentation? {
        switch share {
        case .url(let raw):
            guard let url = HandoffUrlPolicy.validated(raw) else { return nil }
            return HandoffPresentation(
                kind: .link, title: "Link from phone", detail: url.host ?? "",
                actions: [.open, .copy], url: url, safeNames: []
            )
        case .text(let text):
            guard !text.isEmpty, text.utf8.count <= maxClipboardBytes else { return nil }
            return HandoffPresentation(
                kind: .text, title: "Text from phone", detail: preview(text),
                actions: [.copy], url: nil, safeNames: []
            )
        case .clipboard(let text):
            guard !text.isEmpty, text.utf8.count <= maxClipboardBytes else { return nil }
            return HandoffPresentation(
                kind: .clipboard, title: "Phone clipboard copied", detail: "\(text.count) characters",
                actions: [], url: nil, safeNames: []
            )
        case .files(let files):
            guard !files.isEmpty, files.count <= maxFiles, files.allSatisfy({ $0.sizeBytes <= maxFileBytes }) else {
                return nil
            }
            let names = files.enumerated().map { HandoffFileNames.sanitize($0.element.name, fallback: "Shared File \($0.offset + 1)") }
            let total = files.reduce(UInt64(0)) { $0 + $1.sizeBytes }
            let detail = files.count == 1
                ? "\(names[0]) · \(FormatHelpers.formatBytes(total))"
                : "\(files.count) files · \(FormatHelpers.formatBytes(total))"
            let canOpen = !names.contains(where: HandoffFileNames.isRiskyToOpen)
            return HandoffPresentation(
                kind: .files, title: files.count == 1 ? "File from phone" : "Files from phone",
                detail: detail, actions: canOpen ? [.open, .reveal, .copy] : [.reveal, .copy],
                url: nil, safeNames: names
            )
        }
    }

    private static func preview(_ text: String) -> String {
        let flat = text.replacingOccurrences(of: "\n", with: " ")
        return flat.count > 90 ? String(flat.prefix(90)) + "…" : flat
    }
}

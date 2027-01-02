import Foundation

/// A small Mac app that stands for an app of the phone: the Dock, Spotlight and Launchpad show it like any other. It only
/// hands Conduit a file of its own (`note`), so no web page can ask for an app this way, as an address of Conduit's own
/// would let it. Blocking file I/O: call off the main actor.
public enum PhoneAppBundle {
    /// What the bundle says about itself.
    public struct Note: Codable, Equatable, Sendable {
        public var package: String
        public var label: String

        public init(package: String, label: String) {
            self.package = package
            self.label = label
        }
    }

    public static let folderName = "Phone Apps"
    public static let conduit = "com.conduit.mac"
    private static let note = "Contents/Resources/phone.conduitapp"
    private static let conduitPath = "Contents/Resources/conduit-path"
    private static let icon = "Contents/Resources/icon.icns"
    private static let program = "Contents/MacOS/open"
    private static let noteLimit = 4096

    /// `-g`: Conduit's own window stays where it is, only the phone app comes to the front.
    static let script = """
    #!/bin/sh
    # Made by Conduit: opens an app of the phone in a window.
    here=${0%/*}/../Resources
    conduit=$(/bin/cat "$here/conduit-path" 2>/dev/null)
    [ -d "$conduit" ] && /usr/bin/open -g -a "$conduit" "$here/phone.conduitapp" && exit
    /usr/bin/open -g -b \(conduit) "$here/phone.conduitapp" && exit
    /usr/bin/osascript -e 'display alert "Conduit is not on this Mac" message "This app of your phone opens with Conduit. Install Conduit again, or move this icon to the Trash."'

    """

    public static func folder(applications: URL) -> URL {
        applications.appendingPathComponent(folderName, isDirectory: true)
    }

    /// Android's names allow no hyphen, so two packages never share an id.
    public static func bundleId(_ package: String) -> String {
        conduit + ".phone." + package.replacingOccurrences(of: "_", with: "-")
    }

    /// The app's name comes from the phone: nothing in it may lead out of the folder, hide the file or break a line.
    public static func fileName(label: String, package: String) -> String {
        let clean = name(label, package: package)
            .replacingOccurrences(of: "/", with: "-").replacingOccurrences(of: ":", with: "-")
        let shown = String(clean.drop { $0 == "." || $0 == " " })
        return shown.isEmpty ? fallback(package) : shown
    }

    /// Without control and direction characters, and short enough for a file name.
    static func name(_ label: String, package: String) -> String {
        var plain = String.UnicodeScalarView()
        plain.append(contentsOf: label.unicodeScalars.map { scalar -> Unicode.Scalar in
            switch scalar.properties.generalCategory {
            // Persian and Indian scripts spell with these two.
            case .format where scalar.value == 0x200C || scalar.value == 0x200D: return scalar
            case .control, .format, .lineSeparator, .paragraphSeparator, .surrogate, .privateUse, .unassigned: return " "
            default: return scalar
            }
        })
        var out = String(plain).split(separator: " ").joined(separator: " ")
        while out.utf8.count > 120 { out.removeLast() }
        out = out.trimmingCharacters(in: .whitespaces)
        return out.unicodeScalars.allSatisfy { $0.properties.generalCategory == .format } ? fallback(package) : out
    }

    private static func fallback(_ package: String) -> String {
        package.split(separator: ".").last.map(String.init) ?? package
    }

    static func plist(_ app: Note) -> [String: Any] {
        let name = name(app.label, package: app.package)
        return [
            "CFBundleIdentifier": bundleId(app.package), "CFBundleName": name, "CFBundleDisplayName": name,
            "CFBundleExecutable": "open", "CFBundleIconFile": "icon", "CFBundlePackageType": "APPL",
            "CFBundleInfoDictionaryVersion": "6.0", "CFBundleShortVersionString": "1.0", "CFBundleVersion": "1",
            "LSMinimumSystemVersion": "13.0", "LSUIElement": true,
        ]
    }

    // MARK: On disk

    /// Puts the app into `folder`, in place of the one there for the same package. Always made anew and never copied: macOS
    /// may refuse to open a copy that came from elsewhere.
    public static func write(_ app: Note, icns: Data?, conduit: String, into folder: URL) throws -> URL {
        guard AndroidName.isValidPackage(app.package) else { throw CocoaError(.fileWriteInvalidFileName) }
        let fm = FileManager.default
        try fm.createDirectory(at: folder, withIntermediateDirectories: true)
        let new = folder.appendingPathComponent(".new-\(UUID().uuidString)", isDirectory: true)
        defer { try? fm.removeItem(at: new) }
        for part in ["Contents/MacOS", "Contents/Resources"] {
            try fm.createDirectory(at: new.appendingPathComponent(part, isDirectory: true), withIntermediateDirectories: true)
        }
        let plist = try PropertyListSerialization.data(fromPropertyList: plist(app), format: .xml, options: 0)
        try plist.write(to: new.appendingPathComponent("Contents/Info.plist"))
        try JSONEncoder().encode(app).write(to: new.appendingPathComponent(note))
        try icns?.write(to: new.appendingPathComponent(icon))
        try refresh(new, conduit: conduit)

        if let old = all(in: folder)[app.package] { try fm.removeItem(at: old) }
        let name = fileName(label: app.label, package: app.package)
        for number in 1...99 {
            let place = folder.appendingPathComponent(number == 1 ? "\(name).app" : "\(name) \(number).app", isDirectory: true)
            if fm.fileExists(atPath: place.path) { continue }
            try fm.moveItem(at: new, to: place)
            return place
        }
        throw CocoaError(.fileWriteFileExists)
    }

    /// Where Conduit is now and today's script: after Conduit was moved or updated.
    public static func refresh(_ bundle: URL, conduit: String) throws {
        let path = bundle.appendingPathComponent(conduitPath)
        if (try? String(contentsOf: path, encoding: .utf8)) != conduit { try Data(conduit.utf8).write(to: path) }
        let program = bundle.appendingPathComponent(program)
        guard (try? String(contentsOf: program, encoding: .utf8)) != script else { return }
        try Data(script.utf8).write(to: program)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: program.path)
    }

    /// The apps Conduit made in `folder`, by package.
    public static func all(in folder: URL) -> [String: URL] {
        let found = (try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil, options: .skipsHiddenFiles)) ?? []
        return Dictionary(found.compactMap { url in read(url).map { ($0.package, url) } }, uniquingKeysWith: { a, _ in a })
    }

    /// What `bundle` says it stands for; nil when Conduit did not make it.
    public static func read(_ bundle: URL) -> Note? {
        guard bundle.pathExtension == "app" else { return nil }
        let file = bundle.appendingPathComponent(note)
        guard let kind = try? FileManager.default.attributesOfItem(atPath: file.path), kind[.type] as? FileAttributeType == .typeRegular,
              let size = kind[.size] as? Int, size <= noteLimit, let data = try? Data(contentsOf: file),
              let app = try? JSONDecoder().decode(Note.self, from: data), AndroidName.isValidPackage(app.package) else { return nil }
        return Note(package: app.package, label: name(app.label, package: app.package))
    }

    /// The app whose own file was handed to Conduit; nil for any other file.
    public static func opened(by file: URL) -> Note? {
        guard file.isFileURL else { return nil }
        let real = file.resolvingSymlinksInPath().standardizedFileURL
        let bundle = real.deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        guard bundle.appendingPathComponent(note).path == real.path else { return nil }
        return read(bundle)
    }

    /// Only what Conduit made for this package goes.
    public static func remove(_ bundle: URL, package: String) throws {
        guard read(bundle)?.package == package else { return }
        try FileManager.default.removeItem(at: bundle)
    }

    /// Leaves no empty folder behind; one with anything else in it stays.
    public static func tidy(_ folder: URL) { rmdir(folder.path) }
}

import Foundation

// Pure camera recording model: the user's settings (persisted as JSON in UserDefaults), the
// timestamped file name planner, and the live readout formats. No AppKit, no file system access:
// callers pass an `exists` check, so the planner is unit-tested without touching disk.

/// Container for a camera recording.
public enum CameraRecordingFormat: String, Codable, Sendable, CaseIterable {
    /// Plays everywhere; only valid once scrcpy writes the index when the recording stops.
    case mp4
    /// Stays playable if the recording is cut off (crash, cable pulled), but QuickTime can't open it.
    case mkv

    public var fileExtension: String { rawValue }
    public var title: String { rawValue.uppercased() }
}

/// What the next camera recording uses.
public struct CameraRecordingSettings: Codable, Equatable, Sendable {
    /// Absolute folder path; nil records to `~/Movies/Conduit`.
    public var directoryPath: String?
    public var format: CameraRecordingFormat
    /// Records the phone microphone with the video ("Phone Mic"); off is video only ("Muted").
    public var includeMicrophone: Bool

    public init(directoryPath: String? = nil, format: CameraRecordingFormat = .mp4, includeMicrophone: Bool = true) {
        self.directoryPath = directoryPath
        self.format = format
        self.includeMicrophone = includeMicrophone
    }

    private enum CodingKeys: String, CodingKey { case directoryPath, format, includeMicrophone }

    /// Missing or unknown values fall back to the defaults one by one, and a folder that is not a
    /// usable absolute path is dropped, so a damaged entry never blocks recording.
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let path = try? c.decodeIfPresent(String.self, forKey: .directoryPath)
        directoryPath = path.flatMap { CameraRecordingPlanner.isUsableDirectoryPath($0) ? $0 : nil }
        format = (try? c.decodeIfPresent(CameraRecordingFormat.self, forKey: .format)) ?? .mp4
        includeMicrophone = (try? c.decodeIfPresent(Bool.self, forKey: .includeMicrophone)) ?? true
    }
}

/// Reads and writes `CameraRecordingSettings` in UserDefaults.
public struct CameraRecordingStore {
    public static let defaultsKey = DefaultsKey.cameraRecording.rawValue

    private let defaults: UserDefaults
    private let key: String

    public init(defaults: UserDefaults = .standard, key: String = CameraRecordingStore.defaultsKey) {
        self.defaults = defaults
        self.key = key
    }

    /// The saved settings, or the defaults when nothing (or nothing readable) is stored.
    public func load() -> CameraRecordingSettings {
        guard let data = defaults.data(forKey: key),
              let settings = try? JSONDecoder().decode(CameraRecordingSettings.self, from: data) else {
            return CameraRecordingSettings()
        }
        return settings
    }

    public func save(_ settings: CameraRecordingSettings) {
        guard let data = try? JSONEncoder().encode(settings) else { return }
        defaults.set(data, forKey: key)
    }
}

public enum CameraRecordingPlanner {
    public static let filePrefix = "Conduit-Camera-"
    /// Folder created inside `~/Movies` for the default location.
    public static let defaultFolderName = "Conduit"
    /// Collision suffixes tried before giving up (`-2` ... `-999`).
    static let maxSuffix = 999

    /// `~/Movies/Conduit`.
    public static func defaultDirectory(moviesDirectory: URL) -> URL {
        moviesDirectory.appendingPathComponent(defaultFolderName, isDirectory: true)
    }

    /// The folder to record into: the chosen one if usable, else the default.
    public static func directory(for settings: CameraRecordingSettings, moviesDirectory: URL) -> URL {
        if let path = settings.directoryPath, isUsableDirectoryPath(path) {
            return URL(fileURLWithPath: path, isDirectory: true)
        }
        return defaultDirectory(moviesDirectory: moviesDirectory)
    }

    /// An absolute folder path scrcpy can record into: no control characters, no `.` / `..`
    /// components, at most 900 bytes (room for the file name within scrcpy's 1024-byte limit).
    public static func isUsableDirectoryPath(_ path: String) -> Bool {
        guard path.hasPrefix("/"), path.utf8.count <= 900 else { return false }
        guard !path.unicodeScalars.contains(where: { $0.properties.generalCategory == .control }) else { return false }
        let components = path.split(separator: "/", omittingEmptySubsequences: true)
        return !components.contains { $0 == "." || $0 == ".." }
    }

    /// `Conduit-Camera-2025-12-04-061530` in `timeZone` (Gregorian, locale-independent).
    public static func baseName(for date: Date, prefix: String = filePrefix, timeZone: TimeZone = .current) -> String {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = timeZone
        let c = calendar.dateComponents([.year, .month, .day, .hour, .minute, .second], from: date)
        return prefix + String(format: "%04d-%02d-%02d-%02d%02d%02d",
                                   c.year ?? 0, c.month ?? 0, c.day ?? 0, c.hour ?? 0, c.minute ?? 0, c.second ?? 0)
    }

    /// `Conduit-Camera-2025-12-04-061530.mp4`, or `...-2.mp4`, `...-3.mp4` while `exists` reports
    /// the name as taken. nil only if every suffix up to `-999` is taken.
    public static func fileName(for date: Date, format: CameraRecordingFormat, prefix: String = filePrefix, timeZone: TimeZone = .current,
                                exists: (String) -> Bool) -> String? {
        fileName(for: date, fileExtension: format.fileExtension, prefix: prefix, timeZone: timeZone, exists: exists)
    }

    public static func fileName(for date: Date, fileExtension: String, prefix: String, timeZone: TimeZone = .current,
                                exists: (String) -> Bool) -> String? {
        let base = baseName(for: date, prefix: prefix, timeZone: timeZone)
        let first = "\(base).\(fileExtension)"
        if !exists(first) { return first }
        for n in 2...maxSuffix {
            let candidate = "\(base)-\(n).\(fileExtension)"
            if !exists(candidate) { return candidate }
        }
        return nil
    }

    /// `MM:SS` for the live timer; `H:MM:SS` from one hour on. Negative or non-finite input is 0.
    public static func formatElapsed(_ seconds: TimeInterval) -> String {
        let total = seconds.isFinite ? max(0, Int(seconds)) : 0
        let h = total / 3600, m = (total % 3600) / 60, s = total % 60
        if h > 0 { return String(format: "%d:%02d:%02d", h, m, s) }
        return String(format: "%02d:%02d", m, s)
    }

    /// Live size readout: `0.0 MB`, `12.4 MB`, then `1.25 GB` from 1 GiB on.
    public static func formatLiveSize(_ bytes: UInt64) -> String {
        let mb = Double(bytes) / 1_048_576
        if mb >= 1024 {
            return String(format: "%.2f GB", locale: Locale(identifier: "en_US_POSIX"), mb / 1024)
        }
        return String(format: "%.1f MB", locale: Locale(identifier: "en_US_POSIX"), mb)
    }
}

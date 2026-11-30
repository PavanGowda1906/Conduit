import Foundation

/// Pure helpers for formatting byte sizes, paths, and breadcrumbs.
/// No AppKit or FFI dependencies; unit-tested directly via `swift test`.
public enum FormatHelpers {
    private static let posixLocale = Locale(identifier: "en_US_POSIX")

    /// Formats bytes into a human-readable string (B, KB, MB, GB, TB).
    public static func formatBytes(_ bytes: UInt64) -> String {
        let units: [(String, Double)] = [
            ("TB", 1_099_511_627_776),
            ("GB", 1_073_741_824),
            ("MB", 1_048_576),
            ("KB", 1024),
        ]
        for (unit, threshold) in units {
            if Double(bytes) >= threshold {
                let value = Double(bytes) / threshold
                if value < 100 {
                    return String(format: "%.1f %@", locale: posixLocale, value, unit)
                }
                return String(format: "%.0f %@", locale: posixLocale, value, unit)
            }
        }
        return "\(bytes) B"
    }

    /// Splits a virtual path (e.g. `/Pictures/Photos`) into breadcrumb segments.
    /// The root `/` always maps to `("Phone", "/")` as the first entry.
    public static func breadcrumbs(for path: String) -> [(label: String, path: String)] {
        let cleaned = path.isEmpty ? "/" : path
        var result: [(String, String)] = [("Phone", "/")]
        guard cleaned != "/" else { return result }
        let components = cleaned.split(separator: "/", omittingEmptySubsequences: true)
        var current = ""
        for component in components {
            current += "/" + component
            result.append((String(component), current))
        }
        return result
    }

    /// Returns the parent of a virtual path, or `/` if already at root.
    public static func parentPath(of path: String) -> String {
        let cleaned = path.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        guard !cleaned.isEmpty else { return "/" }
        guard let last = cleaned.lastIndex(of: "/") else { return "/" }
        return "/" + cleaned[cleaned.startIndex..<last]
    }

    /// Checks if a path is a protected root that must not be deleted or renamed.
    public static func isProtectedRoot(_ path: String) -> Bool {
        let normalized = path.trimmingCharacters(in: CharacterSet(charactersIn: "/")).lowercased()
        let blocked: Set<String> = ["", "sdcard", "storage", "storage/emulated/0"]
        return blocked.contains(normalized)
    }

    /// Battery temperature from tenths of Celsius to a readable string.
    public static func formatTemperature(_ tenthsC: Int16) -> String {
        let celsius = Double(tenthsC) / 10.0
        return String(format: "%.1f°C", locale: posixLocale, celsius)
    }

    /// Storage progress fraction clamped to `0...1`.
    public static func storageProgress(used: UInt64, total: UInt64) -> Double {
        guard total > 0 else { return 0 }
        return min(1, Double(used) / Double(total))
    }
}

import Foundation

/// A wallpaper file's name as the user would know it. macOS keeps photos and generated wallpapers under an ID.
public enum WallpaperName {
    public static func shown(_ fileName: String) -> String? {
        let name = fileName.trimmingCharacters(in: .whitespacesAndNewlines)
        let plain = name.filter { $0 != "-" && $0 != "_" }
        let isId = plain.count >= 16 && plain.allSatisfy(\.isHexDigit)
        return name.isEmpty || isId ? nil : name
    }
}

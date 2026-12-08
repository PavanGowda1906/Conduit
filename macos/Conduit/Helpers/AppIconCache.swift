import Foundation

/// The on-disk app-icon cache, `Application Support/Conduit/AppIcons/<device>/` (F-59: it must not
/// outlive the pairing it was filled under).
public enum AppIconCache {
    public static func root(appSupport: URL) -> URL {
        appSupport.appendingPathComponent("Conduit", isDirectory: true)
            .appendingPathComponent("AppIcons", isDirectory: true)
    }

    /// Deletes every cached icon for every device. Blocking file I/O: call off the main actor.
    public static func removeAll(appSupport: URL) {
        try? FileManager.default.removeItem(at: root(appSupport: appSupport))
    }
}

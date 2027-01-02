import Foundation

/// The on-disk app-icon cache, `Application Support/Conduit/AppIcons/<device>/` (F-59: it must not
/// outlive the pairing it was filled under).
public enum AppIconCache {
    public static func root(appSupport: URL) -> URL {
        appSupport.appendingPathComponent("Conduit", isDirectory: true)
            .appendingPathComponent("AppIcons", isDirectory: true)
    }

    /// Where scrcpy finds the icon of `package`'s window. No phone's folder is called so: a dot is cut off there.
    public static func windowIcon(appSupport: URL, package: String) -> URL? {
        guard AndroidName.isValidPackage(package) else { return nil }
        return root(appSupport: appSupport).appendingPathComponent(".windows", isDirectory: true).appendingPathComponent(package, isDirectory: true)
    }

    /// Deletes every cached icon for every device. Blocking file I/O: call off the main actor.
    public static func removeAll(appSupport: URL) {
        try? FileManager.default.removeItem(at: root(appSupport: appSupport))
    }
}

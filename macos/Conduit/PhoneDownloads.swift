import ConduitHelpers
import Foundation

/// Where files from the phone go: the folder Conduit in Downloads, or straight into Downloads (Settings).
enum PhoneDownloads {
    static var isStraight: Bool {
        get { UserDefaults.standard.bool(forKey: DefaultsKey.saveIntoDownloads.rawValue) }
        set { UserDefaults.standard.set(newValue, forKey: DefaultsKey.saveIntoDownloads.rawValue) }
    }

    /// Created on demand.
    static func root() -> URL? {
        guard let downloads = FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first else { return nil }
        let root = isStraight ? downloads : downloads.appendingPathComponent(HandoffDestination.folderName, isDirectory: true)
        do {
            try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        } catch {
            return nil
        }
        return root
    }

    /// `root` when it is Conduit's own folder: `CopyNotice` tells of that then.
    static func ownFolder(_ root: URL) -> URL? { root.lastPathComponent == HandoffDestination.folderName ? root : nil }
}

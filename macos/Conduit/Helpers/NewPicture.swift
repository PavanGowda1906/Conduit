import Foundation

/// A picture that was just taken on the phone.
public enum NewPicture {
    /// The folder says which kind it is: "Screenshots", or the camera's.
    public static func isPhoto(path: String) -> Bool {
        !(path as NSString).deletingLastPathComponent.lowercased().contains("screenshot")
    }

    public static func title(path: String) -> String { isPhoto(path: path) ? "New photo" : "New screenshot" }

    public enum Place: Equatable, Sendable {
        case new(URL)
        /// Name and size alike: the phone told of it twice.
        case alreadyThere
        case none
    }

    /// Where one is saved in `folder`, never in place of another. `sizeOf`: nil for a file that isn't there.
    public static func place(in folder: URL, name: String, bytes: UInt64, sizeOf: (URL) -> UInt64?) -> Place {
        var isThere = false
        let free = HandoffDestination.unique(in: folder, name: name) { file in
            guard let size = sizeOf(file) else { return false }
            isThere = isThere || size == bytes
            return true
        }
        if isThere { return .alreadyThere }
        return free.map(Place.new) ?? .none
    }

    /// The whole picture in at most 176 x 156 points, as sharp as the phone's preview allows.
    public static func thumbnail(width: Double, height: Double) -> CGSize {
        let most = CGSize(width: 176, height: 156)
        guard width > 0, height > 0 else { return CGSize(width: 128, height: 128) }
        let scale = min(most.width / width, most.height / height)
        return CGSize(width: max(56, (width * scale).rounded()), height: max(56, (height * scale).rounded()))
    }
}

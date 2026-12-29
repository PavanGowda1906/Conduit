import Foundation

/// A picture that was just taken on the phone.
public enum NewPicture {
    /// The folder says which kind it is: "Screenshots", or the camera's.
    public static func isPhoto(path: String) -> Bool {
        !(path as NSString).deletingLastPathComponent.lowercased().contains("screenshot")
    }

    public static func title(path: String) -> String { isPhoto(path: path) ? "New photo" : "New screenshot" }

    /// The whole picture in at most 176 x 156 points, as sharp as the phone's preview allows.
    public static func thumbnail(width: Double, height: Double) -> CGSize {
        let most = CGSize(width: 176, height: 156)
        guard width > 0, height > 0 else { return CGSize(width: 128, height: 128) }
        let scale = min(most.width / width, most.height / height)
        return CGSize(width: max(56, (width * scale).rounded()), height: max(56, (height * scale).rounded()))
    }
}

import AppKit
import ImageIO
import UniformTypeIdentifiers

/// What a paste brings to the phone. Text that is only text never comes here: scrcpy pastes that itself.
public enum HandOverSource: Equatable {
    case picture(Data)
    case files([URL])

    /// Files first: a file copied in Finder also has its name as text and its icon as a picture. Text with a picture
    /// of itself, as some programs copy it, is text.
    public init?(_ pasteboard: NSPasteboard) {
        let options: [NSPasteboard.ReadingOptionKey: Any] = [.urlReadingFileURLsOnly: true]
        if let urls = pasteboard.readObjects(forClasses: [NSURL.self], options: options) as? [URL], !urls.isEmpty {
            self = .files(urls)
        } else if let text = pasteboard.string(forType: .string), text.hasPrefix("/"), !text.contains("\n"), HandOver.isPicturePath(text) {
            // Not checked here whether it exists: macOS may only allow a look once the user has agreed.
            self = .files([URL(fileURLWithPath: text)])
        } else if (pasteboard.string(forType: .string) ?? "").isEmpty, let picture = pasteboard.data(forType: .png) ?? pasteboard.data(forType: .tiff) {
            self = .picture(picture)
        } else {
            return nil
        }
    }
}

/// A picture the phone's clipboard takes: PNG, JPEG or WebP of at most 8 MB. Others are converted, larger ones saved as
/// JPEG, and made smaller if that is not enough.
public enum PhonePicture {
    public static func make(from data: Data, limit: Int = HandOver.maxPictureBytes) -> (mime: String, bytes: Data)? {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil), let type = CGImageSourceGetType(source) else { return nil }
        if data.count <= limit {
            switch type as String {
            case UTType.png.identifier: return ("image/png", data)
            case UTType.jpeg.identifier: return ("image/jpeg", data)
            case UTType.webP.identifier: return ("image/webp", data)
            default: break
            }
        }
        // A screenshot stays exact; only photos and what is too large become JPEG.
        if type as String == UTType.tiff.identifier, let png = encode(source, as: .png, longest: nil), png.count <= limit { return ("image/png", png) }
        for longest in [nil, 4096, 2560] as [Int?] {
            if let jpeg = encode(source, as: .jpeg, longest: longest), jpeg.count <= limit { return ("image/jpeg", jpeg) }
        }
        return nil
    }

    private static func encode(_ source: CGImageSource, as type: UTType, longest: Int?) -> Data? {
        let out = NSMutableData()
        guard let destination = CGImageDestinationCreateWithData(out, type.identifier as CFString, 1, nil) else { return nil }
        var options: [CFString: Any] = [kCGImageDestinationLossyCompressionQuality: 0.9]
        if let longest { options[kCGImageDestinationImageMaxPixelSize] = longest }
        // Keeps the way the photo is turned.
        CGImageDestinationAddImageFromSource(destination, source, 0, options as CFDictionary)
        return CGImageDestinationFinalize(destination) ? out as Data : nil
    }
}

/// A picture of the phone as every Mac program can paste it: a PNG, turned the way the photo was taken. The phone's own
/// word for its kind doesn't count: older ones call a HEIC photo a PNG.
public enum PastablePicture {
    public static func png(from data: Data) -> Data? {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil), let type = CGImageSourceGetType(source) else { return nil }
        if type as String == UTType.png.identifier { return data }
        let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any]
        let sides = [kCGImagePropertyPixelWidth, kCGImagePropertyPixelHeight].compactMap { properties?[$0] as? Int }
        guard let longest = sides.max(), longest > 0 else { return nil }
        // Only this way of reading turns the picture.
        let options: [CFString: Any] = [kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
                                        kCGImageSourceThumbnailMaxPixelSize: longest]
        guard let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary) else { return nil }
        let out = NSMutableData()
        guard let destination = CGImageDestinationCreateWithData(out, UTType.png.identifier as CFString, 1, nil) else { return nil }
        CGImageDestinationAddImage(destination, image, nil)
        return CGImageDestinationFinalize(destination) ? out as Data : nil
    }
}

/// A screenshot just taken on this Mac: ⌘V on a phone window sends it, though macOS put it into a file and not on the
/// clipboard. Once, and only until something is copied or two minutes are over.
public struct FreshScreenshot: Equatable, Sendable {
    public static let lasts: TimeInterval = 120

    public let file: URL
    let taken: Date
    let changeCount: Int

    /// `changeCount`: the clipboard's when it appeared.
    public init(file: URL, taken: Date, changeCount: Int) {
        self.file = file
        self.taken = taken
        self.changeCount = changeCount
    }

    public func counts(changeCount: Int, now: Date = Date()) -> Bool {
        changeCount == self.changeCount && (0..<Self.lasts).contains(now.timeIntervalSince(taken))
    }
}

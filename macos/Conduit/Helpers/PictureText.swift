import Foundation
import Vision

/// The writing in a picture, found by macOS itself: nothing leaves this Mac, and nothing of it is kept.
public enum PictureText {
    /// Whether there is any. Takes a few hundredths of a second.
    public static func isIn(_ picture: Data) -> Bool {
        let request = VNDetectTextRectanglesRequest()
        try? VNImageRequestHandler(data: picture).perform([request])
        return request.results?.isEmpty == false
    }

    /// Line by line, in the picture's own language. Nil: none that can be read. macOS prepares its reader when an
    /// app asks for the first time, which can take half a minute; later ones take a fraction of a second.
    public static func read(from picture: Data) -> String? {
        let request = VNRecognizeTextRequest()
        request.recognitionLevel = .accurate
        request.automaticallyDetectsLanguage = true
        try? VNImageRequestHandler(data: picture).perform([request])
        let lines = (request.results ?? []).compactMap { $0.topCandidates(1).first?.string }
        return lines.isEmpty ? nil : lines.joined(separator: "\n")
    }
}

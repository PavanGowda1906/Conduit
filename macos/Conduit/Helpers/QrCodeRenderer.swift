import CoreImage
import CoreImage.CIFilterBuiltins
import Foundation

/// Renders crisp black-on-white QR code bitmaps via Apple `CoreImage` (`CIQRCodeGenerator`).
public enum QrCodeRenderer {
    public static func makeCGImage(from string: String, scale: CGFloat = 10.0) -> CGImage? {
        guard !string.isEmpty, let data = string.data(using: .utf8) else { return nil }
        let filter = CIFilter.qrCodeGenerator()
        filter.message = data
        filter.correctionLevel = "M"
        guard let output = filter.outputImage else { return nil }

        let targetScale = max(scale, 1.0)
        let scaled = output.transformed(by: CGAffineTransform(scaleX: targetScale, y: targetScale))
        let extent = scaled.extent.integral
        guard extent.width > 0, extent.height > 0 else { return nil }

        let ciContext = CIContext()
        return ciContext.createCGImage(scaled, from: extent)
    }
}

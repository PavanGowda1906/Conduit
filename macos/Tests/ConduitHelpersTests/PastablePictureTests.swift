import ConduitHelpers
import Foundation
import ImageIO
import Testing
import UniformTypeIdentifiers

@Suite struct PastablePictureTests {
    /// `turned`: as a phone held upright writes a photo, the pixels lying and a note how to turn them.
    private func photo(_ type: UTType, turned: Bool = false) throws -> Data {
        let context = try #require(CGContext(data: nil, width: 40, height: 30, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
                                             bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue))
        context.setFillColor(CGColor(red: 1, green: 0.5, blue: 0, alpha: 1))
        context.fill(CGRect(x: 0, y: 0, width: 40, height: 30))
        let out = NSMutableData()
        let destination = try #require(CGImageDestinationCreateWithData(out, type.identifier as CFString, 1, nil))
        let options: [CFString: Any] = turned ? [kCGImagePropertyOrientation: 6] : [:]
        let image = try #require(context.makeImage())
        CGImageDestinationAddImage(destination, image, options as CFDictionary)
        #expect(CGImageDestinationFinalize(destination))
        return out as Data
    }

    private func look(_ data: Data?) throws -> (type: String, width: Int, height: Int) {
        let bytes = try #require(data)
        let source = try #require(CGImageSourceCreateWithData(bytes as CFData, nil))
        let image = try #require(CGImageSourceCreateImageAtIndex(source, 0, nil))
        let type = try #require(CGImageSourceGetType(source))
        return (type as String, image.width, image.height)
    }

    @Test func aScreenshotStaysExact() throws {
        let png = try photo(.png)
        #expect(PastablePicture.png(from: png) == png)
    }

    @Test(arguments: [UTType.jpeg, .heic])
    func aPhotoBecomesAPngTheRightWayUp(_ type: UTType) throws {
        let flat = try look(PastablePicture.png(from: try photo(type)))
        #expect(flat == (UTType.png.identifier, 40, 30))
        let turned = try look(PastablePicture.png(from: try photo(type, turned: true)))
        #expect(turned == (UTType.png.identifier, 30, 40))
    }

    @Test func whatIsNoPictureIsRefused() {
        #expect(PastablePicture.png(from: Data("no picture".utf8)) == nil)
        #expect(PastablePicture.png(from: Data()) == nil)
    }
}

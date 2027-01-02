import CoreText
import Foundation
import ImageIO
import Testing
import UniformTypeIdentifiers
@testable import ConduitHelpers

/// Only the quick look is tried here: macOS may take half a minute to prepare its reader for a new test program.
@Suite struct PictureTextTests {
    private func picture(_ text: String?) throws -> Data {
        let side = 800
        let context = try #require(CGContext(data: nil, width: side, height: side, bitsPerComponent: 8, bytesPerRow: 0,
                                             space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue))
        context.setFillColor(CGColor(red: 1, green: 1, blue: 1, alpha: 1))
        context.fill(CGRect(x: 0, y: 0, width: side, height: side))
        if let text {
            let font = CTFontCreateWithName("Helvetica" as CFString, 44, nil)
            let line = CTLineCreateWithAttributedString(NSAttributedString(string: text, attributes: [
                NSAttributedString.Key(kCTFontAttributeName as String): font,
            ]))
            context.textPosition = CGPoint(x: 60, y: 400)
            CTLineDraw(line, context)
        }
        let image = try #require(context.makeImage())
        let data = NSMutableData()
        let out = try #require(CGImageDestinationCreateWithData(data, UTType.jpeg.identifier as CFString, 1, nil))
        CGImageDestinationAddImage(out, image, nil)
        #expect(CGImageDestinationFinalize(out))
        return data as Data
    }

    @Test func onlyAPictureWithWritingOffersIt() throws {
        #expect(PictureText.isIn(try picture("12 Market Street")))
        #expect(!PictureText.isIn(try picture(nil)))
        #expect(!PictureText.isIn(Data("no picture".utf8)) && !PictureText.isIn(Data()))
    }
}

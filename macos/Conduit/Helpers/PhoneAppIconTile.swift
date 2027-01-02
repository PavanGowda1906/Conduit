import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

/// The phone's icon in the shape of a Mac icon. Phones cut icons as circles, squircles or drops; macOS puts whatever does not
/// have its own shape on a grey plate.
public enum PhoneAppIconTile {
    enum Look: Equatable {
        /// A picture on one colour: the colour fills the tile.
        case plain(red: Int, green: Int, blue: Int)
        /// A picture up to its edge, or a colour that changes.
        case full
        /// A shape of its own with nothing around it: goes on a white tile.
        case loose
    }

    /// Apple's grid: a tile of 824 with corners of 185 on 1024.
    private static let tile = 824.0 / 1024, corner = 185.0 / 1024
    private static let work = 96

    /// One picture of it, for the Dock icon of the app's window.
    public static func png(_ icon: CGImage, side: Int) -> Data? {
        let out = NSMutableData()
        guard let (look, box) = look(of: icon), let cut = icon.cropping(to: box), let image = draw(cut, look: look, side: side),
              let file = CGImageDestinationCreateWithData(out, UTType.png.identifier as CFString, 1, nil) else { return nil }
        CGImageDestinationAddImage(file, image, nil)
        return CGImageDestinationFinalize(file) ? out as Data : nil
    }

    /// Every size macOS asks for, in one file; nil when the picture can't be read.
    public static func icns(_ icon: CGImage) -> Data? {
        // 64 and 1024 only exist as the doubled 32 and 512.
        let sides = [(16, 72), (32, 72), (64, 144), (128, 72), (256, 72), (512, 72), (1024, 144)]
        let out = NSMutableData()
        guard let (look, box) = look(of: icon), let cut = icon.cropping(to: box),
              let file = CGImageDestinationCreateWithData(out, UTType.icns.identifier as CFString, sides.count, nil) else { return nil }
        for (side, dpi) in sides {
            guard let image = draw(cut, look: look, side: side) else { return nil }
            CGImageDestinationAddImage(file, image, [kCGImagePropertyDPIWidth: dpi, kCGImagePropertyDPIHeight: dpi] as CFDictionary)
        }
        return CGImageDestinationFinalize(file) ? out as Data : nil
    }

    private static func canvas(_ side: Int) -> CGContext? {
        let c = CGContext(data: nil, width: side, height: side, bitsPerComponent: 8, bytesPerRow: side * 4,
                          space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
        c?.interpolationQuality = .high
        return c
    }

    static func draw(_ icon: CGImage, look: Look, side: Int) -> CGImage? {
        guard let c = canvas(side) else { return nil }
        let size = Double(side), edge = (size * (1 - tile) / 2)
        let place = CGRect(x: edge, y: edge, width: size - 2 * edge, height: size - 2 * edge)
        func scaled(_ by: Double) -> CGRect { place.insetBy(dx: place.width * (1 - by) / 2, dy: place.height * (1 - by) / 2) }
        let shape = CGPath(roundedRect: place, cornerWidth: size * corner, cornerHeight: size * corner, transform: nil)
        c.addPath(shape)
        c.clip()
        switch look {
        case .plain(let red, let green, let blue):
            c.setFillColor(CGColor(srgbRed: Double(red) / 255, green: Double(green) / 255, blue: Double(blue) / 255, alpha: 1))
            c.fill(place)
            c.draw(icon, in: place)
        case .full:
            // Once larger beneath: the colours go on into the corners the phone cut off.
            c.draw(icon, in: scaled(1.42))
            c.draw(icon, in: place)
        case .loose:
            c.setFillColor(CGColor(srgbRed: 1, green: 1, blue: 1, alpha: 1))
            c.fill(place)
            c.draw(icon, in: scaled(0.74))
        }
        c.addPath(shape)
        c.setStrokeColor(CGColor(srgbRed: 0, green: 0, blue: 0, alpha: 0.12))
        c.setLineWidth(max(size / 256, 0.5))
        c.strokePath()
        return c.makeImage()
    }

    /// What kind of icon it is, and the part of it that is painted.
    static func look(of icon: CGImage) -> (Look, CGRect)? {
        guard icon.width > 0, icon.height > 0, icon.width == icon.height, let c = canvas(work) else { return nil }
        c.draw(icon, in: CGRect(x: 0, y: 0, width: work, height: work))
        guard let data = c.data else { return nil }
        let px = data.bindMemory(to: UInt8.self, capacity: work * work * 4)
        // The first row in memory is the top one.
        func solid(_ x: Int, _ y: Int) -> Bool { x >= 0 && y >= 0 && x < work && y < work && px[(y * work + x) * 4 + 3] > 200 }
        var (left, top, right, bottom, count) = (work, work, -1, -1, 0)
        for y in 0..<work {
            for x in 0..<work where solid(x, y) {
                (left, right, top, bottom, count) = (min(left, x), max(right, x), min(top, y), max(bottom, y), count + 1)
            }
        }
        guard count > 0 else { return nil }
        // A square around the middle of the painted part, so that nothing gets stretched.
        let side = max(right - left, bottom - top) + 1
        let (x0, y0) = (min(max((left + right + 1 - side) / 2, 0), work - side), min(max((top + bottom + 1 - side) / 2, 0), work - side))
        let scale = Double(icon.width) / Double(work)
        let box = CGRect(x: Double(x0) * scale, y: Double(y0) * scale, width: Double(side) * scale, height: Double(side) * scale).integral
            .intersection(CGRect(x: 0, y: 0, width: icon.width, height: icon.height))
        // A circle covers 79 % of the square around it, a squircle 95 %.
        guard Double(count) / Double(side * side) > 0.74 else { return (.loose, box) }

        // The colours just inside the edge.
        let (near, far) = (3, 6)
        var ring: [(Int, Int, Int)] = []
        func inside(_ x: Int, _ y: Int, by d: Int) -> Bool {
            [(d, 0), (-d, 0), (0, d), (0, -d), (d * 7 / 10, d * 7 / 10), (-d * 7 / 10, d * 7 / 10), (d * 7 / 10, -d * 7 / 10), (-d * 7 / 10, -d * 7 / 10)]
                .allSatisfy { solid(x + $0.0, y + $0.1) }
        }
        for y in y0..<(y0 + side) {
            for x in x0..<(x0 + side) where inside(x, y, by: near) && !inside(x, y, by: far) {
                let i = (y * work + x) * 4
                ring.append((Int(px[i]), Int(px[i + 1]), Int(px[i + 2])))
            }
        }
        guard !ring.isEmpty else { return (.full, box) }
        func middle(_ part: ((Int, Int, Int)) -> Int) -> Int { ring.map(part).sorted()[ring.count / 2] }
        let (red, green, blue) = (middle(\.0), middle(\.1), middle(\.2))
        let off = ring.filter { max(abs($0.0 - red), abs($0.1 - green), abs($0.2 - blue)) > 14 }.count
        return (Double(off) / Double(ring.count) < 0.04 ? .plain(red: red, green: green, blue: blue) : .full, box)
    }
}

import ConduitHelpers
import Foundation
import Testing

@Suite struct PngProbeTests {
    /// PNG bytes in the real chunk layout (signature, IHDR, one IDAT and IEND, with CRCs). For 1x1
    /// it is a valid image; for other sizes only the header matters to the probe.
    private static func png(width: UInt32, height: UInt32, firstChunk: String = "IHDR", ihdrLength: UInt32 = 13) -> Data {
        var out = Data(PngProbe.signature)
        var ihdr = Data()
        ihdr.append(contentsOf: bigEndian(width))
        ihdr.append(contentsOf: bigEndian(height))
        // 8-bit RGBA, deflate, adaptive filtering, no interlace.
        ihdr.append(contentsOf: [8, 6, 0, 0, 0])
        out.append(chunk(firstChunk, ihdr, declaredLength: ihdrLength))
        // zlib stream of one filter byte and four zero bytes (a transparent 1x1 pixel row).
        out.append(chunk("IDAT", Data([0x78, 0x9C, 0x63, 0x60, 0x00, 0x02, 0x00, 0x00, 0x05, 0x00, 0x01])))
        out.append(chunk("IEND", Data()))
        return out
    }

    private static func chunk(_ type: String, _ body: Data, declaredLength: UInt32? = nil) -> Data {
        var out = Data(bigEndian(declaredLength ?? UInt32(body.count)))
        let typed = Data(type.utf8) + body
        out.append(typed)
        out.append(contentsOf: bigEndian(crc32(typed)))
        return out
    }

    private static func bigEndian(_ v: UInt32) -> [UInt8] {
        [UInt8(v >> 24 & 0xFF), UInt8(v >> 16 & 0xFF), UInt8(v >> 8 & 0xFF), UInt8(v & 0xFF)]
    }

    private static func crc32(_ data: Data) -> UInt32 {
        var crc: UInt32 = 0xFFFF_FFFF
        for byte in data {
            crc ^= UInt32(byte)
            for _ in 0..<8 { crc = crc & 1 == 1 ? (crc >> 1) ^ 0xEDB8_8320 : crc >> 1 }
        }
        return crc ^ 0xFFFF_FFFF
    }

    @Test func readsTheDimensionsOfARealPng() throws {
        let size = try #require(PngProbe.dimensions(of: Self.png(width: 1, height: 1)))
        #expect(size.width == 1 && size.height == 1)
        let large = try #require(PngProbe.dimensions(of: Self.png(width: 2928, height: 1744)))
        #expect(large.width == 2928 && large.height == 1744)
        // The well-known 1x1 PNG, as an independent sample.
        let known = try #require(Data(base64Encoded: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII="))
        let knownSize = try #require(PngProbe.dimensions(of: known))
        #expect(knownSize.width == 1 && knownSize.height == 1)
    }

    @Test func worksOnASliceWithAnOffsetStartIndex() throws {
        let padded = Data([0, 0, 0]) + Self.png(width: 640, height: 480)
        let slice = padded.dropFirst(3)
        let size = try #require(PngProbe.dimensions(of: slice))
        #expect(size.width == 640 && size.height == 480)
    }

    @Test func rejectsAWrongSignature() {
        var data = Self.png(width: 1, height: 1)
        data[data.startIndex] = 0x88
        #expect(PngProbe.dimensions(of: data) == nil)
        #expect(PngProbe.dimensions(of: Data("Error: Display Id '37' is not valid\n".utf8)) == nil)
        // A JPEG header is not a PNG.
        #expect(PngProbe.dimensions(of: Data([0xFF, 0xD8, 0xFF, 0xE0]) + Data(count: 40)) == nil)
    }

    @Test func rejectsTruncatedData() {
        let data = Self.png(width: 1, height: 1)
        #expect(PngProbe.dimensions(of: data.prefix(32)) == nil)
        #expect(PngProbe.dimensions(of: data.prefix(33)) != nil)
        #expect(PngProbe.dimensions(of: Data(PngProbe.signature)) == nil)
        #expect(PngProbe.dimensions(of: Data()) == nil)
    }

    @Test func rejectsAFirstChunkThatIsNotIhdr() {
        #expect(PngProbe.dimensions(of: Self.png(width: 1, height: 1, firstChunk: "IDAT")) == nil)
        #expect(PngProbe.dimensions(of: Self.png(width: 1, height: 1, firstChunk: "ihdr")) == nil)
        #expect(PngProbe.dimensions(of: Self.png(width: 1, height: 1, ihdrLength: 12)) == nil)
    }

    @Test func rejectsZeroAndHugeDimensions() {
        #expect(PngProbe.dimensions(of: Self.png(width: 0, height: 1)) == nil)
        #expect(PngProbe.dimensions(of: Self.png(width: 1, height: 0)) == nil)
        #expect(PngProbe.dimensions(of: Self.png(width: 16_385, height: 100)) == nil)
        #expect(PngProbe.dimensions(of: Self.png(width: 100, height: 0xFFFF_FFFF)) == nil)
        #expect(PngProbe.dimensions(of: Self.png(width: 16_384, height: 16_384)) != nil)
    }
}

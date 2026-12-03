import Foundation

/// Checks that bytes start like a real PNG before they go to the pasteboard: the 8-byte
/// signature, then an IHDR chunk of length 13 with sane dimensions. Reads only the first 33 bytes
/// (signature 8 + chunk length 4 + type 4 + IHDR data 13 + CRC 4); the image data is never parsed.
public enum PngProbe {
    public static let signature: [UInt8] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]
    /// Signature plus the complete IHDR chunk.
    public static let minimumLength = 33
    public static let dimensionRange = 1...16_384

    public static func dimensions(of data: Data) -> (width: Int, height: Int)? {
        guard data.count >= minimumLength else { return nil }
        let head = [UInt8](data.prefix(minimumLength))
        guard Array(head[0..<8]) == signature,
              bigEndian(head, at: 8) == 13,
              Array(head[12..<16]) == Array("IHDR".utf8) else { return nil }
        let width = Int(bigEndian(head, at: 16))
        let height = Int(bigEndian(head, at: 20))
        guard dimensionRange.contains(width), dimensionRange.contains(height) else { return nil }
        return (width, height)
    }

    private static func bigEndian(_ bytes: [UInt8], at offset: Int) -> UInt32 {
        bytes[offset..<offset + 4].reduce(UInt32(0)) { $0 << 8 | UInt32($1) }
    }
}

import AppKit
import ConduitHelpers
import Foundation
import ImageIO

/// The pictures drawn from the current track's artwork: the sharp one, its soft copy for the card,
/// and the ambient ones behind the app. Worked out once per picture, off the main thread, and kept
/// in memory only: never logged, never written to disk.
@MainActor
final class NowPlayingArtStore: ObservableObject {
    struct Art: Equatable, Sendable {
        let id: Int
        let image: CGImage
        let soft: CGImage
        let ambientDark: CGImage
        let ambientLight: CGImage
        /// The colour the theme follows; nil when the picture has none.
        let seed: MonetSeedExtractor.Seed?
        /// Black opacity that keeps white text readable over this picture.
        let scrim: Double
        let aspect: Double

        static func == (a: Art, b: Art) -> Bool { a.id == b.id }
    }

    /// The current track's picture; nil without one.
    @Published private(set) var art: Art?
    /// Behind the whole app, while the theme follows Now Playing and something plays.
    @Published private(set) var ambient: Art?

    private var wantedID: Int?
    private var work: Task<Void, Never>?
    private var clearLater: Task<Void, Never>?
    /// The track `clearLater` waits for.
    private var awaited: [String]?
    private var ambientAllowed = false
    private var pauseEnds: Task<Void, Never>?
    private var isPresent = false
    private var ambientLater: Task<Void, Never>?
    /// When Home has made room for the player, or closed the gap it left.
    private var layoutSettles = ContinuousClock.now

    /// A new track's picture arrives a moment after its title; the old one stays until then.
    private static let graceForNextPicture: Duration = .milliseconds(1500)
    /// The length of Home's layout spring. New colours in the middle of it hold the cards back while
    /// their titles move on.
    private static let layoutTime: Duration = .milliseconds(400)

    func update(media: MediaInfo?, followsNowPlaying: Bool) {
        let present = media?.isPresent == true
        if present != isPresent {
            isPresent = present
            layoutSettles = .now + Self.layoutTime
        }
        let jpeg = present ? media?.artworkJpeg : nil
        let playing = media?.isPlaying == true
        if AmbientRule.waits(followsNowPlaying: followsNowPlaying, isPlaying: playing, hasArtwork: present, wasOn: ambientAllowed) {
            // Every song change passes through a short pause.
            if pauseEnds == nil {
                pauseEnds = Task { [weak self] in
                    try? await Task.sleep(for: .seconds(AmbientRule.pauseGrace))
                    guard !Task.isCancelled, let self else { return }
                    self.pauseEnds = nil
                    self.ambientAllowed = false
                    self.publishAmbient()
                }
            }
        } else {
            pauseEnds?.cancel()
            pauseEnds = nil
            ambientAllowed = AmbientRule.isOn(followsNowPlaying: followsNowPlaying, isPlaying: playing, hasArtwork: present)
        }
        if let jpeg, !jpeg.isEmpty {
            clearLater?.cancel()
            clearLater = nil
            prepare(jpeg)
        } else if !present {
            clear()
        } else if let media, wantedID != nil, clearLater == nil || awaited != media.track {
            // Every track gets the full time; a play or pause in between does not extend it.
            clearLater?.cancel()
            awaited = media.track
            clearLater = Task { [weak self] in
                try? await Task.sleep(for: Self.graceForNextPicture)
                guard !Task.isCancelled else { return }
                self?.clear()
            }
        }
        publishAmbient()
    }

    private func clear() {
        clearLater?.cancel()
        clearLater = nil
        work?.cancel()
        work = nil
        wantedID = nil
        if art != nil { art = nil }
        publishAmbient()
    }

    /// The background and, through it, the theme's colours.
    private func publishAmbient() {
        ambientLater?.cancel()
        ambientLater = nil
        guard ambient != (ambientAllowed ? art : nil) else { return }
        let wait = ContinuousClock.now.duration(to: layoutSettles)
        guard wait > .zero else { return applyAmbient() }
        ambientLater = Task { [weak self] in
            try? await Task.sleep(for: wait)
            guard !Task.isCancelled else { return }
            self?.applyAmbient()
        }
    }

    private func applyAmbient() {
        ambient = ambientAllowed ? art : nil
    }

    private func prepare(_ jpeg: Data) {
        let id = jpeg.hashValue
        guard id != wantedID else { return }
        wantedID = id
        work?.cancel()
        work = Task { [weak self] in
            let made = await Task.detached(priority: .userInitiated) { ArtworkRenderer.render(jpeg, id: id) }.value
            guard let self, !Task.isCancelled, self.wantedID == id else { return }
            self.art = made
            self.publishAmbient()
        }
    }
}

extension MediaInfo {
    /// Tells one track from the next; never logged.
    var track: [String] { [package, title, artist, album] }
}

/// Artwork bytes to the pictures the UI draws.
private enum ArtworkRenderer {
    /// Longest side of the tiny copy the colours are worked out on.
    static let sampleSide = 40
    /// Large enough to still see thin lettering.
    static let contrastSide = 256
    static let maxPixels = 1200
    static let backdropSide = 480

    static func render(_ jpeg: Data, id: Int) -> NowPlayingArtStore.Art? {
        guard let source = CGImageSourceCreateWithData(jpeg as CFData, [kCGImageSourceShouldCache: false] as CFDictionary),
              let image = CGImageSourceCreateThumbnailAtIndex(source, 0, [
                  kCGImageSourceCreateThumbnailFromImageAlways: true,
                  kCGImageSourceThumbnailMaxPixelSize: maxPixels,
                  kCGImageSourceShouldCacheImmediately: true,
              ] as CFDictionary),
              image.width > 0, image.height > 0,
              let small = sample(image, side: sampleSide),
              let detail = sample(image, side: contrastSide),
              let soft = picture(small.softened()),
              let dark = picture(small.ambient(isDark: true)),
              let light = picture(small.ambient(isDark: false))
        else { return nil }
        // The text lies on the sharp picture in one place and on its soft copy in another.
        let brightest = max(detail.textLuminance(), small.softened().brightLuminance)
        return NowPlayingArtStore.Art(
            id: id, image: image, soft: soft, ambientDark: dark, ambientLight: light,
            seed: MonetSeedExtractor.seed(from: image), scrim: TextScrim.opacity(brightest: brightest),
            aspect: Double(image.width) / Double(image.height)
        )
    }

    private static let space = CGColorSpace(name: CGColorSpace.sRGB) ?? CGColorSpaceCreateDeviceRGB()
    private static let info = CGImageAlphaInfo.noneSkipLast.rawValue

    private static func sample(_ image: CGImage, side: Int) -> ArtPixels? {
        let scale = Double(side) / Double(max(image.width, image.height))
        let width = max(Int((Double(image.width) * scale).rounded()), 1)
        let height = max(Int((Double(image.height) * scale).rounded()), 1)
        var bytes = [UInt8](repeating: 0, count: width * height * 4)
        let drawn = bytes.withUnsafeMutableBytes { buffer -> Bool in
            guard let context = CGContext(data: buffer.baseAddress, width: width, height: height, bitsPerComponent: 8,
                                          bytesPerRow: width * 4, space: space, bitmapInfo: info) else { return false }
            context.interpolationQuality = .medium
            context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
            return true
        }
        return drawn ? ArtPixels(width: width, height: height, rgbx: bytes) : nil
    }

    /// Enlarged smoothly here, once, so the screen only has to stretch a soft picture a little.
    private static func picture(_ pixels: ArtPixels) -> CGImage? {
        guard let provider = CGDataProvider(data: Data(pixels.rgbx) as CFData),
              let small = CGImage(width: pixels.width, height: pixels.height, bitsPerComponent: 8, bitsPerPixel: 32,
                                  bytesPerRow: pixels.width * 4, space: space, bitmapInfo: CGBitmapInfo(rawValue: info),
                                  provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent)
        else { return nil }
        let longest = max(pixels.width, pixels.height)
        let width = max(backdropSide * pixels.width / longest, 1)
        let height = max(backdropSide * pixels.height / longest, 1)
        guard let context = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8,
                                      bytesPerRow: 0, space: space, bitmapInfo: info) else { return nil }
        context.interpolationQuality = .high
        context.draw(small, in: CGRect(x: 0, y: 0, width: width, height: height))
        return context.makeImage()
    }
}

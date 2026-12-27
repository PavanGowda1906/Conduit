import Testing
@testable import ConduitHelpers

private func picture(_ width: Int = 16, _ height: Int = 9, _ color: (Int, Int) -> ThemeRGB) -> ArtPixels {
    var art = ArtPixels(width: width, height: height)
    for y in 0..<height { for x in 0..<width { art[x, y] = color(x, y) } }
    return art
}

private let white = ThemeRGB(r: 1, g: 1, b: 1)
private let black = ThemeRGB(r: 0, g: 0, b: 0)
private let hardPictures: [(String, ArtPixels)] = [
    ("white", picture { _, _ in white }),
    ("black", picture { _, _ in black }),
    ("checks", picture { x, y in (x + y).isMultiple(of: 2) ? white : black }),
    ("yellow", picture { _, _ in ThemeRGB(r: 1, g: 0.92, b: 0) }),
    ("cyan", picture { _, _ in ThemeRGB(r: 0, g: 1, b: 1) }),
    ("blue", picture { _, _ in ThemeRGB(r: 0, g: 0, b: 1) }),
    ("red", picture { _, _ in ThemeRGB(r: 0.9, g: 0.05, b: 0.05) }),
    ("stripes", picture { x, _ in x < 8 ? ThemeRGB(r: 1, g: 0.5, b: 0.1) : ThemeRGB(r: 0.1, g: 0.2, b: 0.6) }),
]

@Suite struct ArtworkPlacementTests {
    /// The sharp picture and its soft copy fill the card, whatever the picture's shape.
    @Test func theSharpPictureIsLargeButNeverCropsMoreThanAThird() {
        let cards: [(w: Double, h: Double, edge: ArtworkPlacement.Edge)] = [(1064, 252, .trailing), (410, 534, .top)]
        for card in cards {
            for aspect in [1.0, 16.0 / 9, 4.0 / 3, 0.7] {
                let p = ArtworkPlacement(width: card.w, height: card.h, aspect: aspect, edge: card.edge)
                #expect(p.width <= card.w + 0.001 && p.height <= card.h + 0.001)
                #expect(card.edge == .trailing ? p.height == card.h : p.width == card.w, "flush with the card")
                #expect(p.visibleShare(aspect: aspect) >= 0.66, "\(card) \(aspect)")
            }
        }
    }

    @Test func aPictureThatNearlyFillsTheCardFillsItWithoutAFade() {
        let p = ArtworkPlacement(width: 420, height: 440, aspect: 1, edge: .top)
        #expect(p.height == 440)
        #expect(p.fade == 0)
        let wide = ArtworkPlacement(width: 1064, height: 252, aspect: 1, edge: .trailing)
        #expect(wide.width < 1064)
        #expect(wide.fade > 0)
    }

    @Test func oddSizesDoNotBreakIt() {
        for aspect in [0, -1, .nan, .infinity] {
            let p = ArtworkPlacement(width: 400, height: 300, aspect: aspect, edge: .top)
            #expect(p.width.isFinite && p.height.isFinite && p.width > 0 && p.height > 0)
        }
        let empty = ArtworkPlacement(width: 0, height: 0, aspect: 1, edge: .top)
        #expect(empty.width == 0 && empty.height == 0)
    }
}

@Suite struct TextScrimTests {
    @Test func whiteTextIsReadableOnEveryPicture() {
        for (name, art) in hardPictures {
            let scrim = TextScrim.opacity(brightest: art.brightLuminance)
            for color in art.colors {
                let shown = color.mixed(with: black, scrim)
                #expect(white.contrast(with: shown) >= 4.5, "\(name)")
            }
        }
    }

    /// Thin white lines or lettering on black: averaged away in the small copy, still under the title.
    @Test func thinBrightLinesCount() {
        for line in [2, 3, 4] {
            let cover = picture(256, 256) { _, y in y % 16 < line ? ThemeRGB(r: 1, g: 1, b: 1) : ThemeRGB(r: 0, g: 0, b: 0) }
            #expect(cover.textLuminance() > 0.99, "\(line)")
        }
    }

    /// A sky above the text or a few stray dots do not darken the card.
    @Test func brightPartsAwayFromTheTextDoNot() {
        let sky = picture(256, 256) { _, y in y < 48 ? ThemeRGB(r: 1, g: 1, b: 1) : ThemeRGB(r: 0.1, g: 0.1, b: 0.1) }
        #expect(sky.textLuminance() < 0.05)
        let dots = picture(256, 256) { x, y in x % 16 == 0 && y % 16 == 0 ? ThemeRGB(r: 1, g: 1, b: 1) : ThemeRGB(r: 0, g: 0, b: 0) }
        #expect(dots.textLuminance() < 0.05)
        // Smaller than one block still gives an answer.
        #expect(picture(3, 2) { _, _ in ThemeRGB(r: 1, g: 1, b: 1) }.textLuminance() > 0.99)
    }

    @Test func aDarkPictureKeepsMoreOfItsColour() {
        #expect(TextScrim.opacity(brightest: 0.02) < TextScrim.opacity(brightest: 1))
        #expect(TextScrim.opacity(brightest: 1) < 0.75)
    }
}

@Suite struct AmbientTests {
    /// Muted text is the hardest to read; cards lie between the picture and the theme's own surface.
    @Test func textStaysReadableOverEveryAmbientPictureInDarkAndLight() {
        let darkMuted = ThemeRGB(r: 0.72, g: 0.72, b: 0.74), lightMuted = ThemeRGB(r: 0.31, g: 0.31, b: 0.34)
        for (name, art) in hardPictures {
            for color in art.ambient(isDark: true).colors {
                #expect(darkMuted.contrast(with: color) >= 4.5, "dark \(name) \(color.hex)")
            }
            for color in art.ambient(isDark: false).colors {
                #expect(lightMuted.contrast(with: color) >= 4.5, "light \(name) \(color.hex)")
            }
        }
    }

    @Test func itKeepsThePicturesColours() {
        let stripes = hardPictures.first { $0.0 == "stripes" }!.1
        for dark in [true, false] {
            let ambient = stripes.ambient(isDark: dark)
            let left = ambient[0, 4], right = ambient[15, 4]
            #expect(left.r > left.b, "the orange side stays warm")
            #expect(right.b > right.r, "the blue side stays cold")
        }
        // A grey picture gets no invented colour.
        let grey = picture { _, _ in ThemeRGB(r: 0.5, g: 0.5, b: 0.5) }.ambient(isDark: true)
        for c in grey.colors { #expect(abs(c.r - c.b) < 0.02 && abs(c.r - c.g) < 0.02) }
    }

    @Test func itIsSoft() {
        let ambient = hardPictures.first { $0.0 == "checks" }!.1.ambient(isDark: true)
        var worst = 0.0
        for y in 0..<ambient.height { for x in 1..<ambient.width { worst = max(worst, abs(ambient[x, y].r - ambient[x - 1, y].r)) } }
        #expect(worst < 0.08, "no hard edges: \(worst)")
    }

    @Test func itShowsOnlyWhileTheThemeFollowsAPlayingPicture() {
        #expect(AmbientRule.isOn(followsNowPlaying: true, isPlaying: true, hasArtwork: true))
        #expect(!AmbientRule.isOn(followsNowPlaying: false, isPlaying: true, hasArtwork: true))
        #expect(!AmbientRule.isOn(followsNowPlaying: true, isPlaying: false, hasArtwork: true))
        #expect(!AmbientRule.isOn(followsNowPlaying: true, isPlaying: true, hasArtwork: false))
    }

    /// Between two songs the phone reports a pause: the whole app must not turn grey and back for that.
    @Test func aShortPauseKeepsTheColours() {
        #expect(AmbientRule.waits(followsNowPlaying: true, isPlaying: false, hasArtwork: true, wasOn: true))
        #expect(!AmbientRule.waits(followsNowPlaying: true, isPlaying: false, hasArtwork: true, wasOn: false))
        #expect(!AmbientRule.waits(followsNowPlaying: false, isPlaying: false, hasArtwork: true, wasOn: true))
        #expect(!AmbientRule.waits(followsNowPlaying: true, isPlaying: false, hasArtwork: false, wasOn: true))
        #expect(!AmbientRule.waits(followsNowPlaying: true, isPlaying: true, hasArtwork: true, wasOn: true))
    }
}

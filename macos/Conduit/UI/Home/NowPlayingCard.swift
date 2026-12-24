import ConduitHelpers
import SwiftUI

/// Now Playing on Home: the whole card is the album art or video thumbnail, with the controls on it.
/// Observes only the media model and its pictures, so a media push never re-renders the dashboard.
struct NowPlayingCard: View {
    @Environment(\.pixelPalette) private var palette
    @ObservedObject var model: PhoneMediaModel
    @ObservedObject var art: NowPlayingArtStore

    /// Tall, at the side; otherwise wide, across the top.
    let isTall: Bool
    let sourceLabel: (String) -> String
    let onPrevious: () -> Void
    let onPlayPause: () -> Void
    let onNext: () -> Void

    /// What the card showed last. Playback that stops empties the model at once; the card keeps this
    /// while it fades out.
    @State private var last: (media: MediaInfo, picture: NowPlayingArtStore.Art?)?

    var body: some View {
        let live = model.media.flatMap { $0.isPresent ? $0 : nil }
        ZStack {
            if let media = live ?? last?.media {
                card(media, picture: live == nil ? last?.picture : art.art)
            }
        }
        .onReceive(model.$media) { media in
            if let media, media.isPresent { last = (media, art.art) }
        }
        .onReceive(art.$art) { picture in
            if model.media?.isPresent == true { last?.picture = picture }
        }
    }

    private func card(_ media: MediaInfo, picture: NowPlayingArtStore.Art?) -> some View {
        let ink = Ink(picture: picture, palette: palette)
        return VStack(alignment: .leading, spacing: 0) {
            // Above the text's fade, which reaches up behind it.
            chips(media, ink)
                .zIndex(1)
            Spacer(minLength: 12)
            VStack(alignment: .leading, spacing: 0) {
                titles(media, ink)
                PixelSquigglyProgress(isPlaying: media.isPlaying, trackColor: ink.track)
                    .padding(.top, 14)
                controls(media, ink)
                    .padding(.top, 14)
            }
            // Behind the text itself, out to the card's edges, so it fits one line or three.
            .background {
                if let picture {
                    TextFade(strength: picture.scrim, easesTowardsPicture: !isTall)
                        .padding(.horizontal, -Self.sidePadding)
                        .padding(.bottom, -Self.edgePadding)
                        .padding(.top, -TextFade.ramp)
                        .transition(.opacity)
                }
            }
            .animation(PixelMotion.slowEffects, value: picture?.id)
        }
        .padding(.horizontal, Self.sidePadding)
        .padding(.vertical, Self.edgePadding)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
        .background { ArtworkBackdrop(picture: picture, isTall: isTall) }
        .clipShape(RoundedRectangle(cornerRadius: 28, style: .continuous))
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Now Playing")
    }

    private static let sidePadding: CGFloat = 24
    private static let edgePadding: CGFloat = 18
    /// Keeps a long title out of the part of the wide card where the fade eases off.
    private static let wideTextWidth: CGFloat = 600

    private func chips(_ media: MediaInfo, _ ink: Ink) -> some View {
        HStack(spacing: 8) {
            HStack(spacing: 6) {
                PixelIcon("music_note", size: 15, isFilled: true)
                Text(sourceLabel(media.package))
                    .lineLimit(1)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 6)
            .background(ink.chip, in: Capsule())
            Spacer()
            if !media.isPlaying {
                Text("Paused")
                    .padding(.horizontal, 12)
                    .padding(.vertical, 6)
                    .background(ink.chip, in: Capsule())
                    .transition(.opacity)
            }
        }
        .font(PixelTypography.labelMedium)
        .foregroundStyle(ink.text)
        .animation(PixelMotion.defaultEffects, value: media.isPlaying)
    }

    private func titles(_ media: MediaInfo, _ ink: Ink) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(media.title)
                .font(PixelFonts.uiFont(size: isTall ? 24 : 28, weight: .bold))
                .foregroundStyle(ink.text)
                .lineLimit(isTall ? 3 : 1)
                .minimumScaleFactor(0.8)
                .help(media.title)
                .frame(maxWidth: isTall ? .infinity : Self.wideTextWidth, alignment: .leading)
            if !media.artist.isEmpty {
                let line = media.album.isEmpty ? media.artist : "\(media.artist), \(media.album)"
                Text(line)
                    .font(PixelTypography.bodyMedium)
                    .foregroundStyle(ink.muted)
                    .lineLimit(1)
                    .help(line)
                    .frame(maxWidth: isTall ? .infinity : Self.wideTextWidth, alignment: .leading)
            }
        }
    }

    private func controls(_ media: MediaInfo, _ ink: Ink) -> some View {
        HStack(spacing: 12) {
            if isTall { Spacer(minLength: 0) }
            PlayerButton(icon: "skip_previous", label: "Previous", ink: ink, action: onPrevious)
                .disabled(!media.canPrev)
            Button(action: onPlayPause) {
                // Circle (paused) <-> rounded square (playing). Circular corners keep the 30pt radius
                // an exact circle, so the radius can animate.
                RoundedRectangle(cornerRadius: media.isPlaying ? 18 : 30, style: .circular)
                    .fill(palette.primaryContainer)
                    .frame(width: 60, height: 60)
                    .overlay {
                        PixelIcon(media.isPlaying ? "pause" : "play_arrow", size: 30, isFilled: true)
                            .foregroundStyle(palette.onPrimaryContainer)
                            .id(media.isPlaying)
                            .transition(.scale(scale: 0.6).combined(with: .opacity))
                    }
            }
            .buttonStyle(PixelTactileButtonStyle(pressedScale: 0.94, haptic: true))
            .animation(PixelMotion.fastSpatial, value: media.isPlaying)
            .help(media.isPlaying ? "Pause" : "Play")
            .accessibilityLabel(media.isPlaying ? "Pause" : "Play")
            PlayerButton(icon: "skip_next", label: "Next", ink: ink, action: onNext)
                .disabled(!media.canNext)
            Spacer(minLength: 0)
        }
    }

    /// Colours for what lies on the card: white over a picture, the theme's own without one.
    struct Ink {
        let text: Color
        let muted: Color
        let chip: Color
        let button: Color
        let buttonHover: Color
        let track: Color

        init(picture: NowPlayingArtStore.Art?, palette: PixelPalette) {
            if picture != nil {
                text = .white
                muted = .white.opacity(0.88)
                chip = .black.opacity(0.52)
                button = .black.opacity(0.46)
                buttonHover = .black.opacity(0.62)
                track = .white.opacity(0.36)
            } else {
                text = palette.onSurface
                muted = palette.onSurfaceVariant
                chip = palette.surfaceContainerLow
                button = palette.surfaceContainerLow
                buttonHover = palette.surfaceContainerHighest
                track = palette.outlineVariant.opacity(0.6)
            }
        }
    }
}

/// The sharp picture, its soft copy wherever the sharp one does not reach, and the fade under the text.
private struct ArtworkBackdrop: View {
    @Environment(\.pixelPalette) private var palette
    let picture: NowPlayingArtStore.Art?
    let isTall: Bool

    var body: some View {
        ZStack {
            if let picture {
                filled(picture)
                    .id(picture.id)
                    .transition(Self.crossFade)
            } else {
                LinearGradient(colors: [palette.primaryContainer.opacity(0.22), .clear],
                               startPoint: .topTrailing, endPoint: .bottomLeading)
                    .background(palette.surfaceContainerHigh)
                    .transition(Self.crossFade)
            }
        }
        .animation(PixelMotion.slowEffects, value: picture?.id)
        .accessibilityHidden(true)
    }

    /// The old backdrop lies behind the new one and stays whole until that covers it, so nothing
    /// shines through in between.
    private static var crossFade: AnyTransition {
        .asymmetric(insertion: .opacity, removal: .opacity.animation(PixelMotion.slowEffects.delay(0.25)))
    }

    /// The pictures only paint inside the size they are given; a bare `.fill` image would size the card.
    private func filled(_ picture: NowPlayingArtStore.Art) -> some View {
        GeometryReader { proxy in
            let place = ArtworkPlacement(width: proxy.size.width, height: proxy.size.height, aspect: picture.aspect,
                                         edge: isTall ? .top : .trailing)
            ZStack(alignment: isTall ? .top : .trailing) {
                Color.clear.overlay { cover(picture.soft) }.clipped()
                Color.clear
                    .frame(width: place.width, height: place.height)
                    .overlay { cover(picture.image) }
                    .clipped()
                    .mask { fade(place) }
                // A touch of shade for the chips.
                LinearGradient(colors: [.black.opacity(0.20), .black.opacity(0.06)], startPoint: .top, endPoint: .center)
                FilmGrain()
            }
        }
    }

    private func cover(_ image: CGImage) -> some View {
        Image(decorative: image, scale: 1)
            .resizable()
            .interpolation(.high)
            .aspectRatio(contentMode: .fill)
    }

    @ViewBuilder
    private func fade(_ place: ArtworkPlacement) -> some View {
        if place.fade > 0 {
            let along = isTall ? place.height : place.width
            // Eased at both ends: a straight ramp shows where the picture starts.
            LinearGradient(stops: (0...8).map { step in
                let t = Double(step) / 8
                return .init(color: .black.opacity(t * t * (3 - 2 * t)), location: t * place.fade / along)
            },
                           startPoint: isTall ? .bottom : .leading, endPoint: isTall ? .top : .trailing)
        } else {
            Color.black
        }
    }
}

/// The dark fade under white text: at full strength from the first line of the title down.
private struct TextFade: View {
    /// How far above the title it begins.
    static let ramp: CGFloat = 56

    let strength: Double
    /// The wide card keeps its text left of the sharp picture, which may stay brighter.
    let easesTowardsPicture: Bool

    var body: some View {
        GeometryReader { proxy in
            let ramp = min(Self.ramp / max(proxy.size.height, 1), 1)
            let stops: [Gradient.Stop] = (0...6).map { step in
                let t = Double(step) / 6
                return .init(color: .black.opacity(strength * t * t * (3 - 2 * t)), location: t * ramp)
            } + [.init(color: .black.opacity(min(strength + 0.16, 0.92)), location: 1)]
            LinearGradient(stops: stops, startPoint: .top, endPoint: .bottom)
                .mask {
                    LinearGradient(stops: easesTowardsPicture
                        ? [.init(color: .black, location: 0.70), .init(color: .black.opacity(0.45), location: 1)]
                        : [.init(color: .black, location: 0)],
                                   startPoint: .leading, endPoint: .trailing)
                }
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

private struct PlayerButton: View {
    @Environment(\.isEnabled) private var isEnabled
    @State private var hovering = false
    let icon: String
    let label: String
    let ink: NowPlayingCard.Ink
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            PixelIcon(icon, size: 22, isFilled: true)
                .foregroundStyle(ink.text)
                .frame(width: 44, height: 44)
                .background(hovering && isEnabled ? ink.buttonHover : ink.button, in: Circle())
        }
        .buttonStyle(PixelTactileButtonStyle())
        .opacity(isEnabled ? 1 : 0.4)
        .onHover { hovering = $0 }
        .animation(PixelMotion.fastEffects, value: hovering)
        .help(label)
        .accessibilityLabel(label)
    }
}

/// Nothing playing: one slim row, so the controls below move up.
struct NothingPlayingRow: View {
    @Environment(\.pixelPalette) private var palette
    let message: String
    /// Set when Conduit cannot see media on the phone until the user allows something.
    let fix: (title: String, action: () -> Void)?

    var body: some View {
        HStack(spacing: 14) {
            PixelIcon("music_note", size: 20)
                .foregroundStyle(palette.onSurfaceVariant)
                .frame(width: 40, height: 40)
                .background(palette.surfaceContainerLow, in: Circle())
            VStack(alignment: .leading, spacing: 2) {
                Text("Nothing playing")
                    .font(PixelTypography.labelLarge)
                    .foregroundStyle(palette.onSurface)
                Text(message)
                    .font(PixelTypography.labelSmall)
                    .foregroundStyle(palette.onSurfaceVariant)
                    .lineLimit(2)
            }
            Spacer(minLength: 0)
            if let fix {
                PixelPillButton(fix.title, role: .surface, height: 32, action: fix.action)
                    .fixedSize()
            }
        }
        .padding(.horizontal, 14)
        .frame(maxWidth: .infinity, minHeight: HomeArrangement.slimPlayerHeight, alignment: .leading)
        .background(palette.surfaceContainerHigh, in: RoundedRectangle(cornerRadius: 24, style: .continuous))
    }
}

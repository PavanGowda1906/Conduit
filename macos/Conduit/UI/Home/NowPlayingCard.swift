import ConduitHelpers
import SwiftUI

/// Now Playing on Home: the whole card is the album art or video thumbnail, with the controls on it.
/// Observes only the media models and their pictures, so a media push never re-renders the dashboard.
struct NowPlayingCard: View {
    @Environment(\.pixelPalette) private var palette
    @ObservedObject var model: PhoneMediaModel
    @ObservedObject var player: PhonePlayer
    @ObservedObject var art: NowPlayingArtStore
    let sound: PhoneSoundController
    let phoneName: String

    /// Tall, at the side; otherwise wide, across the top.
    let isTall: Bool
    let sourceLabel: (String) -> String
    let onPrevious: () -> Void
    let onPlayPause: () -> Void
    let onNext: () -> Void

    /// What the card showed last. Playback that stops empties the model at once; the card keeps this
    /// while it fades out.
    @State private var last: (media: MediaInfo, picture: NowPlayingArtStore.Art?, state: PlayerState?)?
    /// Every song change passes through a short pause; "Paused" is for one that lasts.
    @State private var showsPaused = false

    var body: some View {
        let live = model.media.flatMap { $0.isPresent ? $0 : nil }
        ZStack {
            if let media = live ?? last?.media {
                card(media, picture: live == nil ? last?.picture : art.art,
                     state: live == nil ? last?.state : state(for: media))
            }
        }
        .task(id: live?.isPlaying) {
            guard live?.isPlaying == false else { return showsPaused = false }
            try? await Task.sleep(for: .milliseconds(1500))
            if !Task.isCancelled { showsPaused = true }
        }
        .onReceive(model.$media) { media in
            if let media, media.isPresent { last = (media, art.art, state(for: media)) }
        }
        .onReceive(art.$art) { picture in
            if model.media?.isPresent == true { last?.picture = picture }
        }
        .onReceive(player.$state) { state in
            if let media = model.media, media.isPresent, state?.package == media.package { last?.state = state }
        }
    }

    /// The two arrive one after the other: for a moment they may be about different apps.
    private func state(for media: MediaInfo) -> PlayerState? {
        player.state?.package == media.package ? player.state : nil
    }

    private func card(_ media: MediaInfo, picture: NowPlayingArtStore.Art?, state: PlayerState?) -> some View {
        let ink = Ink(picture: picture, palette: palette)
        let slots = PlayerSlots(state: state, isTall: isTall)
        return VStack(alignment: .leading, spacing: 0) {
            // Above the text's fade, which reaches up behind it.
            chips(media, state, ink)
                .zIndex(1)
            Spacer(minLength: 12)
            VStack(alignment: .leading, spacing: 0) {
                titles(media, ink)
                PlayerTimeline(state: state, media: media, isTall: isTall, ink: ink) {
                    player.change(.seek(ms: $0))
                }
                .padding(.top, 14)
                controls(media, state, slots, ink)
                    .padding(.top, 14)
                if isTall, let state, !slots.row.isEmpty {
                    HStack(spacing: 10) {
                        ForEach(slots.row) { item($0, state, ink) }
                        if !slots.menu.isEmpty { more(slots.menu, state, ink) }
                    }
                    .frame(maxWidth: .infinity)
                    .padding(.top, 12)
                }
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
            .animation(PixelMotion.defaultEffects, value: slots)
        }
        .padding(.horizontal, Self.sidePadding)
        .padding(.vertical, Self.edgePadding)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
        .background { ArtworkBackdrop(picture: picture, isTall: isTall) }
        .clipShape(RoundedRectangle(cornerRadius: 28, style: .continuous))
        .environment(\.pixelSurfacePlace, .inside)
        .background {
            // A picture covers the card.
            if picture == nil { PixelGlassBacking(shape: RoundedRectangle(cornerRadius: 28, style: .continuous)) }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Now Playing")
    }

    private static let sidePadding: CGFloat = 24
    private static let edgePadding: CGFloat = 18
    /// Keeps a long title out of the part of the wide card where the fade eases off.
    private static let wideTextWidth: CGFloat = 600

    private func chips(_ media: MediaInfo, _ state: PlayerState?, _ ink: Ink) -> some View {
        let volume = state.flatMap { $0.volumeMax > 0 ? $0 : nil }
        return
        HStack(spacing: 8) {
            HStack(spacing: 6) {
                PixelIcon("music_note", size: 15, isFilled: true)
                Text(sourceLabel(media.package))
                    .lineLimit(1)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 6)
            .background(ink.chip, in: Capsule())
            SoundOutputButton(sound: sound, phoneName: phoneName, ink: ink)
            Spacer()
            // The narrow card has no room for both; its play button says the same.
            if showsPaused, !media.isPlaying, !isTall || volume == nil {
                Text("Paused")
                    .padding(.horizontal, 12)
                    .padding(.vertical, 6)
                    .background(ink.chip, in: Capsule())
                    .transition(.opacity)
            }
            if let volume {
                PlayerVolume(level: volume.volume, maximum: volume.volumeMax, ink: ink) { player.change(.volume($0)) }
            }
        }
        .font(PixelTypography.labelMedium)
        .foregroundStyle(ink.text)
        .animation(PixelMotion.defaultEffects, value: showsPaused)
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

    private func controls(_ media: MediaInfo, _ state: PlayerState?, _ slots: PlayerSlots, _ ink: Ink) -> some View {
        HStack(spacing: isTall ? 10 : 12) {
            if isTall { Spacer(minLength: 0) }
            if let state, let left = slots.left { item(left, state, ink) }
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
            if let state {
                if let right = slots.right { item(right, state, ink) }
                if !isTall, !slots.row.isEmpty {
                    ViewThatFits(in: .horizontal) {
                        line(slots.row, state, ink, hasRoomForLabels: true)
                        line(slots.row, state, ink, hasRoomForLabels: false)
                    }
                    .padding(.leading, 12)
                }
            }
            Spacer(minLength: 0)
        }
    }

    /// Smaller than previous and next, which are used most.
    private static let itemSize: CGFloat = 38

    private func line(_ items: [PlayerSlots.Item], _ state: PlayerState, _ ink: Ink, hasRoomForLabels: Bool) -> some View {
        HStack(spacing: 10) {
            ForEach(items) { item($0, state, ink, hasRoomForLabels: hasRoomForLabels) }
        }
    }

    private func item(_ item: PlayerSlots.Item, _ state: PlayerState, _ ink: Ink, hasRoomForLabels: Bool = false) -> some View {
        PlayerItemButton(item: item, state: state, player: player, ink: ink, size: Self.itemSize, hasRoomForLabels: hasRoomForLabels)
            .transition(.opacity)
    }

    private func more(_ items: [PlayerSlots.Item], _ state: PlayerState, _ ink: Ink) -> some View {
        Menu {
            ForEach(items) { item in
                switch item {
                case .own(let button):
                    Button(button.label) { player.press(button) }
                case .speed:
                    Menu("Speed") { PlayerSpeedChoices(state: state, player: player) }
                case .back: Button("Back 10 seconds") { player.skip(seconds: -10) }
                case .forward: Button("Forward 10 seconds") { player.skip(seconds: 10) }
                // Always beside the big buttons, or first in the line.
                case .heart, .thumbUp, .thumbDown: EmptyView()
                }
            }
        } label: {
            PixelIcon("more_horiz", size: 20)
                .foregroundStyle(ink.text)
                .frame(width: Self.itemSize, height: Self.itemSize)
                .background(ink.button, in: Circle())
                .contentShape(Circle())
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .fixedSize()
        .help("More")
        .accessibilityLabel("More")
    }

    /// Colours for what lies on the card: white over a picture, the theme's own without one.
    struct Ink {
        let text: Color
        let muted: Color
        /// On a button filled with `text`.
        let selectedText: Color
        let chip: Color
        let button: Color
        let buttonHover: Color
        let track: Color
        let played: Color

        init(picture: NowPlayingArtStore.Art?, palette: PixelPalette) {
            if picture != nil {
                text = .white
                selectedText = .black
                muted = .white.opacity(0.88)
                chip = .black.opacity(0.52)
                button = .black.opacity(0.46)
                buttonHover = .black.opacity(0.62)
                track = .white.opacity(0.36)
                played = palette.primaryContainer
            } else {
                text = palette.onSurface
                selectedText = palette.surface
                muted = palette.onSurfaceVariant
                chip = palette.surfaceContainerLow
                button = palette.surfaceContainerLow
                buttonHover = palette.surfaceContainerHighest
                track = palette.onSurfaceVariant.opacity(0.45)
                played = palette.primary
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

/// Nothing playing: one slim row, so the controls below move up.
struct NothingPlayingRow: View {
    @Environment(\.pixelPalette) private var palette
    let message: String
    /// Set when Conduit cannot see media on the phone until the user allows something.
    let fix: (title: String, action: () -> Void)?
    let sound: PhoneSoundController
    let phoneName: String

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
            SoundOutputButton(sound: sound, phoneName: phoneName, ink: NowPlayingCard.Ink(picture: nil, palette: palette))
        }
        .padding(.horizontal, 14)
        .frame(maxWidth: .infinity, minHeight: HomeArrangement.slimPlayerHeight, alignment: .leading)
        .pixelSurface(palette.surfaceContainerHigh, in: RoundedRectangle(cornerRadius: 24, style: .continuous))
    }
}

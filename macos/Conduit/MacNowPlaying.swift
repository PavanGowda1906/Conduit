import AppKit
import Combine
import ConduitHelpers
import MediaPlayer

/// The phone's song as this Mac's Now Playing: Control Center, the keyboard's play key and island apps show and
/// control it, as they do a song this Mac plays. macOS hands the title and the picture to any app that asks, so
/// there is a switch for it.
@MainActor
final class MacNowPlaying: ObservableObject {
    @Published var isOn: Bool {
        didSet { UserDefaults.standard.set(isOn, forKey: DefaultsKey.macNowPlaying.rawValue) }
    }

    struct Controls {
        var isPlaying: @MainActor () -> Bool
        var playPause: @MainActor () -> Void
        var next: @MainActor () -> Void
        var previous: @MainActor () -> Void
        var seek: @MainActor (_ ms: Int64) -> Void
    }

    private let controls: Controls
    private var rule = MacSongRule()
    private var song: MacSong?
    private var picture: (id: Int, artwork: MPMediaItemArtwork)?
    private var shown: MacSong?
    private var leaves: Task<Void, Never>?
    private var subscriptions: Set<AnyCancellable> = []

    init(songs: AnyPublisher<MacSong?, Never>, pictures: AnyPublisher<(id: Int, image: CGImage)?, Never>, controls: Controls) {
        self.controls = controls
        UserDefaults.standard.register(defaults: [DefaultsKey.macNowPlaying.rawValue: true])
        isOn = UserDefaults.standard.bool(forKey: DefaultsKey.macNowPlaying.rawValue)
        // The title, the position and the play state of a new song arrive one after the other.
        songs.combineLatest($isOn).map { $1 ? $0 : nil }.removeDuplicates()
            .debounce(for: .milliseconds(100), scheduler: DispatchQueue.main)
            .sink { [weak self] song in
                self?.song = song
                self?.update()
            }
            .store(in: &subscriptions)
        pictures.sink { [weak self] next in
            guard let self, next?.id != self.picture?.id else { return }
            self.picture = next.map { ($0.id, Self.artwork($0.image)) }
            if let shown = self.shown { self.publish(shown) }
        }
        .store(in: &subscriptions)
    }

    /// The app quits.
    func shutdown() {
        subscriptions = []
        song = nil
        update()
    }

    private func update() {
        let now = Date()
        let shows = rule.shows(song, at: now)
        leaves?.cancel()
        leaves = rule.leavesAt.map { due in
            Task { [weak self] in
                try? await Task.sleep(for: .seconds(max(due.timeIntervalSinceNow, 0) + 0.1))
                if !Task.isCancelled { self?.update() }
            }
        }
        guard shows, let song else { return clear() }
        if let shown, song.looksLike(shown, at: now) { return }
        if shown == nil { listen() }
        shown = song
        publish(song)
    }

    private func publish(_ song: MacSong) {
        var info: [String: Any] = [
            MPMediaItemPropertyTitle: song.title,
            MPNowPlayingInfoPropertyPlaybackRate: song.rate,
        ]
        if !song.artist.isEmpty { info[MPMediaItemPropertyArtist] = song.artist }
        if !song.album.isEmpty { info[MPMediaItemPropertyAlbumTitle] = song.album }
        if let seconds = song.seconds { info[MPMediaItemPropertyPlaybackDuration] = seconds }
        if let elapsed = song.elapsed(at: Date()) { info[MPNowPlayingInfoPropertyElapsedPlaybackTime] = elapsed }
        if let picture { info[MPMediaItemPropertyArtwork] = picture.artwork }
        let commands = MPRemoteCommandCenter.shared()
        commands.nextTrackCommand.isEnabled = song.canNext
        commands.previousTrackCommand.isEnabled = song.canPrevious
        commands.changePlaybackPositionCommand.isEnabled = song.canSeek
        let center = MPNowPlayingInfoCenter.default()
        center.nowPlayingInfo = info
        center.playbackState = song.isPlaying ? .playing : .paused
    }

    private func clear() {
        guard shown != nil else { return }
        shown = nil
        for (command, _) in commands { command.removeTarget(nil) }
        MPRemoteCommandCenter.shared().changePlaybackPositionCommand.removeTarget(nil)
        let center = MPNowPlayingInfoCenter.default()
        center.nowPlayingInfo = nil
        center.playbackState = .stopped
    }

    // MARK: Play, next and the others, pressed on this Mac

    private enum Press: Sendable { case toggle, play, pause, next, previous }

    private var commands: [(MPRemoteCommand, Press)] {
        let c = MPRemoteCommandCenter.shared()
        return [(c.togglePlayPauseCommand, .toggle), (c.playCommand, .play), (c.pauseCommand, .pause),
                (c.nextTrackCommand, .next), (c.previousTrackCommand, .previous)]
    }

    private func listen() {
        for (command, press) in commands {
            command.isEnabled = true
            command.addTarget { @Sendable [weak self] _ in
                Task { @MainActor in self?.pressed(press) }
                return .success
            }
        }
        MPRemoteCommandCenter.shared().changePlaybackPositionCommand.addTarget { @Sendable [weak self] event in
            guard let seconds = (event as? MPChangePlaybackPositionCommandEvent)?.positionTime, seconds.isFinite, seconds >= 0
            else { return .commandFailed }
            let ms = Int64(min(seconds, 1_000_000) * 1000)
            Task { @MainActor in self?.controls.seek(ms) }
            return .success
        }
    }

    private func pressed(_ press: Press) {
        switch press {
        case .toggle: controls.playPause()
        case .play: if !controls.isPlaying() { controls.playPause() }
        case .pause: if controls.isPlaying() { controls.playPause() }
        case .next: controls.next()
        case .previous: controls.previous()
        }
    }

    /// macOS asks for the picture on a thread of its own.
    private nonisolated static func artwork(_ image: CGImage) -> MPMediaItemArtwork {
        let size = CGSize(width: image.width, height: image.height)
        return MPMediaItemArtwork(boundsSize: size) { @Sendable _ in NSImage(cgImage: image, size: size) }
    }
}

extension MacNowPlaying {
    convenience init(telemetry: TelemetryStore, art: NowPlayingArtStore) {
        self.init(
            songs: telemetry.mediaModel.$media.combineLatest(telemetry.player.$state).map { media, player in
                guard let media, media.isPresent else { return nil }
                return MacSong(title: media.title, artist: media.artist, album: media.album, isPlaying: media.isPlaying,
                               canNext: media.canNext, canPrevious: media.canPrev, package: media.package, player: player)
            }.eraseToAnyPublisher(),
            pictures: art.$art.map { $0.map { ($0.id, $0.image) } }.eraseToAnyPublisher(),
            controls: Controls(isPlaying: { telemetry.isPlaying }, playPause: { telemetry.togglePlayPause() },
                               next: { telemetry.next() }, previous: { telemetry.prev() },
                               seek: { telemetry.player.change(.seek(ms: $0)) })
        )
    }
}

import Foundation

/// The phone's song as this Mac's own Now Playing shows it. In memory only, never logged.
public struct MacSong: Equatable, Sendable {
    public var title: String
    public var artist: String
    public var album: String
    public var isPlaying: Bool
    public var canNext: Bool
    public var canPrevious: Bool
    /// Nil with an older phone app: it tells no position.
    public var player: PlayerState?

    /// `player` counts only when it is about the same app: the two arrive one after the other.
    public init(title: String, artist: String, album: String, isPlaying: Bool, canNext: Bool, canPrevious: Bool,
                package: String, player: PlayerState?) {
        self.title = title
        self.artist = artist
        self.album = album
        self.isPlaying = isPlaying
        self.canNext = canNext
        self.canPrevious = canPrevious
        self.player = player?.package == package ? player : nil
    }

    public var canSeek: Bool { player?.canSeek == true && seconds != nil }

    /// Its length; nil for a live stream.
    public var seconds: Double? {
        guard let ms = player?.durationMs, ms > 0 else { return nil }
        return Double(ms) / 1000
    }

    public func elapsed(at date: Date) -> Double? { player.map { Double($0.position(at: date)) / 1000 } }

    /// How fast the position moves by itself; 0 while paused or loading.
    public var rate: Double {
        guard isPlaying else { return 0 }
        guard let player else { return 1 }
        return player.isAdvancing ? player.speed : 0
    }

    /// Nothing to tell macOS anew: the phone repeats itself whenever its volume or a button changes.
    public func looksLike(_ other: MacSong, at date: Date) -> Bool {
        guard title == other.title, artist == other.artist, album == other.album, isPlaying == other.isPlaying,
              canNext == other.canNext, canPrevious == other.canPrevious, canSeek == other.canSeek,
              seconds == other.seconds, rate == other.rate
        else { return false }
        switch (elapsed(at: date), other.elapsed(at: date)) {
        case (nil, nil): return true
        case let (a?, b?): return abs(a - b) < 1
        default: return false
        }
    }
}

/// When the phone's song stands in this Mac's Now Playing. The play key goes to whatever stands there, so a song
/// nobody started stays out, and one that was paused leaves after a while.
public struct MacSongRule: Sendable {
    public static let pausedFor: TimeInterval = 600

    private var played = false
    private var pausedAt: Date?

    public init() {}

    /// When a paused song leaves; nil while it plays or nothing stands there.
    public var leavesAt: Date? { pausedAt.map { $0 + Self.pausedFor } }

    public mutating func shows(_ song: MacSong?, at date: Date) -> Bool {
        guard let song else {
            self = MacSongRule()
            return false
        }
        if song.isPlaying {
            played = true
            pausedAt = nil
            return true
        }
        guard played else { return false }
        let since = pausedAt ?? date
        pausedAt = since
        guard date < since + Self.pausedFor else {
            self = MacSongRule()
            return false
        }
        return true
    }
}

import ConduitHelpers
import Foundation
import Testing

struct MacSongTests {
    private let start = Date(timeIntervalSince1970: 1_000_000)

    private func player(_ package: String = "music", position: Int64 = 30_000, length: Int64 = 200_000, moves: Bool = true) -> PlayerState {
        var state = PlayerState(package: package, receivedAt: start)
        state.positionMs = position
        state.durationMs = length
        state.isAdvancing = moves
        state.canSeek = true
        return state
    }

    private func song(playing: Bool = true, player: PlayerState?) -> MacSong {
        MacSong(title: "Song", artist: "Singer", album: "", isPlaying: playing, canNext: true, canPrevious: false,
                package: "music", player: player)
    }

    @Test func theyShowWhereTheSongIs() {
        let playing = song(player: player())
        #expect(playing.elapsed(at: start + 10) == 40)
        #expect(playing.seconds == 200)
        #expect(playing.rate == 1)
        #expect(playing.canSeek)
        #expect(song(playing: false, player: player(moves: false)).rate == 0)
        // Loading: it plays, but does not move.
        #expect(song(player: player(moves: false)).rate == 0)
    }

    @Test func anOlderPhoneAppTellsNoPosition() {
        let plain = song(player: nil)
        #expect(plain.elapsed(at: start) == nil)
        #expect(plain.seconds == nil)
        #expect(plain.rate == 1)
        #expect(!plain.canSeek)
    }

    @Test func aLiveStreamHasNoLengthAndNoSeeking() {
        let live = song(player: player(length: -1))
        #expect(live.seconds == nil)
        #expect(!live.canSeek)
        #expect(live.rate == 1)
    }

    @Test func anotherAppsPositionIsNotUsed() {
        #expect(song(player: player("video")).player == nil)
    }

    @Test func theSameSongAgainIsNoNews() {
        let shown = song(player: player())
        var later = player(position: 40_200)
        later.receivedAt = start + 10
        later.volume = 7
        #expect(song(player: later).looksLike(shown, at: start + 10))
        later.positionMs = 90_000
        #expect(!song(player: later).looksLike(shown, at: start + 10))
        #expect(!song(playing: false, player: player()).looksLike(shown, at: start))
        #expect(!song(player: nil).looksLike(shown, at: start))
    }

    /// What the rule says to each song in turn.
    private func answers(_ rule: inout MacSongRule, _ songs: [(MacSong?, TimeInterval)]) -> [Bool] {
        songs.map { rule.shows($0.0, at: start + $0.1) }
    }

    @Test func aSongNobodyStartedStaysOut() {
        var rule = MacSongRule()
        let paused = song(playing: false, player: nil)
        let before = answers(&rule, [(paused, 0)])
        #expect(before == [false] && rule.leavesAt == nil)
        let after = answers(&rule, [(song(player: nil), 1), (paused, 2)])
        #expect(after == [true, true])
    }

    @Test func aPausedSongLeavesAfterAWhile() {
        var rule = MacSongRule()
        let playing = song(player: nil), paused = song(playing: false, player: nil)
        let due = 5 + MacSongRule.pausedFor
        // News while it is paused does not start the time again.
        let first = answers(&rule, [(playing, 0), (paused, 5), (paused, 100)])
        #expect(first == [true, true, true] && rule.leavesAt == start + due)
        let gone = answers(&rule, [(paused, due), (paused, due + 1)])
        #expect(gone == [false, false] && rule.leavesAt == nil)
        let again = answers(&rule, [(playing, due + 2)])
        #expect(again == [true])
    }

    @Test func aPhoneThatIsGoneTakesItsSongAlong() {
        var rule = MacSongRule()
        let all = answers(&rule, [(song(player: nil), 0), (nil, 1), (song(playing: false, player: nil), 2)])
        #expect(all == [true, false, false])
    }
}

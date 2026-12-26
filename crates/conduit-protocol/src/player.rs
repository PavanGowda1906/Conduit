//! The playing app's own controls: position, seeking, speed, rating, volume, its extra buttons and
//! a sharp picture. Only spoken with a phone that advertises [`CAP_PLAYER`](crate::rpc::CAP_PLAYER);
//! `telemetry.media` and `media.control` (`device`) stay as they are for every other pair.
//!
//! Little-endian; `str` = `u16` length + UTF-8; `blob` = `u32` length + bytes; `bool` = `u8` 0/1.
//!
//! ```text
//! PlayerState     available bool | package str | is_advancing bool | position_ms i64 | duration_ms i64 (-1 unknown) |
//!                 speed_milli u32 | flags u8 (1 seek, 2 speed) | rating_kind u8 (0 none, 1 heart, 2 thumbs) |
//!                 rating u8 (0 none, 1 up, 2 down) | volume u16 | volume_max u16 (0: cannot be set) |
//!                 artwork_id u32 (0: none) | count u8 (<= 6) | count x { id str | label str | icon u32 (0: none) }
//! PlayerCommand   package str | code u8 | 0 seek: position_ms i64 | 1 button: id str | 2 rate: rating u8 |
//!                 3 speed: speed_milli u32 | 4 volume: u16
//!
//! player.get      (empty)                      -> PlayerState
//! player.command  PlayerCommand                (409: another app plays by now, or it no longer offers this)
//! player.icon     package str | icon u32       -> png blob (<= 8 KiB, white with alpha)
//!                                              (404: of no use as an icon; 409: no button shows it now, ask again)
//! player.artwork  max_edge_px u16              -> artwork_id u32 | jpeg blob (<= 512 KiB)
//!
//! PUSH telemetry.player PlayerState            (right after telemetry.media; on a change, never on a tick)
//! ```
//!
//! `position_ms` is the position at the moment of sending. `Debug` output never shows labels, ids or
//! pictures.

use crate::error::ProtocolError;
use crate::wire::{put_bytes, put_string, Reader};
use std::fmt;

pub const METHOD_PLAYER_GET: &str = "player.get";
pub const METHOD_PLAYER_COMMAND: &str = "player.command";
pub const METHOD_PLAYER_ICON: &str = "player.icon";
pub const METHOD_PLAYER_ARTWORK: &str = "player.artwork";
pub const TOPIC_TELEMETRY_PLAYER: &str = "telemetry.player";

pub const MAX_PLAYER_BUTTONS: usize = 6;
pub const MAX_PLAYER_PACKAGE_LEN: usize = 255;
pub const MAX_PLAYER_BUTTON_ID_LEN: usize = 255;
pub const MAX_PLAYER_BUTTON_LABEL_LEN: usize = 128;
pub const MAX_PLAYER_ICON_BYTES: usize = 8 * 1024;
pub const MAX_PLAYER_ARTWORK_BYTES: usize = 512 * 1024;
/// Longest side the Mac asks for; Android itself caps what an app may hand over at about this.
pub const PLAYER_ARTWORK_EDGE: u16 = 1024;

/// Longer than any recording (115 days). What is above it is no usable time.
pub const MAX_PLAYER_TIME_MS: i64 = 10_000_000_000;

const FLAG_SEEK: u8 = 1;
const FLAG_SPEED: u8 = 2;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RatingKind {
    #[default]
    None,
    Heart,
    Thumbs,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Rating {
    #[default]
    None,
    Up,
    Down,
}

impl RatingKind {
    fn code(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Heart => 1,
            Self::Thumbs => 2,
        }
    }

    fn from_code(c: u8) -> Result<Self, ProtocolError> {
        match c {
            0 => Ok(Self::None),
            1 => Ok(Self::Heart),
            2 => Ok(Self::Thumbs),
            _ => Err(ProtocolError::Malformed("unknown rating kind")),
        }
    }
}

impl Rating {
    fn code(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Up => 1,
            Self::Down => 2,
        }
    }

    fn from_code(c: u8) -> Result<Self, ProtocolError> {
        match c {
            0 => Ok(Self::None),
            1 => Ok(Self::Up),
            2 => Ok(Self::Down),
            _ => Err(ProtocolError::Malformed("unknown rating")),
        }
    }
}

/// A button the playing app adds itself (like, shuffle, repeat, ...).
#[derive(Clone, PartialEq, Eq)]
pub struct PlayerButton {
    pub id: String,
    pub label: String,
    /// For `player.icon`; 0 without one.
    pub icon: u32,
}

impl fmt::Debug for PlayerButton {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlayerButton").finish_non_exhaustive()
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct PlayerState {
    pub available: bool,
    pub package: String,
    /// The position moves on by itself (playing, not buffering).
    pub is_advancing: bool,
    pub position_ms: i64,
    /// -1 when unknown, as for a live stream. Never above [`MAX_PLAYER_TIME_MS`] once decoded.
    pub duration_ms: i64,
    pub speed_milli: u32,
    pub can_seek: bool,
    pub can_set_speed: bool,
    pub rating_kind: RatingKind,
    pub rating: Rating,
    pub volume: u16,
    /// 0 when the volume cannot be set from here.
    pub volume_max: u16,
    /// Changes with the picture; 0 without one.
    pub artwork_id: u32,
    pub buttons: Vec<PlayerButton>,
}

impl fmt::Debug for PlayerState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlayerState")
            .field("available", &self.available)
            .field("is_advancing", &self.is_advancing)
            .field("buttons", &self.buttons.len())
            .field("has_artwork", &(self.artwork_id != 0))
            .finish_non_exhaustive()
    }
}

impl PlayerState {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        if self.buttons.len() > MAX_PLAYER_BUTTONS {
            return Err(ProtocolError::Malformed("too many player buttons"));
        }
        let mut out = Vec::with_capacity(96);
        out.push(u8::from(self.available));
        put_string(&mut out, &self.package, MAX_PLAYER_PACKAGE_LEN)?;
        out.push(u8::from(self.is_advancing));
        out.extend_from_slice(&self.position_ms.to_le_bytes());
        out.extend_from_slice(&self.duration_ms.to_le_bytes());
        out.extend_from_slice(&self.speed_milli.to_le_bytes());
        let mut flags = 0;
        if self.can_seek {
            flags |= FLAG_SEEK;
        }
        if self.can_set_speed {
            flags |= FLAG_SPEED;
        }
        out.push(flags);
        out.push(self.rating_kind.code());
        out.push(self.rating.code());
        out.extend_from_slice(&self.volume.to_le_bytes());
        out.extend_from_slice(&self.volume_max.to_le_bytes());
        out.extend_from_slice(&self.artwork_id.to_le_bytes());
        out.push(self.buttons.len() as u8);
        for b in &self.buttons {
            put_string(&mut out, &b.id, MAX_PLAYER_BUTTON_ID_LEN)?;
            put_string(&mut out, &b.label, MAX_PLAYER_BUTTON_LABEL_LEN)?;
            out.extend_from_slice(&b.icon.to_le_bytes());
        }
        Ok(out)
    }

    /// Unknown flags and a longer record from a newer phone are ignored.
    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let available = r.bool()?;
        let package = r.string(MAX_PLAYER_PACKAGE_LEN)?;
        let mut is_advancing = r.bool()?;
        let mut position_ms = r.i64()?;
        let mut duration_ms = r.i64()?;
        if position_ms < 0 || duration_ms < -1 {
            return Err(ProtocolError::Malformed("negative player time"));
        }
        if duration_ms > MAX_PLAYER_TIME_MS {
            duration_ms = -1;
        }
        if position_ms > MAX_PLAYER_TIME_MS {
            position_ms = 0;
            is_advancing = false;
        }
        let speed_milli = r.u32()?;
        let flags = r.u8()?;
        let rating_kind = RatingKind::from_code(r.u8()?)?;
        let rating = Rating::from_code(r.u8()?)?;
        let volume = r.u16()?;
        let volume_max = r.u16()?;
        let artwork_id = r.u32()?;
        let count = usize::from(r.u8()?);
        if count > MAX_PLAYER_BUTTONS {
            return Err(ProtocolError::Malformed("too many player buttons"));
        }
        let mut buttons = Vec::with_capacity(count);
        for _ in 0..count {
            buttons.push(PlayerButton {
                id: r.string(MAX_PLAYER_BUTTON_ID_LEN)?,
                label: r.string(MAX_PLAYER_BUTTON_LABEL_LEN)?,
                icon: r.u32()?,
            });
        }
        r.finish_lenient();
        Ok(Self {
            available,
            package,
            is_advancing,
            position_ms,
            duration_ms,
            speed_milli,
            can_seek: flags & FLAG_SEEK != 0,
            can_set_speed: flags & FLAG_SPEED != 0,
            rating_kind,
            rating,
            volume,
            volume_max,
            artwork_id,
            buttons,
        })
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum PlayerAction {
    Seek { position_ms: i64 },
    /// A [`PlayerButton::id`].
    Button { id: String },
    Rate(Rating),
    Speed { milli: u32 },
    Volume(u16),
}

impl PlayerAction {
    fn code(&self) -> u8 {
        match self {
            Self::Seek { .. } => 0,
            Self::Button { .. } => 1,
            Self::Rate(_) => 2,
            Self::Speed { .. } => 3,
            Self::Volume(_) => 4,
        }
    }
}

/// An action for one app: the phone refuses it once another app plays.
#[derive(Clone, PartialEq, Eq)]
pub struct PlayerCommand {
    pub package: String,
    pub action: PlayerAction,
}

impl fmt::Debug for PlayerCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlayerCommand").field("code", &self.action.code()).finish_non_exhaustive()
    }
}

impl PlayerCommand {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut out = Vec::with_capacity(48);
        put_string(&mut out, &self.package, MAX_PLAYER_PACKAGE_LEN)?;
        out.push(self.action.code());
        match &self.action {
            PlayerAction::Seek { position_ms } => {
                if *position_ms < 0 {
                    return Err(ProtocolError::Malformed("negative player time"));
                }
                out.extend_from_slice(&position_ms.to_le_bytes());
            }
            PlayerAction::Button { id } => put_string(&mut out, id, MAX_PLAYER_BUTTON_ID_LEN)?,
            PlayerAction::Rate(r) => out.push(r.code()),
            PlayerAction::Speed { milli } => out.extend_from_slice(&milli.to_le_bytes()),
            PlayerAction::Volume(v) => out.extend_from_slice(&v.to_le_bytes()),
        }
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let package = r.string(MAX_PLAYER_PACKAGE_LEN)?;
        let action = match r.u8()? {
            0 => {
                let position_ms = r.i64()?;
                if position_ms < 0 {
                    return Err(ProtocolError::Malformed("negative player time"));
                }
                PlayerAction::Seek { position_ms }
            }
            1 => PlayerAction::Button { id: r.string(MAX_PLAYER_BUTTON_ID_LEN)? },
            2 => PlayerAction::Rate(Rating::from_code(r.u8()?)?),
            3 => PlayerAction::Speed { milli: r.u32()? },
            4 => PlayerAction::Volume(r.u16()?),
            _ => return Err(ProtocolError::Malformed("unknown player command")),
        };
        r.finish_lenient();
        Ok(Self { package, action })
    }
}

pub fn encode_player_icon_request(package: &str, icon: u32) -> Result<Vec<u8>, ProtocolError> {
    let mut out = Vec::with_capacity(8 + package.len());
    put_string(&mut out, package, MAX_PLAYER_PACKAGE_LEN)?;
    out.extend_from_slice(&icon.to_le_bytes());
    Ok(out)
}

pub fn decode_player_icon_request(buf: &[u8]) -> Result<(String, u32), ProtocolError> {
    let mut r = Reader::new(buf);
    let v = (r.string(MAX_PLAYER_PACKAGE_LEN)?, r.u32()?);
    r.finish_lenient();
    Ok(v)
}

pub fn encode_player_icon(png: &[u8]) -> Result<Vec<u8>, ProtocolError> {
    let mut out = Vec::with_capacity(4 + png.len());
    put_bytes(&mut out, png, MAX_PLAYER_ICON_BYTES)?;
    Ok(out)
}

pub fn decode_player_icon(buf: &[u8]) -> Result<Vec<u8>, ProtocolError> {
    let mut r = Reader::new(buf);
    let png = r.bytes(MAX_PLAYER_ICON_BYTES)?.to_vec();
    r.finish_lenient();
    if !png.starts_with(&[0x89, b'P', b'N', b'G']) {
        return Err(ProtocolError::Malformed("player icon is not a PNG"));
    }
    Ok(png)
}

pub fn encode_player_artwork_request(max_edge_px: u16) -> Vec<u8> {
    max_edge_px.to_le_bytes().to_vec()
}

pub fn decode_player_artwork_request(buf: &[u8]) -> Result<u16, ProtocolError> {
    let mut r = Reader::new(buf);
    let v = r.u16()?;
    r.finish_lenient();
    Ok(v)
}

/// The picture and the id it belongs to; the track may have changed since it was asked for.
#[derive(Clone, PartialEq, Eq)]
pub struct PlayerArtwork {
    pub id: u32,
    pub jpeg: Vec<u8>,
}

impl fmt::Debug for PlayerArtwork {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlayerArtwork").field("len", &self.jpeg.len()).finish_non_exhaustive()
    }
}

impl PlayerArtwork {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut out = Vec::with_capacity(8 + self.jpeg.len());
        out.extend_from_slice(&self.id.to_le_bytes());
        put_bytes(&mut out, &self.jpeg, MAX_PLAYER_ARTWORK_BYTES)?;
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let v = Self { id: r.u32()?, jpeg: r.bytes(MAX_PLAYER_ARTWORK_BYTES)?.to_vec() };
        r.finish_lenient();
        if !v.jpeg.starts_with(&[0xFF, 0xD8]) {
            return Err(ProtocolError::Malformed("player artwork is not a JPEG"));
        }
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> PlayerState {
        PlayerState {
            available: true,
            package: "com.example.music".into(),
            is_advancing: true,
            position_ms: 17_963,
            duration_ms: 261_000,
            speed_milli: 1_000,
            can_seek: true,
            can_set_speed: true,
            rating_kind: RatingKind::Thumbs,
            rating: Rating::Up,
            volume: 7,
            volume_max: 15,
            artwork_id: 0xCAFE_F00D,
            buttons: vec![
                PlayerButton { id: "LIKE".into(), label: "Like".into(), icon: 0x7F08_0011 },
                PlayerButton { id: "REPEAT".into(), label: "Repeat Öff".into(), icon: 0 },
            ],
        }
    }

    fn command(action: PlayerAction) -> PlayerCommand {
        PlayerCommand { package: "com.example.music".into(), action }
    }

    /// `testdata/player.hex`: one `name hex` per line, the same file the Kotlin codec test reads.
    fn golden(name: &str) -> String {
        include_str!("../testdata/player.hex")
            .lines()
            .find_map(|l| l.split_once(' ').filter(|(n, _)| *n == name).map(|(_, h)| h.trim().to_owned()))
            .unwrap_or_else(|| panic!("no golden bytes named {name}"))
    }

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn golden_bytes_match_the_phone() {
        let state = sample().encode().unwrap();
        assert_eq!(hex(&state), golden("state"));
        assert_eq!(PlayerState::decode(&state).unwrap(), sample());
        for (name, action) in [
            ("seek", PlayerAction::Seek { position_ms: 95_000 }),
            ("button", PlayerAction::Button { id: "LIKE".into() }),
            ("rate", PlayerAction::Rate(Rating::Down)),
            ("speed", PlayerAction::Speed { milli: 1_250 }),
            ("volume", PlayerAction::Volume(9)),
        ] {
            let bytes = command(action.clone()).encode().unwrap();
            assert_eq!(hex(&bytes), golden(name), "{name}");
            assert_eq!(PlayerCommand::decode(&bytes).unwrap(), command(action));
        }
        let icon = encode_player_icon_request("com.example.music", 0x7F08_0011).unwrap();
        assert_eq!(hex(&icon), golden("icon_request"));
        assert_eq!(decode_player_icon_request(&icon).unwrap(), ("com.example.music".to_owned(), 0x7F08_0011));
        assert_eq!(hex(&encode_player_artwork_request(PLAYER_ARTWORK_EDGE)), golden("artwork_request"));
        let art = PlayerArtwork { id: 0xCAFE_F00D, jpeg: vec![0xFF, 0xD8, 0xFF, 0xD9] };
        assert_eq!(hex(&art.encode().unwrap()), golden("artwork"));
        assert_eq!(PlayerArtwork::decode(&art.encode().unwrap()).unwrap(), art);
    }

    #[test]
    fn push_round_trip() {
        use crate::device::TelemetryPush;
        let push = TelemetryPush::Player(sample()).to_push().unwrap();
        assert_eq!(push.topic, TOPIC_TELEMETRY_PLAYER);
        assert_eq!(TelemetryPush::from_push(&push).unwrap(), Some(TelemetryPush::Player(sample())));
    }

    #[test]
    fn nothing_playing_and_a_newer_phone() {
        let none = PlayerState { duration_ms: -1, ..PlayerState::default() };
        assert_eq!(PlayerState::decode(&none.encode().unwrap()).unwrap(), none);
        // Extra fields and flags this Mac does not know.
        let mut long = sample().encode().unwrap();
        long.extend_from_slice(&[1, 2, 3]);
        assert_eq!(PlayerState::decode(&long).unwrap(), sample());
    }

    #[test]
    fn malformed_records_are_rejected() {
        let bytes = sample().encode().unwrap();
        for cut in 0..bytes.len() {
            assert!(PlayerState::decode(&bytes[..cut]).is_err(), "cut at {cut}");
        }
        assert!(PlayerState { position_ms: -5, ..sample() }.encode().map(|b| PlayerState::decode(&b)).unwrap().is_err());
        let button = sample().buttons[0].clone();
        assert!(PlayerState { buttons: vec![button; MAX_PLAYER_BUTTONS + 1], ..sample() }.encode().is_err());
        assert!(command(PlayerAction::Seek { position_ms: -1 }).encode().is_err());
        assert!(PlayerCommand::decode(&[0, 0, 9]).is_err());
        assert!(encode_player_icon(&vec![0; MAX_PLAYER_ICON_BYTES + 1]).is_err());
        assert!(decode_player_icon(&encode_player_icon(b"GIF8").unwrap()).is_err());
        let big = PlayerArtwork { id: 1, jpeg: vec![0xFF; MAX_PLAYER_ARTWORK_BYTES + 1] };
        assert!(big.encode().is_err());
        assert!(PlayerArtwork::decode(&PlayerArtwork { id: 1, jpeg: b"nope".to_vec() }.encode().unwrap()).is_err());
    }

    /// Android passes on whatever an app says, and a live stream may say `Long.MAX_VALUE`.
    #[test]
    fn absurd_times_become_unknown() {
        let state = |position_ms, duration_ms| {
            PlayerState::decode(&PlayerState { position_ms, duration_ms, ..sample() }.encode().unwrap()).unwrap()
        };
        assert_eq!(state(5_000, i64::MAX).duration_ms, -1);
        assert_eq!(state(5_000, i64::MAX).position_ms, 5_000);
        assert_eq!(state(MAX_PLAYER_TIME_MS, MAX_PLAYER_TIME_MS).duration_ms, MAX_PLAYER_TIME_MS);
        // A live stream that counts from 1970, or worse: no time to show.
        for position_ms in [1_766_000_000_000, i64::MAX] {
            let s = state(position_ms, -1);
            assert_eq!((s.position_ms, s.is_advancing), (0, false));
        }
    }

    /// Titles are not in here, but labels and app names must not reach a log either.
    #[test]
    fn debug_output_is_redacted() {
        let text = format!("{:?} {:?} {:?}", sample(), sample().buttons[0], command(PlayerAction::Button { id: "LIKE".into() }));
        for secret in ["example", "LIKE", "Like", "Repeat"] {
            assert!(!text.contains(secret), "{secret}");
        }
    }
}

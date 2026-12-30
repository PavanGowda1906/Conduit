//! Clipboard, telemetry, media / call control and Find-My-Phone payloads (Slice 4).
//!
//! Little-endian; `str` = `u16` length + UTF-8; `blob` = `u32` length + bytes; `bool` = `u8` 0/1.
//!
//! ```text
//! BatteryState  level_pct u8 | is_charging bool | charge_source u8 | temp_tenths_c i16
//! MediaState    available bool | package str | title str | artist str | album str |
//!               is_playing bool | can_next bool | can_prev bool | has_artwork bool | [artwork blob]
//! CallState     supported bool | permission_granted bool | enabled bool | can_control bool |
//!               phase u8 | is_incoming bool | since_ms i64
//! Telemetry     BatteryState | MediaState | CallState | is_ringing_phone bool
//! PhoneTheme    available bool | [5 palettes × 13 tones × rgb u32]   (only when available)
//!               palettes: accent1, accent2, accent3, neutral1, neutral2 (Material You)
//!               tones:    0, 10, 50, 100, 200, 300, 400, 500, 600, 700, 800, 900, 1000
//!               rgb:      0x00RRGGBB (high byte must be 0)
//! MacTheme      name str (<= 128) | is_dark bool | [20 × rgb u32] in MAC_THEME_ROLE_NAMES order
//!
//! clip.set_text    text blob (<= 256 KiB)            clip.get_text  -> text blob
//! clip.set_image   mime str | bytes blob (<= 8 MiB)  clip.get_image -> mime str | bytes blob
//! telemetry.get    include_artwork bool              -> Telemetry
//! media.control    action u8 (0 play, 1 pause, 2 next, 3 prev)
//! call.control     action u8 (0 answer, 1 end)
//! ring.start       duration_ms u32 (clamped 1_000..=30_000)       ring.stop (empty)
//! theme.get        (empty)                           -> PhoneTheme   (404 on older phones)
//! theme.set        MacTheme                          (Mac palette for the companion UI; 404 on older phones)
//!
//! PUSH telemetry.battery BatteryState | telemetry.media MediaState (never artwork) |
//!      telemetry.call CallState | telemetry.ring is_ringing bool | telemetry.theme PhoneTheme
//! ```
//!
//! `403` with body `focus_required` from `clip.get_*` means Android refused a background
//! clipboard read. `Debug` output of media and clipboard types is redacted.

use crate::error::ProtocolError;
use crate::rpc::Push;
use crate::wire::{put_bytes, put_string, Reader};
use std::fmt;

pub const METHOD_CLIP_SET_TEXT: &str = "clip.set_text";
pub const METHOD_CLIP_GET_TEXT: &str = "clip.get_text";
pub const METHOD_CLIP_SET_IMAGE: &str = "clip.set_image";
pub const METHOD_CLIP_GET_IMAGE: &str = "clip.get_image";
pub const METHOD_TELEMETRY_GET: &str = "telemetry.get";
pub const METHOD_MEDIA_CONTROL: &str = "media.control";
pub const METHOD_CALL_CONTROL: &str = "call.control";
pub const METHOD_RING_START: &str = "ring.start";
pub const METHOD_RING_STOP: &str = "ring.stop";
pub const METHOD_THEME_GET: &str = "theme.get";
pub const METHOD_THEME_SET: &str = "theme.set";

pub const TOPIC_TELEMETRY_BATTERY: &str = "telemetry.battery";
pub const TOPIC_TELEMETRY_MEDIA: &str = "telemetry.media";
pub const TOPIC_TELEMETRY_CALL: &str = "telemetry.call";
pub const TOPIC_TELEMETRY_RING: &str = "telemetry.ring";
pub const TOPIC_TELEMETRY_THEME: &str = "telemetry.theme";

/// Material You tonal palettes in a [`PhoneTheme`] and tones per palette.
pub const PHONE_THEME_PALETTES: usize = 5;
pub const PHONE_THEME_TONES: usize = 13;

/// Body of a `403` answer when Android blocks a background clipboard read.
pub const FOCUS_REQUIRED_BODY: &str = "focus_required";

pub const MAX_CLIP_TEXT_BYTES: usize = 256 * 1024;
pub const MAX_CLIP_IMAGE_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_ARTWORK_BYTES: usize = 96 * 1024;
pub const MAX_MIME_LEN: usize = 64;
pub const MAX_MEDIA_PACKAGE_LEN: usize = 255;
pub const MAX_MEDIA_TEXT_LEN: usize = 1024;

pub const RING_MIN_MS: u32 = 1_000;
pub const RING_MAX_MS: u32 = 30_000;

pub const MIME_PNG: &str = "image/png";
pub const MIME_JPEG: &str = "image/jpeg";
pub const MIME_WEBP: &str = "image/webp";

/// Clamps a requested ring duration into `1_000..=30_000` ms.
pub fn clamp_ring_duration(ms: u32) -> u32 {
    ms.clamp(RING_MIN_MS, RING_MAX_MS)
}

/// MIME type implied by the leading magic bytes (PNG, JPEG or WebP), if any.
pub fn sniff_image_mime(bytes: &[u8]) -> Option<&'static str> {
    const PNG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if bytes.starts_with(&PNG) {
        Some(MIME_PNG)
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(MIME_JPEG)
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(MIME_WEBP)
    } else {
        None
    }
}

/// Checks the size cap, that `mime` is PNG / JPEG / WebP and that the magic bytes agree with it.
pub fn validate_image(mime: &str, bytes: &[u8]) -> Result<(), ProtocolError> {
    if bytes.is_empty() {
        return Err(ProtocolError::Malformed("empty image"));
    }
    if bytes.len() > MAX_CLIP_IMAGE_BYTES {
        return Err(ProtocolError::Malformed("image too large"));
    }
    match sniff_image_mime(bytes) {
        Some(sniffed) if sniffed == mime => Ok(()),
        Some(_) => Err(ProtocolError::Malformed("image mime does not match content")),
        None => Err(ProtocolError::Malformed("unsupported image format")),
    }
}

fn put_bool(out: &mut Vec<u8>, v: bool) {
    out.push(u8::from(v));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChargeSource {
    None,
    Ac,
    Usb,
    Wireless,
}

impl ChargeSource {
    pub fn code(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Ac => 1,
            Self::Usb => 2,
            Self::Wireless => 3,
        }
    }

    pub fn from_code(code: u8) -> Result<Self, ProtocolError> {
        match code {
            0 => Ok(Self::None),
            1 => Ok(Self::Ac),
            2 => Ok(Self::Usb),
            3 => Ok(Self::Wireless),
            _ => Err(ProtocolError::Malformed("unknown charge source")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatteryState {
    pub level_pct: u8,
    pub is_charging: bool,
    pub charge_source: ChargeSource,
    pub temp_tenths_c: i16,
}

impl BatteryState {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(5);
        self.encode_into(&mut out);
        out
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let v = Self::decode_from(&mut r)?;
        r.finish_lenient();
        Ok(v)
    }

    fn encode_into(&self, out: &mut Vec<u8>) {
        out.push(self.level_pct);
        put_bool(out, self.is_charging);
        out.push(self.charge_source.code());
        out.extend_from_slice(&self.temp_tenths_c.to_le_bytes());
    }

    fn decode_from(r: &mut Reader<'_>) -> Result<Self, ProtocolError> {
        let level_pct = r.u8()?;
        if level_pct > 100 {
            return Err(ProtocolError::Malformed("battery level above 100"));
        }
        Ok(Self {
            level_pct,
            is_charging: r.bool()?,
            charge_source: ChargeSource::from_code(r.u8()?)?,
            temp_tenths_c: r.i16()?,
        })
    }
}

#[derive(Clone, PartialEq, Eq, Default)]
pub struct MediaState {
    pub available: bool,
    pub package: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub is_playing: bool,
    pub can_next: bool,
    pub can_prev: bool,
    /// Present only in `telemetry.get` answers that asked for it (<= 96 KiB JPEG).
    pub artwork_jpeg: Option<Vec<u8>>,
}

impl fmt::Debug for MediaState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MediaState")
            .field("available", &self.available)
            .field("is_playing", &self.is_playing)
            .field("has_artwork", &self.artwork_jpeg.is_some())
            .finish_non_exhaustive()
    }
}

impl MediaState {
    /// Identity of the current track, used to decide when artwork must be fetched again.
    pub fn track_key(&self) -> (&str, &str, &str, &str) {
        (&self.package, &self.title, &self.artist, &self.album)
    }

    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut out = Vec::with_capacity(64 + self.title.len());
        self.encode_into(&mut out)?;
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let v = Self::decode_from(&mut r)?;
        r.finish_lenient();
        Ok(v)
    }

    fn encode_into(&self, out: &mut Vec<u8>) -> Result<(), ProtocolError> {
        put_bool(out, self.available);
        put_string(out, &self.package, MAX_MEDIA_PACKAGE_LEN)?;
        put_string(out, &self.title, MAX_MEDIA_TEXT_LEN)?;
        put_string(out, &self.artist, MAX_MEDIA_TEXT_LEN)?;
        put_string(out, &self.album, MAX_MEDIA_TEXT_LEN)?;
        put_bool(out, self.is_playing);
        put_bool(out, self.can_next);
        put_bool(out, self.can_prev);
        match &self.artwork_jpeg {
            Some(a) => {
                put_bool(out, true);
                put_bytes(out, a, MAX_ARTWORK_BYTES)?;
            }
            None => put_bool(out, false),
        }
        Ok(())
    }

    fn decode_from(r: &mut Reader<'_>) -> Result<Self, ProtocolError> {
        let available = r.bool()?;
        let package = r.string(MAX_MEDIA_PACKAGE_LEN)?;
        let title = r.string(MAX_MEDIA_TEXT_LEN)?;
        let artist = r.string(MAX_MEDIA_TEXT_LEN)?;
        let album = r.string(MAX_MEDIA_TEXT_LEN)?;
        let is_playing = r.bool()?;
        let can_next = r.bool()?;
        let can_prev = r.bool()?;
        let artwork_jpeg = if r.bool()? { Some(r.bytes(MAX_ARTWORK_BYTES)?.to_vec()) } else { None };
        Ok(Self { available, package, title, artist, album, is_playing, can_next, can_prev, artwork_jpeg })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallPhase {
    Idle,
    Ringing,
    OffHook,
}

impl CallPhase {
    pub fn code(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::Ringing => 1,
            Self::OffHook => 2,
        }
    }

    pub fn from_code(code: u8) -> Result<Self, ProtocolError> {
        match code {
            0 => Ok(Self::Idle),
            1 => Ok(Self::Ringing),
            2 => Ok(Self::OffHook),
            _ => Err(ProtocolError::Malformed("unknown call phase")),
        }
    }
}

/// Coarse call state only: never a number, contact, audio or history. Who is calling comes as an alert.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallState {
    pub supported: bool,
    pub permission_granted: bool,
    pub enabled: bool,
    pub can_control: bool,
    pub phase: CallPhase,
    pub is_incoming: bool,
    pub since_ms: i64,
}

impl CallState {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(13);
        self.encode_into(&mut out);
        out
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let v = Self::decode_from(&mut r)?;
        r.finish_lenient();
        Ok(v)
    }

    fn encode_into(&self, out: &mut Vec<u8>) {
        put_bool(out, self.supported);
        put_bool(out, self.permission_granted);
        put_bool(out, self.enabled);
        put_bool(out, self.can_control);
        out.push(self.phase.code());
        put_bool(out, self.is_incoming);
        out.extend_from_slice(&self.since_ms.to_le_bytes());
    }

    fn decode_from(r: &mut Reader<'_>) -> Result<Self, ProtocolError> {
        Ok(Self {
            supported: r.bool()?,
            permission_granted: r.bool()?,
            enabled: r.bool()?,
            can_control: r.bool()?,
            phase: CallPhase::from_code(r.u8()?)?,
            is_incoming: r.bool()?,
            since_ms: r.i64()?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelemetrySnapshot {
    pub battery: BatteryState,
    pub media: MediaState,
    pub call: CallState,
    pub is_ringing_phone: bool,
}

impl TelemetrySnapshot {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut out = Vec::with_capacity(96 + self.media.title.len());
        self.battery.encode_into(&mut out);
        self.media.encode_into(&mut out)?;
        self.call.encode_into(&mut out);
        put_bool(&mut out, self.is_ringing_phone);
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let v = Self {
            battery: BatteryState::decode_from(&mut r)?,
            media: MediaState::decode_from(&mut r)?,
            call: CallState::decode_from(&mut r)?,
            is_ringing_phone: r.bool()?,
        };
        r.finish_lenient();
        Ok(v)
    }
}

/// Color roles carried by [`MacTheme`], in wire order.
pub const MAC_THEME_ROLE_NAMES: [&str; 20] = [
    "surface",
    "surfaceContainerLowest",
    "surfaceContainerLow",
    "surfaceContainer",
    "surfaceContainerHigh",
    "surfaceContainerHighest",
    "primary",
    "onPrimary",
    "primaryContainer",
    "onPrimaryContainer",
    "secondaryContainer",
    "onSecondaryContainer",
    "onSurface",
    "onSurfaceVariant",
    "outline",
    "outlineVariant",
    "error",
    "errorContainer",
    "onErrorContainer",
    "seed",
];
pub const MAX_MAC_THEME_NAME_LEN: usize = 128;

/// The Mac's active palette, sent so the phone companion UI can match it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacTheme {
    pub name: String,
    pub is_dark: bool,
    /// `0x00RRGGBB` per role in [`MAC_THEME_ROLE_NAMES`] order.
    pub colors: Vec<u32>,
}

impl MacTheme {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        if self.colors.len() != MAC_THEME_ROLE_NAMES.len() {
            return Err(ProtocolError::Malformed("mac theme must have 20 colors"));
        }
        let mut out = Vec::with_capacity(4 + self.name.len() + self.colors.len() * 4);
        put_string(&mut out, &self.name, MAX_MAC_THEME_NAME_LEN)?;
        put_bool(&mut out, self.is_dark);
        for &rgb in &self.colors {
            if rgb > 0x00FF_FFFF {
                return Err(ProtocolError::Malformed("mac theme color out of range"));
            }
            out.extend_from_slice(&rgb.to_le_bytes());
        }
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let name = r.string(MAX_MAC_THEME_NAME_LEN)?;
        let is_dark = r.bool()?;
        let colors = (0..MAC_THEME_ROLE_NAMES.len())
            .map(|_| {
                let rgb = r.u32()?;
                if rgb > 0x00FF_FFFF {
                    return Err(ProtocolError::Malformed("mac theme color out of range"));
                }
                Ok(rgb)
            })
            .collect::<Result<Vec<_>, _>>()?;
        r.finish_lenient();
        Ok(Self { name, is_dark, colors })
    }
}

/// The phone's Material You system palette (Android 12+). `available == false` on older
/// Android versions; the tone arrays are then empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneTheme {
    pub available: bool,
    /// `0x00RRGGBB`, tones 0, 10, 50, 100, 200 … 900, 1000.
    pub accent1: Vec<u32>,
    pub accent2: Vec<u32>,
    pub accent3: Vec<u32>,
    pub neutral1: Vec<u32>,
    pub neutral2: Vec<u32>,
}

impl PhoneTheme {
    pub fn unavailable() -> Self {
        Self {
            available: false,
            accent1: Vec::new(),
            accent2: Vec::new(),
            accent3: Vec::new(),
            neutral1: Vec::new(),
            neutral2: Vec::new(),
        }
    }

    fn palettes(&self) -> [&Vec<u32>; PHONE_THEME_PALETTES] {
        [&self.accent1, &self.accent2, &self.accent3, &self.neutral1, &self.neutral2]
    }

    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut out = Vec::with_capacity(1 + PHONE_THEME_PALETTES * PHONE_THEME_TONES * 4);
        put_bool(&mut out, self.available);
        if self.available {
            for palette in self.palettes() {
                if palette.len() != PHONE_THEME_TONES {
                    return Err(ProtocolError::Malformed("phone theme palette must have 13 tones"));
                }
                for &rgb in palette {
                    if rgb > 0x00FF_FFFF {
                        return Err(ProtocolError::Malformed("phone theme color out of range"));
                    }
                    out.extend_from_slice(&rgb.to_le_bytes());
                }
            }
        } else if self.palettes().iter().any(|p| !p.is_empty()) {
            return Err(ProtocolError::Malformed("unavailable phone theme carries tones"));
        }
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let mut theme = Self::unavailable();
        if r.bool()? {
            theme.available = true;
            let read = |r: &mut Reader<'_>| -> Result<Vec<u32>, ProtocolError> {
                (0..PHONE_THEME_TONES)
                    .map(|_| {
                        let rgb = r.u32()?;
                        if rgb > 0x00FF_FFFF {
                            return Err(ProtocolError::Malformed("phone theme color out of range"));
                        }
                        Ok(rgb)
                    })
                    .collect()
            };
            theme.accent1 = read(&mut r)?;
            theme.accent2 = read(&mut r)?;
            theme.accent3 = read(&mut r)?;
            theme.neutral1 = read(&mut r)?;
            theme.neutral2 = read(&mut r)?;
        }
        r.finish_lenient();
        Ok(theme)
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ClipImage {
    pub mime: String,
    pub bytes: Vec<u8>,
}

impl fmt::Debug for ClipImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClipImage").field("mime", &self.mime).field("len", &self.bytes.len()).finish()
    }
}

/// `clip.set_text` request body / `clip.get_text` response body.
pub fn encode_clip_text(text: &str) -> Result<Vec<u8>, ProtocolError> {
    let mut out = Vec::with_capacity(4 + text.len());
    put_bytes(&mut out, text.as_bytes(), MAX_CLIP_TEXT_BYTES)?;
    Ok(out)
}

pub fn decode_clip_text(buf: &[u8]) -> Result<String, ProtocolError> {
    let mut r = Reader::new(buf);
    let bytes = r.bytes(MAX_CLIP_TEXT_BYTES)?;
    let text = String::from_utf8(bytes.to_vec()).map_err(|_| ProtocolError::Malformed("invalid utf-8"))?;
    r.finish_lenient();
    Ok(text)
}

impl ClipImage {
    /// Validates (size cap + magic bytes) before encoding.
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        validate_image(&self.mime, &self.bytes)?;
        let mut out = Vec::with_capacity(2 + self.mime.len() + 4 + self.bytes.len());
        put_string(&mut out, &self.mime, MAX_MIME_LEN)?;
        put_bytes(&mut out, &self.bytes, MAX_CLIP_IMAGE_BYTES)?;
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let mime = r.string(MAX_MIME_LEN)?;
        let bytes = r.bytes(MAX_CLIP_IMAGE_BYTES)?.to_vec();
        r.finish_lenient();
        validate_image(&mime, &bytes)?;
        Ok(Self { mime, bytes })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaAction {
    Play,
    Pause,
    Next,
    Prev,
}

impl MediaAction {
    pub fn code(self) -> u8 {
        match self {
            Self::Play => 0,
            Self::Pause => 1,
            Self::Next => 2,
            Self::Prev => 3,
        }
    }

    pub fn from_code(code: u8) -> Result<Self, ProtocolError> {
        match code {
            0 => Ok(Self::Play),
            1 => Ok(Self::Pause),
            2 => Ok(Self::Next),
            3 => Ok(Self::Prev),
            _ => Err(ProtocolError::Malformed("unknown media action")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallAction {
    Answer,
    End,
}

impl CallAction {
    pub fn code(self) -> u8 {
        match self {
            Self::Answer => 0,
            Self::End => 1,
        }
    }

    pub fn from_code(code: u8) -> Result<Self, ProtocolError> {
        match code {
            0 => Ok(Self::Answer),
            1 => Ok(Self::End),
            _ => Err(ProtocolError::Malformed("unknown call action")),
        }
    }
}

pub fn encode_bool_body(v: bool) -> Vec<u8> {
    vec![u8::from(v)]
}

pub fn decode_bool_body(buf: &[u8]) -> Result<bool, ProtocolError> {
    let mut r = Reader::new(buf);
    let v = r.bool()?;
    r.finish_lenient();
    Ok(v)
}

pub fn encode_action_body(code: u8) -> Vec<u8> {
    vec![code]
}

pub fn decode_action_body(buf: &[u8]) -> Result<u8, ProtocolError> {
    let mut r = Reader::new(buf);
    let v = r.u8()?;
    r.finish_lenient();
    Ok(v)
}

/// `ring.start` request body; the duration is clamped here and again by the phone.
pub fn encode_ring_start(duration_ms: u32) -> Vec<u8> {
    clamp_ring_duration(duration_ms).to_le_bytes().to_vec()
}

pub fn decode_ring_start(buf: &[u8]) -> Result<u32, ProtocolError> {
    let mut r = Reader::new(buf);
    let v = r.u32()?;
    r.finish_lenient();
    Ok(clamp_ring_duration(v))
}

/// A decoded `telemetry.*` push.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TelemetryPush {
    Battery(BatteryState),
    Media(MediaState),
    Call(CallState),
    Ring { is_ringing: bool },
    Theme(PhoneTheme),
    /// Only from a phone with `CAP_PLAYER`, right after `Media`.
    Player(crate::player::PlayerState),
    /// While a call is up. Never from a phone that doesn't know `call.controls`.
    CallControls(crate::calls::CallControls),
}

impl TelemetryPush {
    pub fn to_push(&self) -> Result<Push, ProtocolError> {
        let (topic, body) = match self {
            Self::Battery(b) => (TOPIC_TELEMETRY_BATTERY, b.encode()),
            Self::Media(m) => {
                // Pushes never carry artwork; the Mac asks for it on track change.
                let bare = MediaState { artwork_jpeg: None, ..m.clone() };
                (TOPIC_TELEMETRY_MEDIA, bare.encode()?)
            }
            Self::Call(c) => (TOPIC_TELEMETRY_CALL, c.encode()),
            Self::Ring { is_ringing } => (TOPIC_TELEMETRY_RING, encode_bool_body(*is_ringing)),
            Self::Theme(t) => (TOPIC_TELEMETRY_THEME, t.encode()?),
            Self::Player(s) => (crate::player::TOPIC_TELEMETRY_PLAYER, s.encode()?),
            Self::CallControls(c) => (crate::calls::TOPIC_TELEMETRY_CALL_CONTROLS, c.encode()),
        };
        Ok(Push { topic: topic.to_owned(), body })
    }

    /// `Ok(None)` for topics that are not telemetry pushes.
    pub fn from_push(p: &Push) -> Result<Option<Self>, ProtocolError> {
        Ok(Some(match p.topic.as_str() {
            TOPIC_TELEMETRY_BATTERY => Self::Battery(BatteryState::decode(&p.body)?),
            TOPIC_TELEMETRY_MEDIA => {
                let m = MediaState::decode(&p.body)?;
                if m.artwork_jpeg.is_some() {
                    return Err(ProtocolError::Malformed("artwork in media push"));
                }
                Self::Media(m)
            }
            TOPIC_TELEMETRY_CALL => Self::Call(CallState::decode(&p.body)?),
            TOPIC_TELEMETRY_RING => Self::Ring { is_ringing: decode_bool_body(&p.body)? },
            TOPIC_TELEMETRY_THEME => Self::Theme(PhoneTheme::decode(&p.body)?),
            crate::player::TOPIC_TELEMETRY_PLAYER => Self::Player(crate::player::PlayerState::decode(&p.body)?),
            crate::calls::TOPIC_TELEMETRY_CALL_CONTROLS => Self::CallControls(crate::calls::CallControls::decode(&p.body)?),
            _ => return Ok(None),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    pub(crate) fn sample() -> TelemetrySnapshot {
        TelemetrySnapshot {
            battery: BatteryState {
                level_pct: 87,
                is_charging: true,
                charge_source: ChargeSource::Wireless,
                temp_tenths_c: -25,
            },
            media: MediaState {
                available: true,
                package: "com.spotify.music".into(),
                title: "Blue in Green".into(),
                artist: "Miles Davis".into(),
                album: "Kind of Blue".into(),
                is_playing: true,
                can_next: true,
                can_prev: false,
                artwork_jpeg: Some(vec![0xFF, 0xD8, 0xFF, 0xD9]),
            },
            call: CallState {
                supported: true,
                permission_granted: true,
                enabled: true,
                can_control: true,
                phase: CallPhase::Ringing,
                is_incoming: true,
                since_ms: 1_700_000_000_123,
            },
            is_ringing_phone: true,
        }
    }

    #[test]
    fn telemetry_snapshot_golden_bytes() {
        let bytes = sample().encode().unwrap();
        let golden = include_str!("../testdata/telemetry_snapshot.hex").trim();
        assert_eq!(hex(&bytes), golden);
        assert_eq!(TelemetrySnapshot::decode(&bytes).unwrap(), sample());
    }

    #[test]
    fn battery_and_call_roundtrip() {
        let b = sample().battery;
        assert_eq!(b.encode(), [87, 1, 3, 0xE7, 0xFF]);
        assert_eq!(BatteryState::decode(&b.encode()).unwrap(), b);
        let c = sample().call;
        assert_eq!(CallState::decode(&c.encode()).unwrap(), c);
        assert!(BatteryState::decode(&[101, 0, 0, 0, 0]).is_err());
        assert!(BatteryState::decode(&[50, 2, 0, 0, 0]).is_err());
        assert!(BatteryState::decode(&[50, 0, 9, 0, 0]).is_err());
        assert!(CallState::decode(&[0, 0, 0, 0, 7, 0, 0, 0, 0, 0, 0, 0, 0]).is_err());
    }

    #[test]
    fn artwork_cap_enforced() {
        let mut m = sample().media;
        m.artwork_jpeg = Some(vec![0; MAX_ARTWORK_BYTES + 1]);
        assert!(m.encode().is_err());
        m.artwork_jpeg = Some(vec![0; MAX_ARTWORK_BYTES]);
        assert_eq!(MediaState::decode(&m.encode().unwrap()).unwrap(), m);
    }

    #[test]
    fn truncated_rejected_and_tail_ignored() {
        let bytes = sample().encode().unwrap();
        assert!(TelemetrySnapshot::decode(&bytes[..bytes.len() - 1]).is_err());
        let mut long = bytes;
        long.push(0xAA);
        assert_eq!(TelemetrySnapshot::decode(&long).unwrap(), sample());
    }

    #[test]
    fn push_roundtrip_strips_artwork() {
        let m = sample().media;
        let push = TelemetryPush::Media(m.clone()).to_push().unwrap();
        let back = TelemetryPush::from_push(&push).unwrap().unwrap();
        assert_eq!(back, TelemetryPush::Media(MediaState { artwork_jpeg: None, ..m }));
        for ev in [
            TelemetryPush::Battery(sample().battery),
            TelemetryPush::Call(sample().call),
            TelemetryPush::Ring { is_ringing: true },
        ] {
            assert_eq!(TelemetryPush::from_push(&ev.to_push().unwrap()).unwrap().unwrap(), ev);
        }
        let other = Push { topic: "notif.removed".into(), body: vec![] };
        assert_eq!(TelemetryPush::from_push(&other).unwrap(), None);
        let with_art = Push { topic: TOPIC_TELEMETRY_MEDIA.into(), body: sample().media.encode().unwrap() };
        assert!(TelemetryPush::from_push(&with_art).is_err());
    }

    pub(crate) fn sample_theme() -> PhoneTheme {
        let tones = |base: u32| -> Vec<u32> { (0..PHONE_THEME_TONES as u32).map(|i| base + i * 0x0101_01).collect() };
        PhoneTheme {
            available: true,
            accent1: tones(0x001A_2B3C),
            accent2: tones(0x0020_3040),
            accent3: tones(0x0030_2010),
            neutral1: tones(0x0010_1010),
            neutral2: tones(0x0011_1213),
        }
    }

    #[test]
    fn phone_theme_golden_bytes() {
        let bytes = sample_theme().encode().unwrap();
        assert_eq!(bytes.len(), 1 + PHONE_THEME_PALETTES * PHONE_THEME_TONES * 4);
        let golden = include_str!("../testdata/phone_theme.hex").trim();
        assert_eq!(hex(&bytes), golden);
        assert_eq!(PhoneTheme::decode(&bytes).unwrap(), sample_theme());
    }

    pub(crate) fn sample_mac_theme() -> MacTheme {
        MacTheme {
            name: "Catppuccin Mocha".into(),
            is_dark: true,
            colors: (0..20u32).map(|i| 0x0010_2030 + i * 0x0001_0101).collect(),
        }
    }

    #[test]
    fn mac_theme_golden_bytes_and_validation() {
        let bytes = sample_mac_theme().encode().unwrap();
        let golden = include_str!("../testdata/mac_theme.hex").trim();
        assert_eq!(hex(&bytes), golden);
        assert_eq!(MacTheme::decode(&bytes).unwrap(), sample_mac_theme());

        assert!(MacTheme::decode(&bytes[..bytes.len() - 1]).is_err(), "truncated");
        let mut trailing = bytes.clone();
        trailing.push(0xAA);
        assert_eq!(MacTheme::decode(&trailing).unwrap(), sample_mac_theme(), "tail ignored");
        let mut short = sample_mac_theme();
        short.colors.pop();
        assert!(short.encode().is_err());
        let mut alpha = sample_mac_theme();
        alpha.colors[3] = 0x0100_0000;
        assert!(alpha.encode().is_err());
        let long = MacTheme { name: "x".repeat(MAX_MAC_THEME_NAME_LEN + 1), ..sample_mac_theme() };
        assert!(long.encode().is_err());
    }

    #[test]
    fn phone_theme_validation() {
        let off = PhoneTheme::unavailable();
        assert_eq!(off.encode().unwrap(), [0]);
        assert_eq!(PhoneTheme::decode(&[0]).unwrap(), off);
        assert_eq!(PhoneTheme::decode(&[0, 0xAA]).unwrap(), off, "tail ignored");
        assert!(PhoneTheme::decode(&[2]).is_err(), "strict bool");

        let bytes = sample_theme().encode().unwrap();
        assert!(PhoneTheme::decode(&bytes[..bytes.len() - 1]).is_err(), "truncated");
        let mut high = bytes.clone();
        high[4] = 0x01; // alpha byte of the first color
        assert!(PhoneTheme::decode(&high).is_err());

        let mut short = sample_theme();
        short.neutral2.pop();
        assert!(short.encode().is_err());
        let mut alpha = sample_theme();
        alpha.accent1[0] = 0xFF00_0000;
        assert!(alpha.encode().is_err());
        let mut stray = PhoneTheme::unavailable();
        stray.accent1.push(1);
        assert!(stray.encode().is_err());

        let push = TelemetryPush::Theme(sample_theme()).to_push().unwrap();
        assert_eq!(push.topic, TOPIC_TELEMETRY_THEME);
        assert_eq!(TelemetryPush::from_push(&push).unwrap().unwrap(), TelemetryPush::Theme(sample_theme()));
    }

    #[test]
    fn image_magic_and_size_validation() {
        let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0];
        let jpeg = [0xFF, 0xD8, 0xFF, 0xE0, 0, 0];
        let mut webp = b"RIFF\0\0\0\0WEBPVP8 ".to_vec();
        webp.extend_from_slice(&[0; 4]);
        assert_eq!(sniff_image_mime(&png), Some(MIME_PNG));
        assert_eq!(sniff_image_mime(&jpeg), Some(MIME_JPEG));
        assert_eq!(sniff_image_mime(&webp), Some(MIME_WEBP));
        assert_eq!(sniff_image_mime(b"GIF89a....."), None);
        assert_eq!(sniff_image_mime(b"RIFF\0\0\0\0WAVEfmt "), None);
        assert!(validate_image(MIME_PNG, &png).is_ok());
        assert!(validate_image(MIME_JPEG, &png).is_err(), "declared mime must match content");
        assert!(validate_image("image/gif", &png).is_err());
        assert!(validate_image(MIME_PNG, &[]).is_err());
        let mut big = png.to_vec();
        big.resize(MAX_CLIP_IMAGE_BYTES, 0);
        assert!(validate_image(MIME_PNG, &big).is_ok());
        big.push(0);
        assert!(validate_image(MIME_PNG, &big).is_err());
        let img = ClipImage { mime: MIME_JPEG.into(), bytes: jpeg.to_vec() };
        assert_eq!(ClipImage::decode(&img.encode().unwrap()).unwrap(), img);
        let mut bad = img.encode().unwrap();
        let n = bad.len();
        bad[n - 6] = 0x00; // corrupt the magic
        assert!(ClipImage::decode(&bad).is_err());
    }

    #[test]
    fn clip_text_limits() {
        let max = "a".repeat(MAX_CLIP_TEXT_BYTES);
        assert_eq!(decode_clip_text(&encode_clip_text(&max).unwrap()).unwrap(), max);
        assert!(encode_clip_text(&format!("{max}a")).is_err());
        assert_eq!(decode_clip_text(&encode_clip_text("héllo ✓").unwrap()).unwrap(), "héllo ✓");
        assert!(decode_clip_text(&[2, 0, 0, 0, 0xFF, 0xFE]).is_err());
        assert_eq!(decode_clip_text(&[1, 0, 0, 0, b'a', 0xAA]).unwrap(), "a", "R-16: tail ignored");
    }

    #[test]
    fn ring_and_action_bodies() {
        assert_eq!(clamp_ring_duration(0), 1_000);
        assert_eq!(clamp_ring_duration(5_000), 5_000);
        assert_eq!(clamp_ring_duration(u32::MAX), 30_000);
        assert_eq!(decode_ring_start(&encode_ring_start(999_999)).unwrap(), 30_000);
        assert_eq!(encode_ring_start(2_000), [0xD0, 0x07, 0, 0]);
        assert_eq!(decode_action_body(&[2]).unwrap(), 2);
        assert!(decode_action_body(&[]).is_err());
        assert!(MediaAction::from_code(4).is_err());
        assert_eq!(MediaAction::from_code(3).unwrap(), MediaAction::Prev);
        assert_eq!(CallAction::from_code(1).unwrap(), CallAction::End);
        assert!(CallAction::from_code(2).is_err());
    }
}

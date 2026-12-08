//! Wireless camera and screen-mirror media (Slice 7.6).
//!
//! Video travels phone -> Mac as [`FrameKind::Media`](crate::FrameKind::Media) frames inside the
//! same Protocol v3 session as every RPC, so each access unit is sealed with the session's
//! ChaCha20-Poly1305 key. There is no second socket. All integers are little-endian.
//!
//! ```text
//! MEDIA frame payload   stream_id u32 | flags u8 | pts_us u64 | width u16 | height u16 |
//!                       rotation u16 | Annex-B H.264 access unit (rest of payload)
//!     flags bit0 CONFIG (SPS/PPS), bit1 KEY (IDR), bit2 END_OF_STREAM; other bits must be 0
//!
//! media.camera_start      CameraConfig  -> StartReply
//! media.camera_update     CameraUpdate  -> (empty)
//! media.camera_stop       (empty)       -> (empty)
//! media.mirror_start      MirrorConfig  -> StartReply
//! media.mirror_stop       (empty)       -> (empty)
//! media.input             InputEvent    -> (empty)   503 when phone accessibility input is off
//! media.request_keyframe  stream_id u32 -> (empty)
//! PUSH media.state        StreamState
//!
//! CameraConfig  lens u8 | max_edge u16 | fps u8 | bitrate_bps u32 | zoom_x100 u16 | torch bool |
//!               rotation_lock u16 (0xFFFF = follow phone gravity)
//! CameraUpdate  lens u8 | zoom_x100 u16 | torch bool | bitrate_bps u32 | rotation_lock u16
//! MirrorConfig  max_edge u16 | fps u8 | bitrate_bps u32
//! StartReply    stream_id u32 | phase u8
//! InputEvent    kind u8 | x0 u16 | y0 u16 | x1 u16 | y1 u16 | duration_ms u16
//!               (coordinates normalized to 0..=65535 across the phone screen)
//! StreamState   stream_id u32 | kind u8 | phase u8 | reason u8 | input_available bool |
//!               torch_available bool | max_zoom_x100 u16 | lens u8
//! ```
//!
//! Video bytes are private: `Debug` never prints them.

use crate::error::ProtocolError;
use crate::rpc::Push;
use crate::wire::Reader;
use std::fmt;

pub const METHOD_MEDIA_CAMERA_START: &str = "media.camera_start";
pub const METHOD_MEDIA_CAMERA_UPDATE: &str = "media.camera_update";
pub const METHOD_MEDIA_CAMERA_STOP: &str = "media.camera_stop";
pub const METHOD_MEDIA_MIRROR_START: &str = "media.mirror_start";
pub const METHOD_MEDIA_MIRROR_STOP: &str = "media.mirror_stop";
pub const METHOD_MEDIA_INPUT: &str = "media.input";
pub const METHOD_MEDIA_REQUEST_KEYFRAME: &str = "media.request_keyframe";
pub const TOPIC_MEDIA_STATE: &str = "media.state";

pub const MEDIA_HEADER_LEN: usize = 19;
/// Largest single H.264 access unit (a 1440p IDR at a generous bitrate is well below this).
pub const MAX_MEDIA_AU_BYTES: usize = 4 * 1024 * 1024;

pub const MEDIA_FLAG_CONFIG: u8 = 0b001;
pub const MEDIA_FLAG_KEY: u8 = 0b010;
pub const MEDIA_FLAG_EOS: u8 = 0b100;
const MEDIA_FLAGS_KNOWN: u8 = MEDIA_FLAG_CONFIG | MEDIA_FLAG_KEY | MEDIA_FLAG_EOS;

pub const ROTATION_FOLLOW_GRAVITY: u16 = 0xFFFF;
pub const MIN_MAX_EDGE: u16 = 320;
pub const MAX_MAX_EDGE: u16 = 2560;
pub const MAX_FPS: u8 = 60;
pub const MIN_BITRATE_BPS: u32 = 250_000;
pub const MAX_BITRATE_BPS: u32 = 20_000_000;
pub const MIN_ZOOM_X100: u16 = 100;
pub const MAX_ZOOM_X100: u16 = 10_000;
pub const MAX_GESTURE_MS: u16 = 10_000;

fn valid_rotation(r: u16) -> bool {
    matches!(r, 0 | 90 | 180 | 270)
}

/// True when `data` begins with an Annex-B start code (`00 00 01` or `00 00 00 01`).
pub fn starts_with_annexb(data: &[u8]) -> bool {
    data.starts_with(&[0, 0, 1]) || data.starts_with(&[0, 0, 0, 1])
}

/// One H.264 access unit (or end-of-stream marker) from the phone encoder.
#[derive(Clone, PartialEq, Eq)]
pub struct MediaChunk {
    pub stream_id: u32,
    pub flags: u8,
    pub pts_us: u64,
    pub width: u16,
    pub height: u16,
    /// Clockwise degrees the Mac rotates the decoded picture to show it upright.
    pub rotation: u16,
    pub data: Vec<u8>,
}

impl fmt::Debug for MediaChunk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MediaChunk")
            .field("stream_id", &self.stream_id)
            .field("flags", &self.flags)
            .field("pts_us", &self.pts_us)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("rotation", &self.rotation)
            .field("len", &self.data.len())
            .finish()
    }
}

impl MediaChunk {
    pub fn is_config(&self) -> bool {
        self.flags & MEDIA_FLAG_CONFIG != 0
    }

    pub fn is_key(&self) -> bool {
        self.flags & MEDIA_FLAG_KEY != 0
    }

    pub fn is_eos(&self) -> bool {
        self.flags & MEDIA_FLAG_EOS != 0
    }

    fn validate(&self) -> Result<(), ProtocolError> {
        if self.stream_id == 0 {
            return Err(ProtocolError::Malformed("empty media stream id"));
        }
        if self.flags & !MEDIA_FLAGS_KNOWN != 0 {
            return Err(ProtocolError::Malformed("unknown media flags"));
        }
        if !valid_rotation(self.rotation) {
            return Err(ProtocolError::Malformed("invalid media rotation"));
        }
        if self.data.len() > MAX_MEDIA_AU_BYTES {
            return Err(ProtocolError::PayloadTooLarge(self.data.len()));
        }
        if self.is_eos() {
            return Ok(());
        }
        if self.width == 0 || self.height == 0 {
            return Err(ProtocolError::Malformed("invalid media dimensions"));
        }
        if !starts_with_annexb(&self.data) {
            return Err(ProtocolError::Malformed("media data is not Annex-B"));
        }
        Ok(())
    }

    /// Writes the 19-byte media header (used by encoders that send header and data as parts).
    pub fn header_bytes(&self) -> [u8; MEDIA_HEADER_LEN] {
        let mut h = [0u8; MEDIA_HEADER_LEN];
        h[0..4].copy_from_slice(&self.stream_id.to_le_bytes());
        h[4] = self.flags;
        h[5..13].copy_from_slice(&self.pts_us.to_le_bytes());
        h[13..15].copy_from_slice(&self.width.to_le_bytes());
        h[15..17].copy_from_slice(&self.height.to_le_bytes());
        h[17..19].copy_from_slice(&self.rotation.to_le_bytes());
        h
    }

    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        self.validate()?;
        let mut out = Vec::with_capacity(MEDIA_HEADER_LEN + self.data.len());
        out.extend_from_slice(&self.header_bytes());
        out.extend_from_slice(&self.data);
        Ok(out)
    }

    /// Decodes a media frame payload in place: the header is parsed and removed, and the
    /// remaining bytes become [`MediaChunk::data`] without a second allocation.
    pub fn decode_owned(mut payload: Vec<u8>) -> Result<Self, ProtocolError> {
        if payload.len() < MEDIA_HEADER_LEN {
            return Err(ProtocolError::Truncated);
        }
        let mut r = Reader::new(&payload[..MEDIA_HEADER_LEN]);
        let stream_id = r.u32()?;
        let flags = r.u8()?;
        let pts_us = r.u64()?;
        let width = r.u16()?;
        let height = r.u16()?;
        let rotation = r.u16()?;
        r.finish_lenient();
        payload.drain(..MEDIA_HEADER_LEN);
        let chunk = Self { stream_id, flags, pts_us, width, height, rotation, data: payload };
        chunk.validate()?;
        Ok(chunk)
    }

    pub fn decode(payload: &[u8]) -> Result<Self, ProtocolError> {
        Self::decode_owned(payload.to_vec())
    }
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaKind {
    Camera = 1,
    Mirror = 2,
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaPhase {
    /// Opening the camera / encoder.
    Starting = 1,
    /// Waiting for the user to tap the consent prompt on the phone.
    AwaitingConsent = 2,
    Streaming = 3,
    Stopped = 4,
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaStopReason {
    None = 0,
    StoppedByMac = 1,
    /// The user tapped the status-bar stop chip, locked the phone, or the projection ended.
    StoppedOnPhone = 2,
    ConsentDenied = 3,
    PermissionMissing = 4,
    EncoderFailed = 5,
    CaptureFailed = 6,
    /// Another wireless stream replaced this one.
    Replaced = 7,
    Disconnected = 8,
    /// The camera is in use by another app.
    Busy = 9,
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CameraLens {
    Back = 0,
    Front = 1,
}

macro_rules! u8_enum {
    ($ty:ty, $err:literal, $($v:ident = $n:literal),+ $(,)?) => {
        impl TryFrom<u8> for $ty {
            type Error = ProtocolError;
            fn try_from(v: u8) -> Result<Self, ProtocolError> {
                match v {
                    $($n => Ok(<$ty>::$v),)+
                    _ => Err(ProtocolError::Malformed($err)),
                }
            }
        }
    };
}

u8_enum!(MediaKind, "invalid media kind", Camera = 1, Mirror = 2);
u8_enum!(MediaPhase, "invalid media phase", Starting = 1, AwaitingConsent = 2, Streaming = 3, Stopped = 4);
u8_enum!(
    MediaStopReason, "invalid media stop reason",
    None = 0, StoppedByMac = 1, StoppedOnPhone = 2, ConsentDenied = 3, PermissionMissing = 4,
    EncoderFailed = 5, CaptureFailed = 6, Replaced = 7, Disconnected = 8, Busy = 9,
);
u8_enum!(CameraLens, "invalid camera lens", Back = 0, Front = 1);

fn check_encoder(max_edge: Option<u16>, fps: Option<u8>, bitrate: u32) -> Result<(), ProtocolError> {
    if let Some(e) = max_edge {
        if !(MIN_MAX_EDGE..=MAX_MAX_EDGE).contains(&e) {
            return Err(ProtocolError::Malformed("max_edge out of range"));
        }
    }
    if let Some(f) = fps {
        if f == 0 || f > MAX_FPS {
            return Err(ProtocolError::Malformed("fps out of range"));
        }
    }
    if !(MIN_BITRATE_BPS..=MAX_BITRATE_BPS).contains(&bitrate) {
        return Err(ProtocolError::Malformed("bitrate out of range"));
    }
    Ok(())
}

fn check_camera(zoom_x100: u16, rotation_lock: u16) -> Result<(), ProtocolError> {
    if !(MIN_ZOOM_X100..=MAX_ZOOM_X100).contains(&zoom_x100) {
        return Err(ProtocolError::Malformed("zoom out of range"));
    }
    if rotation_lock != ROTATION_FOLLOW_GRAVITY && !valid_rotation(rotation_lock) {
        return Err(ProtocolError::Malformed("invalid rotation lock"));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CameraConfig {
    pub lens: CameraLens,
    pub max_edge: u16,
    pub fps: u8,
    pub bitrate_bps: u32,
    pub zoom_x100: u16,
    pub torch: bool,
    pub rotation_lock: u16,
}

impl CameraConfig {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        check_encoder(Some(self.max_edge), Some(self.fps), self.bitrate_bps)?;
        check_camera(self.zoom_x100, self.rotation_lock)?;
        let mut out = Vec::with_capacity(15);
        out.push(self.lens as u8);
        out.extend_from_slice(&self.max_edge.to_le_bytes());
        out.push(self.fps);
        out.extend_from_slice(&self.bitrate_bps.to_le_bytes());
        out.extend_from_slice(&self.zoom_x100.to_le_bytes());
        out.push(u8::from(self.torch));
        out.extend_from_slice(&self.rotation_lock.to_le_bytes());
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let c = Self {
            lens: CameraLens::try_from(r.u8()?)?,
            max_edge: r.u16()?,
            fps: r.u8()?,
            bitrate_bps: r.u32()?,
            zoom_x100: r.u16()?,
            torch: r.bool()?,
            rotation_lock: r.u16()?,
        };
        r.finish_lenient();
        check_encoder(Some(c.max_edge), Some(c.fps), c.bitrate_bps)?;
        check_camera(c.zoom_x100, c.rotation_lock)?;
        Ok(c)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CameraUpdate {
    pub lens: CameraLens,
    pub zoom_x100: u16,
    pub torch: bool,
    pub bitrate_bps: u32,
    pub rotation_lock: u16,
}

impl CameraUpdate {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        check_encoder(None, None, self.bitrate_bps)?;
        check_camera(self.zoom_x100, self.rotation_lock)?;
        let mut out = Vec::with_capacity(10);
        out.push(self.lens as u8);
        out.extend_from_slice(&self.zoom_x100.to_le_bytes());
        out.push(u8::from(self.torch));
        out.extend_from_slice(&self.bitrate_bps.to_le_bytes());
        out.extend_from_slice(&self.rotation_lock.to_le_bytes());
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let u = Self {
            lens: CameraLens::try_from(r.u8()?)?,
            zoom_x100: r.u16()?,
            torch: r.bool()?,
            bitrate_bps: r.u32()?,
            rotation_lock: r.u16()?,
        };
        r.finish_lenient();
        check_encoder(None, None, u.bitrate_bps)?;
        check_camera(u.zoom_x100, u.rotation_lock)?;
        Ok(u)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MirrorConfig {
    pub max_edge: u16,
    pub fps: u8,
    pub bitrate_bps: u32,
}

impl MirrorConfig {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        check_encoder(Some(self.max_edge), Some(self.fps), self.bitrate_bps)?;
        let mut out = Vec::with_capacity(7);
        out.extend_from_slice(&self.max_edge.to_le_bytes());
        out.push(self.fps);
        out.extend_from_slice(&self.bitrate_bps.to_le_bytes());
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let c = Self { max_edge: r.u16()?, fps: r.u8()?, bitrate_bps: r.u32()? };
        r.finish_lenient();
        check_encoder(Some(c.max_edge), Some(c.fps), c.bitrate_bps)?;
        Ok(c)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartReply {
    pub stream_id: u32,
    pub phase: MediaPhase,
}

impl StartReply {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = self.stream_id.to_le_bytes().to_vec();
        out.push(self.phase as u8);
        out
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let reply = Self { stream_id: r.u32()?, phase: MediaPhase::try_from(r.u8()?)? };
        r.finish_lenient();
        if reply.stream_id == 0 {
            return Err(ProtocolError::Malformed("empty media stream id"));
        }
        Ok(reply)
    }
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InputKind {
    Tap = 1,
    LongPress = 2,
    Swipe = 3,
    Back = 4,
    Home = 5,
    Recents = 6,
}

u8_enum!(InputKind, "invalid input kind", Tap = 1, LongPress = 2, Swipe = 3, Back = 4, Home = 5, Recents = 6);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputEvent {
    pub kind: InputKind,
    pub x0: u16,
    pub y0: u16,
    pub x1: u16,
    pub y1: u16,
    pub duration_ms: u16,
}

impl InputEvent {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        self.validate()?;
        let mut out = Vec::with_capacity(11);
        out.push(self.kind as u8);
        for v in [self.x0, self.y0, self.x1, self.y1, self.duration_ms] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let e = Self {
            kind: InputKind::try_from(r.u8()?)?,
            x0: r.u16()?,
            y0: r.u16()?,
            x1: r.u16()?,
            y1: r.u16()?,
            duration_ms: r.u16()?,
        };
        r.finish_lenient();
        e.validate()?;
        Ok(e)
    }

    fn validate(&self) -> Result<(), ProtocolError> {
        if self.duration_ms > MAX_GESTURE_MS {
            return Err(ProtocolError::Malformed("gesture too long"));
        }
        Ok(())
    }
}

pub fn encode_stream_id(stream_id: u32) -> Vec<u8> {
    stream_id.to_le_bytes().to_vec()
}

pub fn decode_stream_id(buf: &[u8]) -> Result<u32, ProtocolError> {
    let mut r = Reader::new(buf);
    let id = r.u32()?;
    r.finish_lenient();
    if id == 0 {
        return Err(ProtocolError::Malformed("empty media stream id"));
    }
    Ok(id)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamState {
    pub stream_id: u32,
    pub kind: MediaKind,
    pub phase: MediaPhase,
    pub reason: MediaStopReason,
    pub input_available: bool,
    pub torch_available: bool,
    pub max_zoom_x100: u16,
    pub lens: CameraLens,
}

impl StreamState {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        if self.stream_id == 0 {
            return Err(ProtocolError::Malformed("empty media stream id"));
        }
        let mut out = Vec::with_capacity(14);
        out.extend_from_slice(&self.stream_id.to_le_bytes());
        out.push(self.kind as u8);
        out.push(self.phase as u8);
        out.push(self.reason as u8);
        out.push(u8::from(self.input_available));
        out.push(u8::from(self.torch_available));
        out.extend_from_slice(&self.max_zoom_x100.to_le_bytes());
        out.push(self.lens as u8);
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let s = Self {
            stream_id: r.u32()?,
            kind: MediaKind::try_from(r.u8()?)?,
            phase: MediaPhase::try_from(r.u8()?)?,
            reason: MediaStopReason::try_from(r.u8()?)?,
            input_available: r.bool()?,
            torch_available: r.bool()?,
            max_zoom_x100: r.u16()?,
            lens: CameraLens::try_from(r.u8()?)?,
        };
        r.finish_lenient();
        if s.stream_id == 0 {
            return Err(ProtocolError::Malformed("empty media stream id"));
        }
        Ok(s)
    }

    pub fn to_push(&self) -> Result<Push, ProtocolError> {
        Ok(Push { topic: TOPIC_MEDIA_STATE.to_owned(), body: self.encode()? })
    }

    /// `Ok(None)` for pushes on unrelated topics.
    pub fn from_push(push: &Push) -> Result<Option<Self>, ProtocolError> {
        if push.topic != TOPIC_MEDIA_STATE {
            return Ok(None);
        }
        Ok(Some(Self::decode(&push.body)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Frame, FrameKind};

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn idr() -> MediaChunk {
        MediaChunk {
            stream_id: 7,
            flags: MEDIA_FLAG_KEY,
            pts_us: 0x0102_0304_0506,
            width: 1280,
            height: 720,
            rotation: 90,
            data: vec![0, 0, 0, 1, 0x65, 0x88, 0x84, 0x00],
        }
    }

    /// Shared with the Android `MediaCodecWireTest` so both codecs stay byte-identical.
    #[test]
    fn media_chunk_golden_bytes() {
        let bytes = idr().encode().expect("encode");
        let golden = include_str!("../testdata/media_chunk.hex").trim();
        assert_eq!(hex(&bytes), golden);
        assert_eq!(MediaChunk::decode(&bytes).expect("decode"), idr());
        assert_eq!(bytes.len(), MEDIA_HEADER_LEN + 8);
    }

    #[test]
    fn media_chunk_roundtrips_through_a_media_frame() {
        for chunk in [
            idr(),
            MediaChunk { flags: MEDIA_FLAG_CONFIG, data: vec![0, 0, 1, 0x67, 0x42, 0, 0, 1, 0x68, 0xCE], ..idr() },
            MediaChunk { flags: 0, data: vec![0, 0, 1, 0x41, 0x9A], rotation: 0, ..idr() },
            MediaChunk { flags: MEDIA_FLAG_EOS, data: Vec::new(), width: 0, height: 0, ..idr() },
        ] {
            let frame = Frame::new(FrameKind::Media, chunk.stream_id, chunk.encode().expect("encode"));
            let (back, _) = Frame::decode(&frame.encode().expect("frame")).expect("decode").expect("complete");
            assert_eq!(back.kind, FrameKind::Media);
            assert_eq!(MediaChunk::decode_owned(back.payload).expect("chunk"), chunk);
        }
    }

    #[test]
    fn rejects_malformed_media_chunks() {
        let bad = [
            MediaChunk { stream_id: 0, ..idr() },
            MediaChunk { flags: 0b1000, ..idr() },
            MediaChunk { rotation: 45, ..idr() },
            MediaChunk { width: 0, ..idr() },
            MediaChunk { data: vec![1, 2, 3, 4], ..idr() },
            MediaChunk { data: Vec::new(), ..idr() },
            MediaChunk { data: vec![0; MAX_MEDIA_AU_BYTES + 1], ..idr() },
        ];
        for c in bad {
            assert!(c.encode().is_err(), "{c:?}");
        }
        assert!(matches!(MediaChunk::decode(&[0; MEDIA_HEADER_LEN - 1]), Err(ProtocolError::Truncated)));
        let mut raw = idr().encode().expect("encode");
        raw[4] = 0xF0;
        assert!(MediaChunk::decode(&raw).is_err());
    }

    #[test]
    fn control_bodies_roundtrip_and_validate() {
        let cam = CameraConfig {
            lens: CameraLens::Front,
            max_edge: 1280,
            fps: 30,
            bitrate_bps: 6_000_000,
            zoom_x100: 150,
            torch: false,
            rotation_lock: ROTATION_FOLLOW_GRAVITY,
        };
        assert_eq!(CameraConfig::decode(&cam.encode().expect("enc")).expect("dec"), cam);
        assert!(CameraConfig { fps: 0, ..cam }.encode().is_err());
        assert!(CameraConfig { fps: 61, ..cam }.encode().is_err());
        assert!(CameraConfig { max_edge: 100, ..cam }.encode().is_err());
        assert!(CameraConfig { bitrate_bps: 1, ..cam }.encode().is_err());
        assert!(CameraConfig { zoom_x100: 50, ..cam }.encode().is_err());
        assert!(CameraConfig { rotation_lock: 45, ..cam }.encode().is_err());

        let up = CameraUpdate { lens: CameraLens::Back, zoom_x100: 300, torch: true, bitrate_bps: 4_000_000, rotation_lock: 270 };
        assert_eq!(CameraUpdate::decode(&up.encode().expect("enc")).expect("dec"), up);

        let mirror = MirrorConfig { max_edge: 1600, fps: 60, bitrate_bps: 8_000_000 };
        assert_eq!(MirrorConfig::decode(&mirror.encode().expect("enc")).expect("dec"), mirror);
        assert!(MirrorConfig::decode(&[0, 0, 30, 0, 0, 0, 0]).is_err());

        let reply = StartReply { stream_id: 9, phase: MediaPhase::AwaitingConsent };
        assert_eq!(StartReply::decode(&reply.encode()).expect("dec"), reply);
        assert!(StartReply::decode(&[0, 0, 0, 0, 1]).is_err());

        let tap = InputEvent { kind: InputKind::Swipe, x0: 1, y0: 2, x1: 65_535, y1: 4, duration_ms: 250 };
        assert_eq!(InputEvent::decode(&tap.encode().expect("enc")).expect("dec"), tap);
        assert!(InputEvent { duration_ms: MAX_GESTURE_MS + 1, ..tap }.encode().is_err());
        assert!(InputEvent::decode(&[9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]).is_err());

        assert_eq!(decode_stream_id(&encode_stream_id(5)).expect("id"), 5);
        assert!(decode_stream_id(&[0; 4]).is_err());
    }

    #[test]
    fn media_state_push_roundtrip() {
        let s = StreamState {
            stream_id: 3,
            kind: MediaKind::Mirror,
            phase: MediaPhase::Stopped,
            reason: MediaStopReason::StoppedOnPhone,
            input_available: true,
            torch_available: false,
            max_zoom_x100: 100,
            lens: CameraLens::Back,
        };
        let push = s.to_push().expect("push");
        assert_eq!(StreamState::from_push(&push).expect("decode"), Some(s));
        assert_eq!(StreamState::from_push(&Push { topic: "x".into(), body: vec![] }).expect("other"), None);
        let mut bad = s.encode().expect("enc");
        bad[6] = 77;
        assert!(StreamState::decode(&bad).is_err());
    }

    #[test]
    fn debug_never_contains_video_bytes() {
        let dbg = format!("{:?}", MediaChunk { data: vec![0, 0, 1, 0xAB, 0xCD, 0xEF], ..idr() });
        assert!(dbg.contains("len: 6") && !dbg.contains("171"), "{dbg}");
    }
}

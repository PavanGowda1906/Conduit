//! Phone -> Mac clipboard stream emitted by the companion's `ShellClipboardAgent` (Slice 4.5)
//! and the echo guard that keeps Mac -> phone writes from bouncing back.
//!
//! The agent writes little-endian frames to stdout (read through `adb exec-out`):
//!
//! ```text
//! magic u16 = 0x434C ("CL") | kind u8 (0 keepalive, 1 text, 2 image) | len u32 | payload
//! keepalive      empty; sent every second so the agent notices a dead pipe and exits
//! text payload   UTF-8 bytes (1 ..= 256 KiB)
//! image payload  mime str (u16 len + UTF-8) | raw PNG / JPEG / WebP bytes (<= 8 MiB)
//! ```
//!
//! Clipboard contents are never logged: `Debug` output of every type here is redacted.

use crate::device::{validate_image, MAX_CLIP_IMAGE_BYTES, MAX_CLIP_TEXT_BYTES, MAX_MIME_LEN};
use crate::error::ProtocolError;
use crate::wire::{put_string, Reader};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::fmt;
use std::time::{Duration, Instant};

pub const CLIP_MAGIC: u16 = 0x434C;
pub const CLIP_HEADER_LEN: usize = 7;
pub const CLIP_KIND_KEEPALIVE: u8 = 0;
pub const CLIP_KIND_TEXT: u8 = 1;
pub const CLIP_KIND_IMAGE: u8 = 2;

/// Largest payload an image frame may carry: mime string plus image bytes.
pub const MAX_CLIP_IMAGE_PAYLOAD: usize = 2 + MAX_MIME_LEN + MAX_CLIP_IMAGE_BYTES;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipKind {
    Keepalive,
    Text,
    Image,
}

impl ClipKind {
    pub fn code(self) -> u8 {
        match self {
            Self::Keepalive => CLIP_KIND_KEEPALIVE,
            Self::Text => CLIP_KIND_TEXT,
            Self::Image => CLIP_KIND_IMAGE,
        }
    }

    fn max_payload(self) -> usize {
        match self {
            Self::Keepalive => 0,
            Self::Text => MAX_CLIP_TEXT_BYTES,
            Self::Image => MAX_CLIP_IMAGE_PAYLOAD,
        }
    }
}

/// Validated frame header. A header error means the byte stream can no longer be trusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipHeader {
    pub kind: ClipKind,
    pub len: usize,
}

impl ClipHeader {
    pub fn parse(buf: &[u8; CLIP_HEADER_LEN]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let magic = r.u16()?;
        if magic != CLIP_MAGIC {
            return Err(ProtocolError::BadMagic(magic));
        }
        let kind = match r.u8()? {
            CLIP_KIND_KEEPALIVE => ClipKind::Keepalive,
            CLIP_KIND_TEXT => ClipKind::Text,
            CLIP_KIND_IMAGE => ClipKind::Image,
            other => return Err(ProtocolError::UnknownKind(other)),
        };
        let len = r.u32()? as usize;
        if len > kind.max_payload() {
            return Err(ProtocolError::PayloadTooLarge(len));
        }
        Ok(Self { kind, len })
    }
}

/// A decoded clipboard frame.
#[derive(Clone, PartialEq, Eq)]
pub enum ClipFrame {
    Text(String),
    Image { mime: String, bytes: Vec<u8> },
}

impl fmt::Debug for ClipFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(t) => write!(f, "ClipFrame::Text(len={})", t.len()),
            Self::Image { mime, bytes } => write!(f, "ClipFrame::Image(mime={mime}, len={})", bytes.len()),
        }
    }
}

impl ClipFrame {
    pub fn kind(&self) -> ClipKind {
        match self {
            Self::Text(_) => ClipKind::Text,
            Self::Image { .. } => ClipKind::Image,
        }
    }

    /// Decodes a payload whose header was already validated. An error here leaves framing intact,
    /// so the caller may skip the frame and keep reading.
    pub fn decode_payload(kind: ClipKind, payload: &[u8]) -> Result<Self, ProtocolError> {
        match kind {
            ClipKind::Keepalive => Err(ProtocolError::Malformed("keepalive carries no clip")),
            ClipKind::Text => {
                if payload.is_empty() {
                    return Err(ProtocolError::Malformed("empty text"));
                }
                let text = std::str::from_utf8(payload).map_err(|_| ProtocolError::Malformed("invalid utf-8"))?;
                Ok(Self::Text(text.to_owned()))
            }
            ClipKind::Image => {
                let mut r = Reader::new(payload);
                let mime = r.string(MAX_MIME_LEN)?;
                let bytes = r.rest();
                validate_image(&mime, bytes)?;
                Ok(Self::Image { mime, bytes: bytes.to_vec() })
            }
        }
    }

    /// Encodes a whole frame (the agent's wire format). Used by tests and mock agents.
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let payload = match self {
            Self::Text(t) => {
                if t.is_empty() || t.len() > MAX_CLIP_TEXT_BYTES {
                    return Err(ProtocolError::Malformed("text size"));
                }
                t.as_bytes().to_vec()
            }
            Self::Image { mime, bytes } => {
                validate_image(mime, bytes)?;
                let mut p = Vec::with_capacity(2 + mime.len() + bytes.len());
                put_string(&mut p, mime, MAX_MIME_LEN)?;
                p.extend_from_slice(bytes);
                p
            }
        };
        let mut out = Vec::with_capacity(CLIP_HEADER_LEN + payload.len());
        out.extend_from_slice(&CLIP_MAGIC.to_le_bytes());
        out.push(self.kind().code());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&payload);
        Ok(out)
    }

    /// Decodes one complete frame from `buf`, requiring that it consumes all of it.
    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let head: &[u8; CLIP_HEADER_LEN] = buf
            .get(..CLIP_HEADER_LEN)
            .and_then(|h| h.try_into().ok())
            .ok_or(ProtocolError::Truncated)?;
        let header = ClipHeader::parse(head)?;
        let payload = &buf[CLIP_HEADER_LEN..];
        match payload.len().cmp(&header.len) {
            std::cmp::Ordering::Less => Err(ProtocolError::Truncated),
            std::cmp::Ordering::Greater => Err(ProtocolError::Malformed("trailing bytes")),
            std::cmp::Ordering::Equal => Self::decode_payload(header.kind, payload),
        }
    }

    fn digest(&self) -> ClipDigest {
        match self {
            Self::Text(t) => ClipDigest::of(ClipKind::Text, t.as_bytes()),
            Self::Image { bytes, .. } => ClipDigest::of(ClipKind::Image, bytes),
        }
    }
}

/// SHA-256 over the kind tag and content bytes. The content itself is never retained.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ClipDigest([u8; 32]);

impl ClipDigest {
    pub fn of(kind: ClipKind, data: &[u8]) -> Self {
        let mut h = Sha256::new();
        h.update([kind.code()]);
        h.update(data);
        Self(h.finalize().into())
    }
}

impl fmt::Debug for ClipDigest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ClipDigest(..)")
    }
}

/// Remembers what the Mac recently pushed to the phone so the phone's primary-clip listener
/// echo of that very write is dropped, while a genuinely new phone copy passes through.
///
/// A phone clip is an echo when its digest is either among the pushes made within `ttl`, or equals
/// the most recent push (Android may re-report after the TTL) made within [`Self::LAST_TTL`]. Any
/// non-matching phone clip clears the "most recent push" memory, and so does time (F-48), so
/// copying the same text on the phone later works again.
#[derive(Debug, Clone)]
pub struct ClipboardEchoGuard {
    ttl: Duration,
    recent: VecDeque<(ClipDigest, Instant)>,
    last: Option<(ClipDigest, Instant)>,
}

impl ClipboardEchoGuard {
    pub const DEFAULT_TTL: Duration = Duration::from_secs(5);
    const MAX_RECENT: usize = 16;
    /// How long the most recent push still counts as an echo after the short TTL.
    pub const LAST_TTL: Duration = Duration::from_secs(120);

    pub fn new(ttl: Duration) -> Self {
        Self { ttl, recent: VecDeque::new(), last: None }
    }

    fn prune(&mut self, now: Instant) {
        let ttl = self.ttl;
        self.recent.retain(|(_, at)| now.saturating_duration_since(*at) < ttl);
        if self.last.is_some_and(|(_, at)| now.saturating_duration_since(at) >= Self::LAST_TTL.max(ttl)) {
            self.last = None;
        }
    }

    /// Call whenever the Mac writes `data` to the phone clipboard.
    pub fn record_push(&mut self, kind: ClipKind, data: &[u8], now: Instant) -> ClipDigest {
        let digest = ClipDigest::of(kind, data);
        self.prune(now);
        if self.recent.len() >= Self::MAX_RECENT {
            self.recent.pop_front();
        }
        self.recent.push_back((digest, now));
        self.last = Some((digest, now));
        digest
    }

    /// Forgets a push that did not reach the phone.
    pub fn revoke(&mut self, digest: ClipDigest) {
        self.recent.retain(|(d, _)| *d != digest);
        if self.last.is_some_and(|(d, _)| d == digest) {
            self.last = None;
        }
    }

    /// `true` when a clip reported by the phone is the echo of a Mac push and must be dropped.
    pub fn is_echo(&mut self, frame: &ClipFrame, now: Instant) -> bool {
        self.prune(now);
        let digest = frame.digest();
        if self.recent.iter().any(|(d, _)| *d == digest) || self.last.is_some_and(|(d, _)| d == digest) {
            return true;
        }
        self.last = None;
        false
    }
}

impl Default for ClipboardEchoGuard {
    fn default() -> Self {
        Self::new(Self::DEFAULT_TTL)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: [u8; 10] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2];

    fn text(s: &str) -> ClipFrame {
        ClipFrame::Text(s.into())
    }

    fn header(kind: u8, len: u32) -> [u8; CLIP_HEADER_LEN] {
        let mut h = [0u8; CLIP_HEADER_LEN];
        h[..2].copy_from_slice(&CLIP_MAGIC.to_le_bytes());
        h[2] = kind;
        h[3..].copy_from_slice(&len.to_le_bytes());
        h
    }

    #[test]
    fn wire_layout_is_little_endian_cl() {
        let bytes = text("hi").encode().expect("encode");
        assert_eq!(bytes, [0x4C, 0x43, 1, 2, 0, 0, 0, b'h', b'i']);
    }

    #[test]
    fn text_and_image_round_trip() {
        let t = text("héllo");
        assert_eq!(ClipFrame::decode(&t.encode().expect("e")).expect("d"), t);
        let i = ClipFrame::Image { mime: "image/png".into(), bytes: PNG.to_vec() };
        assert_eq!(ClipFrame::decode(&i.encode().expect("e")).expect("d"), i);
    }

    #[test]
    fn rejects_bad_magic_kind_and_oversize_headers() {
        let mut h = header(1, 1);
        h[0] = 0x00;
        assert!(matches!(ClipHeader::parse(&h), Err(ProtocolError::BadMagic(_))));
        assert_eq!(ClipHeader::parse(&header(9, 1)), Err(ProtocolError::UnknownKind(9)));
        let too_big_text = (MAX_CLIP_TEXT_BYTES + 1) as u32;
        assert!(matches!(ClipHeader::parse(&header(1, too_big_text)), Err(ProtocolError::PayloadTooLarge(_))));
        assert!(ClipHeader::parse(&header(1, MAX_CLIP_TEXT_BYTES as u32)).is_ok());
        let too_big_img = (MAX_CLIP_IMAGE_PAYLOAD + 1) as u32;
        assert!(matches!(ClipHeader::parse(&header(2, too_big_img)), Err(ProtocolError::PayloadTooLarge(_))));
        assert!(matches!(ClipHeader::parse(&header(1, u32::MAX)), Err(ProtocolError::PayloadTooLarge(_))));
    }

    #[test]
    fn keepalive_header_is_empty_only() {
        assert_eq!(ClipHeader::parse(&header(0, 0)), Ok(ClipHeader { kind: ClipKind::Keepalive, len: 0 }));
        assert!(matches!(ClipHeader::parse(&header(0, 1)), Err(ProtocolError::PayloadTooLarge(1))));
        assert!(ClipFrame::decode(&header(0, 0)).is_err());
    }

    #[test]
    fn rejects_malformed_payloads() {
        assert!(ClipFrame::decode_payload(ClipKind::Text, &[]).is_err());
        assert!(ClipFrame::decode_payload(ClipKind::Text, &[0xFF, 0xFE]).is_err());
        // image with a mime that disagrees with its magic bytes
        let mut p = Vec::new();
        put_string(&mut p, "image/jpeg", MAX_MIME_LEN).expect("mime");
        p.extend_from_slice(&PNG);
        assert!(ClipFrame::decode_payload(ClipKind::Image, &p).is_err());
        // not an image at all
        let mut p = Vec::new();
        put_string(&mut p, "image/png", MAX_MIME_LEN).expect("mime");
        p.extend_from_slice(b"plain text");
        assert!(ClipFrame::decode_payload(ClipKind::Image, &p).is_err());
        // truncated mime
        assert!(ClipFrame::decode_payload(ClipKind::Image, &[9, 0, b'i']).is_err());
    }

    #[test]
    fn decode_requires_exact_length() {
        let mut b = text("abc").encode().expect("e");
        b.push(0);
        assert!(ClipFrame::decode(&b).is_err());
        b.truncate(b.len() - 2);
        assert_eq!(ClipFrame::decode(&b), Err(ProtocolError::Truncated));
    }

    #[test]
    fn debug_never_prints_content() {
        let s = format!("{:?} {:?}", text("secret-token"), ClipFrame::Image { mime: "image/png".into(), bytes: PNG.to_vec() });
        assert!(!s.contains("secret-token"));
        let g = format!("{:?}", ClipboardEchoGuard::default());
        assert!(!g.contains("secret"));
    }

    #[test]
    fn echo_is_dropped_then_new_phone_copy_passes() {
        let t0 = Instant::now();
        let mut g = ClipboardEchoGuard::new(Duration::from_secs(5));
        g.record_push(ClipKind::Text, b"from mac", t0);
        // Android reports the write twice (clear + set); both are echoes.
        assert!(g.is_echo(&text("from mac"), t0 + Duration::from_millis(50)));
        assert!(g.is_echo(&text("from mac"), t0 + Duration::from_millis(400)));
        // A genuine new phone copy passes through.
        assert!(!g.is_echo(&text("from phone"), t0 + Duration::from_secs(1)));
        // The old push is forgotten once something else was copied on the phone... until TTL ends.
        assert!(g.is_echo(&text("from mac"), t0 + Duration::from_secs(2)));
        assert!(!g.is_echo(&text("from mac"), t0 + Duration::from_secs(6)));
    }

    #[test]
    fn last_hash_outlives_ttl_until_another_clip_arrives() {
        let t0 = Instant::now();
        let mut g = ClipboardEchoGuard::new(Duration::from_secs(1));
        g.record_push(ClipKind::Text, b"x", t0);
        assert!(g.is_echo(&text("x"), t0 + Duration::from_secs(30)));
        assert!(!g.is_echo(&text("y"), t0 + Duration::from_secs(31)));
        assert!(!g.is_echo(&text("x"), t0 + Duration::from_secs(32)));
    }

    /// F-48: the most recent push stops counting as an echo after `LAST_TTL`, so the same text
    /// copied on the phone much later is synced.
    #[test]
    fn last_hash_expires_after_last_ttl() {
        let t0 = Instant::now();
        let mut g = ClipboardEchoGuard::new(Duration::from_secs(1));
        g.record_push(ClipKind::Text, b"x", t0);
        assert!(g.is_echo(&text("x"), t0 + ClipboardEchoGuard::LAST_TTL - Duration::from_secs(1)));
        assert!(!g.is_echo(&text("x"), t0 + ClipboardEchoGuard::LAST_TTL));
    }

    #[test]
    fn kinds_do_not_collide_and_images_match_by_bytes() {
        let t0 = Instant::now();
        let mut g = ClipboardEchoGuard::default();
        g.record_push(ClipKind::Image, &PNG, t0);
        assert!(g.is_echo(&ClipFrame::Image { mime: "image/png".into(), bytes: PNG.to_vec() }, t0));
        let as_text = ClipFrame::Text(String::from_utf8_lossy(&PNG).into_owned());
        assert!(!g.is_echo(&as_text, t0));
    }

    #[test]
    fn revoke_forgets_failed_push() {
        let t0 = Instant::now();
        let mut g = ClipboardEchoGuard::default();
        let d = g.record_push(ClipKind::Text, b"x", t0);
        g.revoke(d);
        assert!(!g.is_echo(&text("x"), t0));
    }

    #[test]
    fn recent_list_is_bounded() {
        let t0 = Instant::now();
        let mut g = ClipboardEchoGuard::default();
        for i in 0..100u32 {
            g.record_push(ClipKind::Text, &i.to_le_bytes(), t0);
        }
        assert!(g.recent.len() <= ClipboardEchoGuard::MAX_RECENT);
    }
}

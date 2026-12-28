//! Phone -> Mac screenshot / camera-photo handoff payloads (Slice 7.1).
//!
//! Little-endian; `str` = `u16` length + UTF-8; `blob` = `u32` length + raw bytes.
//!
//! ```text
//! ScreenshotEvent  media_id u64 | vfs_path str | name str | mime str | size_bytes u64 |
//!                  width u32 | height u32 | taken_ms i64 | preview_jpeg blob (<= 64 KiB)
//!
//! handoff.set_screenshot_watch enabled bool -> (empty)
//! PUSH handoff.screenshot ScreenshotEvent
//! ```
//!
//! `vfs_path` is the canonical virtual path inside `/storage/emulated/0` (for example
//! `/DCIM/Screenshots/Screenshot_20261130_142530.png` or
//! `/DCIM/Camera/IMG_20261201_120000.jpg`) and is restricted to the screenshot and camera folders
//! Android, OriginOS and common OEM galleries use. `preview_jpeg` is a bounded,
//! signature-checked JPEG so the Mac can render a preview without another round trip.
//!
//! A capture can contain private content, so `Debug` output never includes the path, file name,
//! MIME type or image bytes.

use crate::error::ProtocolError;
use crate::rpc::Push;
use crate::wire::{put_bytes, put_string, Reader};
use std::fmt;

pub const METHOD_HANDOFF_SET_SCREENSHOT_WATCH: &str = "handoff.set_screenshot_watch";
pub const TOPIC_HANDOFF_SCREENSHOT: &str = "handoff.screenshot";

pub const MAX_SCREENSHOT_PATH_LEN: usize = 4096;
pub const MAX_SCREENSHOT_NAME_LEN: usize = 1024;
pub const MAX_SCREENSHOT_MIME_LEN: usize = 255;
/// Instant preview cap; the Mac fetches the full-resolution file through the VFS when asked.
pub const MAX_PREVIEW_JPEG_BYTES: usize = 64 * 1024;
/// Long edge of the preview the phone encodes.
pub const PREVIEW_MAX_EDGE: u32 = 360;

/// Whether a lowercase folder right below `/DCIM` or `/Pictures` holds photos or screenshots. Makers name them
/// differently: `Camera`, `Screenshots`, `Screenshot`, Sony's `100ANDRO` or HTC's `100MEDIA` (the camera standard DCF:
/// three digits and five characters, only in `/DCIM`) and `OpenCamera`, which many people put on phones without Google.
/// The phone app has the same rule (`HandoffCodec.isCaptureFolder`).
fn is_capture_folder(top: &str, folder: &str) -> bool {
    let b = folder.as_bytes();
    let dcf = b.len() == 8 && b[..3].iter().all(u8::is_ascii_digit) && b[3..].iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_');
    match top {
        "dcim" => folder == "camera" || folder == "opencamera" || dcf || folder.starts_with("screenshot"),
        "pictures" => folder == "camera" || folder.starts_with("screenshot"),
        _ => false,
    }
}

/// JPEG SOI plus the first marker byte (always `0xE0`, `0xDB` or similar).
pub fn is_jpeg(bytes: &[u8]) -> bool {
    bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF
}

/// Case-insensitive check for a canonical virtual path inside a capture folder ([`is_capture_folder`]).
pub fn is_handoff_image_path(path: &str) -> bool {
    if !path.starts_with('/') || path.len() > MAX_SCREENSHOT_PATH_LEN || path.contains('\u{0}') {
        return false;
    }
    let lower = path.to_ascii_lowercase();
    let mut parts = lower[1..].splitn(3, '/');
    let (Some(top), Some(folder), Some(rest)) = (parts.next(), parts.next(), parts.next()) else { return false };
    if !is_capture_folder(top, folder) {
        return false;
    }
    if rest.is_empty() || rest.ends_with('/') {
        return false;
    }
    !rest.split('/').any(|segment| segment.is_empty() || segment == "." || segment == "..")
}

/// A finalized screenshot or camera photo discovered on the phone.
#[derive(Clone, PartialEq, Eq)]
pub struct ScreenshotEvent {
    /// `MediaStore.Images.Media._ID` of the full-resolution file.
    pub media_id: u64,
    /// Canonical virtual path inside the phone's shared storage.
    pub vfs_path: String,
    pub name: String,
    /// MIME type of the full-resolution file.
    pub mime: String,
    pub size_bytes: u64,
    pub width: u32,
    pub height: u32,
    pub taken_ms: i64,
    /// Scaled JPEG preview (long edge [`PREVIEW_MAX_EDGE`], at most 64 KiB).
    pub preview_jpeg: Vec<u8>,
}

impl fmt::Debug for ScreenshotEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScreenshotEvent")
            .field("media_id", &self.media_id)
            .field("size_bytes", &self.size_bytes)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("taken_ms", &self.taken_ms)
            .field("preview_len", &self.preview_jpeg.len())
            .finish_non_exhaustive()
    }
}

impl ScreenshotEvent {
    fn validate(&self) -> Result<(), ProtocolError> {
        if self.media_id == 0 {
            return Err(ProtocolError::Malformed("empty screenshot media id"));
        }
        if !is_handoff_image_path(&self.vfs_path) {
            return Err(ProtocolError::Malformed("image path outside the capture folders"));
        }
        if self.name.is_empty()
            || self.name == "."
            || self.name == ".."
            || self.name.len() > MAX_SCREENSHOT_NAME_LEN
            || self.name.contains('\u{0}')
            || self.name.contains('/')
            || self.name.contains('\\')
        {
            return Err(ProtocolError::Malformed("invalid screenshot name"));
        }
        if !matches!(self.mime.as_str(), "image/png" | "image/jpeg") {
            return Err(ProtocolError::Malformed("invalid screenshot mime"));
        }
        if self.size_bytes == 0 || self.width == 0 || self.height == 0 {
            return Err(ProtocolError::Malformed("invalid screenshot dimensions"));
        }
        if self.taken_ms <= 0 {
            return Err(ProtocolError::Malformed("invalid screenshot timestamp"));
        }
        if self.preview_jpeg.is_empty() || self.preview_jpeg.len() > MAX_PREVIEW_JPEG_BYTES {
            return Err(ProtocolError::Malformed("preview size out of range"));
        }
        if !is_jpeg(&self.preview_jpeg) {
            return Err(ProtocolError::Malformed("preview is not a JPEG"));
        }
        Ok(())
    }

    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        self.validate()?;
        let mut out = Vec::with_capacity(
            64 + self.vfs_path.len() + self.name.len() + self.mime.len() + self.preview_jpeg.len(),
        );
        out.extend_from_slice(&self.media_id.to_le_bytes());
        put_string(&mut out, &self.vfs_path, MAX_SCREENSHOT_PATH_LEN)?;
        put_string(&mut out, &self.name, MAX_SCREENSHOT_NAME_LEN)?;
        put_string(&mut out, &self.mime, MAX_SCREENSHOT_MIME_LEN)?;
        out.extend_from_slice(&self.size_bytes.to_le_bytes());
        out.extend_from_slice(&self.width.to_le_bytes());
        out.extend_from_slice(&self.height.to_le_bytes());
        out.extend_from_slice(&self.taken_ms.to_le_bytes());
        put_bytes(&mut out, &self.preview_jpeg, MAX_PREVIEW_JPEG_BYTES)?;
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let event = Self {
            media_id: r.u64()?,
            vfs_path: r.string(MAX_SCREENSHOT_PATH_LEN)?,
            name: r.string(MAX_SCREENSHOT_NAME_LEN)?,
            mime: r.string(MAX_SCREENSHOT_MIME_LEN)?,
            size_bytes: r.u64()?,
            width: r.u32()?,
            height: r.u32()?,
            taken_ms: r.i64()?,
            preview_jpeg: r.bytes(MAX_PREVIEW_JPEG_BYTES)?.to_vec(),
        };
        r.finish_lenient();
        event.validate()?;
        Ok(event)
    }

    pub fn to_push(&self) -> Result<Push, ProtocolError> {
        Ok(Push { topic: TOPIC_HANDOFF_SCREENSHOT.to_owned(), body: self.encode()? })
    }

    /// `Ok(None)` for pushes on unrelated topics.
    pub fn from_push(push: &Push) -> Result<Option<Self>, ProtocolError> {
        if push.topic != TOPIC_HANDOFF_SCREENSHOT {
            return Ok(None);
        }
        Ok(Some(Self::decode(&push.body)?))
    }
}

/// `handoff.set_screenshot_watch` request body.
pub fn encode_screenshot_watch(enabled: bool) -> Vec<u8> {
    vec![u8::from(enabled)]
}

pub fn decode_screenshot_watch(body: &[u8]) -> Result<bool, ProtocolError> {
    let mut r = Reader::new(body);
    let enabled = r.bool()?;
    r.finish_lenient();
    Ok(enabled)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PREVIEW: [u8; 22] = [
        0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00, 0x01, 0x01, 0x00, 0x00,
        0x01, 0x00, 0x01, 0x00, 0x00, 0xFF, 0xD9,
    ];

    fn sample() -> ScreenshotEvent {
        ScreenshotEvent {
            media_id: 0x1122_3344_5566_7788,
            vfs_path: "/DCIM/Screenshots/Screenshot_20261130_142530.png".into(),
            name: "Screenshot_20261130_142530.png".into(),
            mime: "image/png".into(),
            size_bytes: 2_345_678,
            width: 1440,
            height: 3200,
            taken_ms: 1_764_512_730_123,
            preview_jpeg: PREVIEW.to_vec(),
        }
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Shared with the Android `HandoffCodecTest` so both codecs stay byte-identical.
    #[test]
    fn screenshot_golden_bytes() {
        let bytes = sample().encode().expect("encode");
        let golden = include_str!("../testdata/screenshot_handoff.hex").trim();
        assert_eq!(hex(&bytes), golden);
        assert_eq!(ScreenshotEvent::decode(&bytes).expect("decode"), sample());
    }

    #[test]
    fn push_roundtrip_and_topic_filter() {
        let event = sample();
        let push = event.to_push().expect("push");
        assert_eq!(ScreenshotEvent::from_push(&push).expect("decode"), Some(event));
        let other = Push { topic: "handoff.other".into(), body: Vec::new() };
        assert_eq!(ScreenshotEvent::from_push(&other).expect("other"), None);
    }

    #[test]
    fn path_classification_is_case_insensitive_and_jailed() {
        for good in [
            "/DCIM/Screenshots/a.png",
            "/Pictures/Screenshots/a.png",
            "/dcim/screenshots/a.png",
            "/PICTURES/SCREENSHOTS/nested/a.jpg",
            "/Pictures/Screenshots/截图.png",
            "/DCIM/Camera/IMG_20261201_120000.jpg",
            "/dcim/camera/nested/a.jpg",
            "/Pictures/Camera/a.jpg",
            "/DCIM/100ANDRO/DSC_0001.JPG",
            "/DCIM/101_PANA/P1010001.JPG",
            "/DCIM/OpenCamera/IMG_1.jpg",
            "/DCIM/Screenshot/a.png",
        ] {
            assert!(is_handoff_image_path(good), "{good}");
        }
        for bad in [
            "/DCIM/WhatsApp/a.jpg",
            "/DCIM/a.jpg",
            "/DCIM/10ANDROI/a.jpg",
            "/DCIM/100-DROI/a.jpg",
            "/Pictures/100ANDRO/a.jpg",
            "/Download/Screenshots/a.png",
            "/DCIM/Screenshots/",
            "/DCIM/Screenshots",
            "/Pictures/Screenshots//a.png",
            "/Pictures/Screenshots/../Camera/a.png",
            "/Pictures/Screenshots/./a.png",
            "DCIM/Screenshots/a.png",
            "/storage/emulated/0/DCIM/Screenshots/a.png",
            "/sdcard/DCIM/Screenshots/a.png",
        ] {
            assert!(!is_handoff_image_path(bad), "{bad}");
        }
    }

    #[test]
    fn rejects_invalid_events() {
        let good = sample();
        let mut oversized = PREVIEW.to_vec();
        oversized.resize(MAX_PREVIEW_JPEG_BYTES + 1, 0);
        let cases: Vec<ScreenshotEvent> = vec![
            ScreenshotEvent { media_id: 0, ..good.clone() },
            ScreenshotEvent { vfs_path: "/DCIM/WhatsApp/a.jpg".into(), ..good.clone() },
            ScreenshotEvent { name: "a/b.png".into(), ..good.clone() },
            ScreenshotEvent { name: "..".into(), ..good.clone() },
            ScreenshotEvent { name: ".".into(), ..good.clone() },
            ScreenshotEvent { mime: "image/gif".into(), ..good.clone() },
            ScreenshotEvent { size_bytes: 0, ..good.clone() },
            ScreenshotEvent { width: 0, ..good.clone() },
            ScreenshotEvent { taken_ms: 0, ..good.clone() },
            ScreenshotEvent { preview_jpeg: Vec::new(), ..good.clone() },
            ScreenshotEvent { preview_jpeg: oversized, ..good.clone() },
            ScreenshotEvent { preview_jpeg: b"not a jpeg".to_vec(), ..good.clone() },
        ];
        for bad in cases {
            assert!(bad.encode().is_err(), "should reject {}", bad.media_id);
        }

        let mut bytes = good.encode().expect("encode");
        bytes.push(0xAA);
        assert_eq!(ScreenshotEvent::decode(&bytes).expect("tail ignored"), good, "tail ignored");
        let bytes = good.encode().expect("encode");
        assert!(ScreenshotEvent::decode(&bytes[..bytes.len() - 1]).is_err(), "truncated");
        assert!(is_jpeg(&[0xFF, 0xD8, 0xFF]));
        assert!(!is_jpeg(&[0xFF, 0xD8]));
        assert!(!is_jpeg(&[0x89, b'P', b'N', b'G']));
    }

    #[test]
    fn watch_body_roundtrip() {
        assert_eq!(encode_screenshot_watch(true), [1]);
        assert_eq!(encode_screenshot_watch(false), [0]);
        assert_eq!(decode_screenshot_watch(&[1]).expect("on"), true);
        assert_eq!(decode_screenshot_watch(&[0]).expect("off"), false);
        assert!(decode_screenshot_watch(&[]).is_err());
        assert!(decode_screenshot_watch(&[2]).is_err());
        assert_eq!(decode_screenshot_watch(&[1, 0xAA]).expect("tail ignored"), true);
    }

    #[test]
    fn debug_never_contains_private_content() {
        let s = format!("{:?}", sample());
        assert!(!s.contains("Screenshot_20261130") && !s.contains("DCIM") && !s.contains("image/png"), "{s}");
    }
}

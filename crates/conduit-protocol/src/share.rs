//! Wireless data handoff payloads: phone -> Mac share sheet / clipboard push and Mac -> phone
//! "open" requests. All integers are little-endian; `str` = `u16` length + UTF-8; `blob` =
//! `u32` length + bytes.
//!
//! ```text
//! PUSH handoff.share            ShareEvent  share_id u64 | kind u8 | body
//!     kind 1 Url        url str (http/https only, <= 2048 bytes)
//!     kind 2 Text       text blob (<= 64 KiB)
//!     kind 3 Files      count u16 (1..=32) | { name str | mime str | size u64 } * count
//!     kind 4 Clipboard  text blob (<= 64 KiB)
//!
//! handoff.read_shared    share_id u64 | index u16 | offset u64 | length u32  -> raw bytes
//! handoff.release_shared share_id u64                                        -> (empty)
//! handoff.open_url       url str (http/https only)                           -> (empty)
//! handoff.open_file      vfs_path str (under /Download/Conduit/)             -> (empty)
//! ```
//!
//! The phone never pushes file bytes. It stages the shared files under an opaque `share_id` and the
//! Mac pulls them in chunks with `handoff.read_shared` over the same encrypted tunnel, then sends
//! `handoff.release_shared`. Shared URLs, text, clipboard text and file names are private: `Debug`
//! output never includes them.

use crate::error::ProtocolError;
use crate::rpc::Push;
use crate::wire::{put_bytes, put_string, Reader};
use std::fmt;

pub const TOPIC_HANDOFF_SHARE: &str = "handoff.share";
pub const METHOD_HANDOFF_READ_SHARED: &str = "handoff.read_shared";
pub const METHOD_HANDOFF_RELEASE_SHARED: &str = "handoff.release_shared";
pub const METHOD_HANDOFF_OPEN_URL: &str = "handoff.open_url";
pub const METHOD_HANDOFF_OPEN_FILE: &str = "handoff.open_file";

pub const MAX_SHARE_URL_LEN: usize = 2048;
pub const MAX_SHARE_TEXT_BYTES: usize = 64 * 1024;
pub const MAX_SHARE_FILES: usize = 32;
pub const MAX_SHARE_NAME_LEN: usize = 255;
pub const MAX_SHARE_MIME_LEN: usize = 127;
/// Largest single shared file the phone stages (4 GiB).
pub const MAX_SHARE_FILE_BYTES: u64 = 4 * 1024 * 1024 * 1024;
/// Largest chunk one `handoff.read_shared` call returns.
pub const MAX_SHARE_READ_CHUNK: u32 = 4 * 1024 * 1024;
pub const MAX_OPEN_FILE_PATH_LEN: usize = 4096;
/// The only phone folder `handoff.open_file` may open from.
pub const OPEN_FILE_ROOT: &str = "/Download/Conduit/";

const KIND_URL: u8 = 1;
const KIND_TEXT: u8 = 2;
const KIND_FILES: u8 = 3;
const KIND_CLIPBOARD: u8 = 4;

/// Allowlist check shared by every URL entry point: `http` or `https` (case-insensitive scheme),
/// a non-empty host, no whitespace or control characters, bounded length.
pub fn is_allowed_share_url(url: &str) -> bool {
    if url.is_empty() || url.len() > MAX_SHARE_URL_LEN {
        return false;
    }
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let lower = url.to_ascii_lowercase();
    let rest = if let Some(r) = lower.strip_prefix("https://") {
        r
    } else if let Some(r) = lower.strip_prefix("http://") {
        r
    } else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit('@').next().unwrap_or("");
    !host.is_empty() && !host.starts_with(':')
}

/// A shared file name must be a single safe path component.
pub fn is_safe_share_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_SHARE_NAME_LEN
        && name != "."
        && name != ".."
        && !name.chars().any(|c| c == '/' || c == '\\' || c.is_control())
}

/// `handoff.open_file` paths are canonical virtual paths strictly below [`OPEN_FILE_ROOT`].
pub fn is_open_file_path(path: &str) -> bool {
    if path.len() > MAX_OPEN_FILE_PATH_LEN || path.contains('\u{0}') {
        return false;
    }
    let Some(rest) = path.strip_prefix(OPEN_FILE_ROOT) else {
        return false;
    };
    !rest.is_empty()
        && !rest.ends_with('/')
        && !rest.split('/').any(|s| s.is_empty() || s == "." || s == ".." || s.contains('\\'))
}

#[derive(Clone, PartialEq, Eq)]
pub struct SharedFile {
    pub name: String,
    pub mime: String,
    pub size_bytes: u64,
}

impl fmt::Debug for SharedFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SharedFile").field("size_bytes", &self.size_bytes).finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum ShareContent {
    Url(String),
    Text(String),
    Files(Vec<SharedFile>),
    /// One-tap clipboard push from the phone (Quick Settings tile / notification action).
    Clipboard(String),
}

impl fmt::Debug for ShareContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Url(u) => write!(f, "ShareContent::Url(len={})", u.len()),
            Self::Text(t) => write!(f, "ShareContent::Text(len={})", t.len()),
            Self::Files(v) => write!(f, "ShareContent::Files(count={})", v.len()),
            Self::Clipboard(t) => write!(f, "ShareContent::Clipboard(len={})", t.len()),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ShareEvent {
    /// Opaque id of the staged share on the phone (non-zero).
    pub share_id: u64,
    pub content: ShareContent,
}

impl ShareEvent {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        if self.share_id == 0 {
            return Err(ProtocolError::Malformed("empty share id"));
        }
        let mut out = Vec::with_capacity(64);
        out.extend_from_slice(&self.share_id.to_le_bytes());
        match &self.content {
            ShareContent::Url(u) => {
                if !is_allowed_share_url(u) {
                    return Err(ProtocolError::Malformed("url scheme not allowed"));
                }
                out.push(KIND_URL);
                put_string(&mut out, u, MAX_SHARE_URL_LEN)?;
            }
            ShareContent::Text(t) | ShareContent::Clipboard(t) => {
                if t.is_empty() {
                    return Err(ProtocolError::Malformed("empty share text"));
                }
                out.push(if matches!(self.content, ShareContent::Text(_)) { KIND_TEXT } else { KIND_CLIPBOARD });
                put_bytes(&mut out, t.as_bytes(), MAX_SHARE_TEXT_BYTES)?;
            }
            ShareContent::Files(files) => {
                if files.is_empty() || files.len() > MAX_SHARE_FILES {
                    return Err(ProtocolError::Malformed("share file count out of range"));
                }
                out.push(KIND_FILES);
                out.extend_from_slice(&(files.len() as u16).to_le_bytes());
                for f in files {
                    validate_file(f)?;
                    put_string(&mut out, &f.name, MAX_SHARE_NAME_LEN)?;
                    put_string(&mut out, &f.mime, MAX_SHARE_MIME_LEN)?;
                    out.extend_from_slice(&f.size_bytes.to_le_bytes());
                }
            }
        }
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let share_id = r.u64()?;
        if share_id == 0 {
            return Err(ProtocolError::Malformed("empty share id"));
        }
        let content = match r.u8()? {
            KIND_URL => {
                let u = r.string(MAX_SHARE_URL_LEN)?;
                if !is_allowed_share_url(&u) {
                    return Err(ProtocolError::Malformed("url scheme not allowed"));
                }
                ShareContent::Url(u)
            }
            kind @ (KIND_TEXT | KIND_CLIPBOARD) => {
                let t = String::from_utf8(r.bytes(MAX_SHARE_TEXT_BYTES)?.to_vec())
                    .map_err(|_| ProtocolError::Malformed("invalid utf-8"))?;
                if t.is_empty() {
                    return Err(ProtocolError::Malformed("empty share text"));
                }
                if kind == KIND_TEXT {
                    ShareContent::Text(t)
                } else {
                    ShareContent::Clipboard(t)
                }
            }
            KIND_FILES => {
                let count = usize::from(r.u16()?);
                if count == 0 || count > MAX_SHARE_FILES {
                    return Err(ProtocolError::Malformed("share file count out of range"));
                }
                let mut files = Vec::with_capacity(count);
                for _ in 0..count {
                    let f = SharedFile {
                        name: r.string(MAX_SHARE_NAME_LEN)?,
                        mime: r.string(MAX_SHARE_MIME_LEN)?,
                        size_bytes: r.u64()?,
                    };
                    validate_file(&f)?;
                    files.push(f);
                }
                ShareContent::Files(files)
            }
            _ => return Err(ProtocolError::Malformed("unknown share kind")),
        };
        r.finish_lenient();
        Ok(Self { share_id, content })
    }

    pub fn to_push(&self) -> Result<Push, ProtocolError> {
        Ok(Push { topic: TOPIC_HANDOFF_SHARE.to_owned(), body: self.encode()? })
    }

    /// `Ok(None)` for pushes on unrelated topics.
    pub fn from_push(push: &Push) -> Result<Option<Self>, ProtocolError> {
        if push.topic != TOPIC_HANDOFF_SHARE {
            return Ok(None);
        }
        Ok(Some(Self::decode(&push.body)?))
    }
}

fn validate_file(f: &SharedFile) -> Result<(), ProtocolError> {
    if !is_safe_share_name(&f.name) {
        return Err(ProtocolError::Malformed("invalid shared file name"));
    }
    if f.mime.chars().any(|c| c.is_control()) {
        return Err(ProtocolError::Malformed("invalid shared file mime"));
    }
    if f.size_bytes > MAX_SHARE_FILE_BYTES {
        return Err(ProtocolError::Malformed("shared file too large"));
    }
    Ok(())
}

/// `handoff.read_shared` request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadSharedRequest {
    pub share_id: u64,
    pub index: u16,
    pub offset: u64,
    pub length: u32,
}

impl ReadSharedRequest {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        self.validate()?;
        let mut out = Vec::with_capacity(22);
        out.extend_from_slice(&self.share_id.to_le_bytes());
        out.extend_from_slice(&self.index.to_le_bytes());
        out.extend_from_slice(&self.offset.to_le_bytes());
        out.extend_from_slice(&self.length.to_le_bytes());
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let req = Self { share_id: r.u64()?, index: r.u16()?, offset: r.u64()?, length: r.u32()? };
        r.finish_lenient();
        req.validate()?;
        Ok(req)
    }

    fn validate(&self) -> Result<(), ProtocolError> {
        if self.share_id == 0 || self.length == 0 || self.length > MAX_SHARE_READ_CHUNK {
            return Err(ProtocolError::Malformed("invalid read_shared request"));
        }
        Ok(())
    }
}

pub fn encode_release_shared(share_id: u64) -> Vec<u8> {
    share_id.to_le_bytes().to_vec()
}

pub fn decode_release_shared(body: &[u8]) -> Result<u64, ProtocolError> {
    let mut r = Reader::new(body);
    let id = r.u64()?;
    r.finish_lenient();
    if id == 0 {
        return Err(ProtocolError::Malformed("empty share id"));
    }
    Ok(id)
}

pub fn encode_open_url(url: &str) -> Result<Vec<u8>, ProtocolError> {
    if !is_allowed_share_url(url) {
        return Err(ProtocolError::Malformed("url scheme not allowed"));
    }
    let mut out = Vec::with_capacity(2 + url.len());
    put_string(&mut out, url, MAX_SHARE_URL_LEN)?;
    Ok(out)
}

pub fn decode_open_url(body: &[u8]) -> Result<String, ProtocolError> {
    let mut r = Reader::new(body);
    let url = r.string(MAX_SHARE_URL_LEN)?;
    r.finish_lenient();
    if !is_allowed_share_url(&url) {
        return Err(ProtocolError::Malformed("url scheme not allowed"));
    }
    Ok(url)
}

pub fn encode_open_file(vfs_path: &str) -> Result<Vec<u8>, ProtocolError> {
    if !is_open_file_path(vfs_path) {
        return Err(ProtocolError::Malformed("open_file path outside the Conduit download folder"));
    }
    let mut out = Vec::with_capacity(2 + vfs_path.len());
    put_string(&mut out, vfs_path, MAX_OPEN_FILE_PATH_LEN)?;
    Ok(out)
}

pub fn decode_open_file(body: &[u8]) -> Result<String, ProtocolError> {
    let mut r = Reader::new(body);
    let path = r.string(MAX_OPEN_FILE_PATH_LEN)?;
    r.finish_lenient();
    if !is_open_file_path(&path) {
        return Err(ProtocolError::Malformed("open_file path outside the Conduit download folder"));
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn files_event() -> ShareEvent {
        ShareEvent {
            share_id: 0x0102_0304_0506_0708,
            content: ShareContent::Files(vec![
                SharedFile { name: "IMG_0001.jpg".into(), mime: "image/jpeg".into(), size_bytes: 123_456 },
                SharedFile { name: "notes.txt".into(), mime: "text/plain".into(), size_bytes: 9 },
            ]),
        }
    }

    /// Shared with the Android `ShareCodecTest` so both codecs stay byte-identical.
    #[test]
    fn share_golden_bytes() {
        let bytes = files_event().encode().expect("encode");
        let golden = include_str!("../testdata/share_files.hex").trim();
        assert_eq!(hex(&bytes), golden);
        assert_eq!(ShareEvent::decode(&bytes).expect("decode"), files_event());
    }

    #[test]
    fn url_text_clipboard_roundtrip() {
        for content in [
            ShareContent::Url("https://example.com/a?b=c#d".into()),
            ShareContent::Text("hello\nworld".into()),
            ShareContent::Clipboard("секрет".into()),
        ] {
            let ev = ShareEvent { share_id: 5, content };
            let push = ev.to_push().expect("push");
            assert_eq!(ShareEvent::from_push(&push).expect("decode"), Some(ev));
        }
        let other = Push { topic: "handoff.screenshot".into(), body: vec![] };
        assert_eq!(ShareEvent::from_push(&other).expect("other"), None);
    }

    #[test]
    fn url_allowlist() {
        for ok in ["http://a.b", "https://example.com/x?y=1", "HTTPS://EXAMPLE.COM", "http://10.0.0.1:8080/p"] {
            assert!(is_allowed_share_url(ok), "{ok}");
        }
        for bad in [
            "",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "intent://x#Intent;end",
            "content://media/1",
            "ftp://example.com",
            "data:text/html,hi",
            "https://",
            "http:///path",
            "https://exa mple.com",
            "https://example.com/\n",
            "//example.com",
            "example.com",
            " https://example.com",
        ] {
            assert!(!is_allowed_share_url(bad), "{bad:?}");
        }
        assert!(!is_allowed_share_url(&format!("https://a.b/{}", "x".repeat(MAX_SHARE_URL_LEN))));
    }

    #[test]
    fn rejects_invalid_events() {
        let bad: Vec<ShareEvent> = vec![
            ShareEvent { share_id: 0, content: ShareContent::Text("x".into()) },
            ShareEvent { share_id: 1, content: ShareContent::Url("javascript:1".into()) },
            ShareEvent { share_id: 1, content: ShareContent::Text(String::new()) },
            ShareEvent { share_id: 1, content: ShareContent::Text("x".repeat(MAX_SHARE_TEXT_BYTES + 1)) },
            ShareEvent { share_id: 1, content: ShareContent::Files(vec![]) },
            ShareEvent {
                share_id: 1,
                content: ShareContent::Files(vec![SharedFile { name: "../x".into(), mime: "a/b".into(), size_bytes: 1 }]),
            },
            ShareEvent {
                share_id: 1,
                content: ShareContent::Files(vec![SharedFile { name: "..".into(), mime: "a/b".into(), size_bytes: 1 }]),
            },
            ShareEvent {
                share_id: 1,
                content: ShareContent::Files(vec![SharedFile {
                    name: "a.bin".into(),
                    mime: "a/b".into(),
                    size_bytes: MAX_SHARE_FILE_BYTES + 1,
                }]),
            },
        ];
        for ev in bad {
            assert!(ev.encode().is_err(), "{ev:?}");
        }
        let good = files_event().encode().expect("encode");
        let mut trailing = good.clone();
        trailing.push(0xAA);
        assert_eq!(ShareEvent::decode(&trailing).expect("tail ignored"), files_event());
        assert!(ShareEvent::decode(&good[..good.len() - 1]).is_err());
        let mut unknown = good;
        unknown[8] = 9;
        assert!(ShareEvent::decode(&unknown).is_err());
    }

    #[test]
    fn read_shared_and_release_bodies() {
        let req = ReadSharedRequest { share_id: 7, index: 2, offset: 1 << 33, length: 65_536 };
        assert_eq!(ReadSharedRequest::decode(&req.encode().expect("enc")).expect("dec"), req);
        assert!(ReadSharedRequest { length: 0, ..req }.encode().is_err());
        assert!(ReadSharedRequest { length: MAX_SHARE_READ_CHUNK + 1, ..req }.encode().is_err());
        assert!(ReadSharedRequest { share_id: 0, ..req }.encode().is_err());
        assert_eq!(decode_release_shared(&encode_release_shared(9)).expect("dec"), 9);
        assert!(decode_release_shared(&[0; 8]).is_err());
        assert!(decode_release_shared(&[1]).is_err());
    }

    #[test]
    fn open_bodies_enforce_allowlists() {
        let body = encode_open_url("https://example.com").expect("enc");
        assert_eq!(decode_open_url(&body).expect("dec"), "https://example.com");
        assert!(encode_open_url("file:///etc/hosts").is_err());
        let mut raw = Vec::new();
        put_string(&mut raw, "javascript:alert(1)", 64).expect("put");
        assert!(decode_open_url(&raw).is_err());

        let ok = encode_open_file("/Download/Conduit/a.pdf").expect("enc");
        assert_eq!(decode_open_file(&ok).expect("dec"), "/Download/Conduit/a.pdf");
        for bad in [
            "/Download/Conduit/",
            "/Download/Conduit/../x",
            "/Download/Conduit//x",
            "/Download/Other/x",
            "/sdcard/Download/Conduit/x",
            "/Download/Conduit/a/",
            "Download/Conduit/x",
        ] {
            assert!(encode_open_file(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn debug_never_contains_private_content() {
        let ev = ShareEvent { share_id: 1, content: ShareContent::Url("https://secret.example/token".into()) };
        let s = format!("{ev:?} {:?}", files_event());
        assert!(!s.contains("secret") && !s.contains("IMG_0001") && !s.contains("notes"), "{s}");
    }
}

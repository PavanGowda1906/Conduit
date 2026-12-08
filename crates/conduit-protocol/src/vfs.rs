//! File-system (`vfs.*`) and media (`media.*`) payloads (Slice 3).
//!
//! Little-endian; `str` = `u16` length + UTF-8; `bytes` = `u32` length + raw; `bool` = `u8` 0/1.
//! Paths are *virtual*: `/` is the phone's shared storage root (`/storage/emulated/0`).
//!
//! ```text
//! FileEntry        path str | name str | is_dir bool | size u64 | mtime_ms i64 | mime str
//! StorageSummary   total u64 | used u64 | free u64 | all_files_access bool
//!
//! vfs.list           path str | offset u32 | limit u32      -> count u32 | FileEntry*count | has_more bool
//! vfs.stat           path str                               -> FileEntry
//! vfs.read           path str | offset u64 | length u32     -> total_size u64 | eof bool | data bytes
//! vfs.write_open     path str | expected_size u64 | overwrite bool -> write_id u32
//! vfs.write_chunk    write_id u32 | offset u64 | data bytes -> (empty)
//! vfs.write_commit   write_id u32                           -> FileEntry
//! vfs.write_abort    write_id u32                           -> (empty)
//! vfs.mkdir          path str                               -> (empty)
//! vfs.rename         from str | to str | overwrite bool     -> (empty)
//! vfs.delete         path str | recursive bool              -> (empty)
//! vfs.storage_summary (empty)                               -> StorageSummary
//! media.query        category u8 | search str | offset u32 | limit u32 -> total u32 | count u32 | FileEntry*count
//! media.thumb        path str | max_px u16                  -> mime str | data bytes
//! vfs.search         root str | query str | limit u32       -> count u32 | FileEntry*count | truncated bool
//! ```
//!
//! `expected_size == 0` means "unknown" (e.g. a chunked upload).
//!
//! `vfs.search` walks the tree under `root` on the phone and returns entries whose name contains
//! `query` (case-insensitive), shallower folders first. Its reply has the `vfs.list` page layout;
//! the trailing bool means the phone stopped early (result cap, size cap or time budget). A phone
//! app that predates it answers `404`.

use crate::error::ProtocolError;
use crate::wire::{put_bytes, put_string, Reader};

pub const METHOD_VFS_LIST: &str = "vfs.list";
pub const METHOD_VFS_STAT: &str = "vfs.stat";
pub const METHOD_VFS_READ: &str = "vfs.read";
pub const METHOD_VFS_WRITE_OPEN: &str = "vfs.write_open";
pub const METHOD_VFS_WRITE_CHUNK: &str = "vfs.write_chunk";
pub const METHOD_VFS_WRITE_COMMIT: &str = "vfs.write_commit";
pub const METHOD_VFS_WRITE_ABORT: &str = "vfs.write_abort";
pub const METHOD_VFS_MKDIR: &str = "vfs.mkdir";
pub const METHOD_VFS_RENAME: &str = "vfs.rename";
pub const METHOD_VFS_DELETE: &str = "vfs.delete";
pub const METHOD_VFS_STORAGE_SUMMARY: &str = "vfs.storage_summary";
pub const METHOD_MEDIA_QUERY: &str = "media.query";
pub const METHOD_MEDIA_THUMB: &str = "media.thumb";
pub const METHOD_VFS_SEARCH: &str = "vfs.search";

pub const MAX_PATH_LEN: usize = 4096;
pub const MAX_FILE_NAME_LEN: usize = 1024;
pub const MAX_MIME_LEN: usize = 255;
pub const MAX_SEARCH_LEN: usize = 256;
/// Per-RPC data cap for reads and write chunks: small enough that pings and notification pushes
/// interleave with bulk transfers without noticeable latency.
pub const MAX_CHUNK: usize = 256 * 1024;
/// Upper bound on entries in one `vfs.list` / `media.query` page.
pub const MAX_PAGE_LIMIT: u32 = 1000;
/// Upper bound on entries in one `vfs.search` reply.
pub const MAX_SEARCH_RESULTS: u32 = 500;
pub const MAX_THUMB_PX: u16 = 256;
pub const MAX_THUMB_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime_ms: i64,
    pub mime: String,
}

impl FileEntry {
    fn encode_into(&self, out: &mut Vec<u8>) -> Result<(), ProtocolError> {
        put_string(out, &self.path, MAX_PATH_LEN)?;
        put_string(out, &self.name, MAX_FILE_NAME_LEN)?;
        out.push(u8::from(self.is_dir));
        out.extend_from_slice(&self.size.to_le_bytes());
        out.extend_from_slice(&self.mtime_ms.to_le_bytes());
        put_string(out, &self.mime, MAX_MIME_LEN)
    }

    fn decode_from(r: &mut Reader<'_>) -> Result<Self, ProtocolError> {
        let e = Self {
            path: r.string(MAX_PATH_LEN)?,
            name: r.string(MAX_FILE_NAME_LEN)?,
            is_dir: r.bool()?,
            size: r.u64()?,
            mtime_ms: r.i64()?,
            mime: r.string(MAX_MIME_LEN)?,
        };
        if !e.path.starts_with('/') {
            return Err(ProtocolError::Malformed("entry path must be absolute"));
        }
        Ok(e)
    }

    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut out = Vec::with_capacity(32 + self.path.len() + self.name.len() + self.mime.len());
        self.encode_into(&mut out)?;
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let e = Self::decode_from(&mut r)?;
        r.finish_lenient();
        Ok(e)
    }
}

fn encode_entries(out: &mut Vec<u8>, entries: &[FileEntry]) -> Result<(), ProtocolError> {
    if entries.len() > MAX_PAGE_LIMIT as usize {
        return Err(ProtocolError::Malformed("too many entries"));
    }
    out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for e in entries {
        e.encode_into(out)?;
    }
    Ok(())
}

fn decode_entries(r: &mut Reader<'_>) -> Result<Vec<FileEntry>, ProtocolError> {
    let n = r.u32()?;
    if n > MAX_PAGE_LIMIT {
        return Err(ProtocolError::Malformed("too many entries"));
    }
    (0..n).map(|_| FileEntry::decode_from(r)).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StorageSummary {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub free_bytes: u64,
    pub all_files_access: bool,
}

impl StorageSummary {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(25);
        out.extend_from_slice(&self.total_bytes.to_le_bytes());
        out.extend_from_slice(&self.used_bytes.to_le_bytes());
        out.extend_from_slice(&self.free_bytes.to_le_bytes());
        out.push(u8::from(self.all_files_access));
        out
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let s = Self {
            total_bytes: r.u64()?,
            used_bytes: r.u64()?,
            free_bytes: r.u64()?,
            all_files_access: r.bool()?,
        };
        r.finish_lenient();
        Ok(s)
    }
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaCategory {
    Recent = 0,
    Images = 1,
    Videos = 2,
    Audio = 3,
    Documents = 4,
    WhatsApp = 5,
    Downloads = 6,
}

impl TryFrom<u8> for MediaCategory {
    type Error = ProtocolError;
    fn try_from(v: u8) -> Result<Self, ProtocolError> {
        Ok(match v {
            0 => Self::Recent,
            1 => Self::Images,
            2 => Self::Videos,
            3 => Self::Audio,
            4 => Self::Documents,
            5 => Self::WhatsApp,
            6 => Self::Downloads,
            _ => return Err(ProtocolError::Malformed("unknown media category")),
        })
    }
}

// ---- requests ---------------------------------------------------------------------------------

fn check_path(p: &str) -> Result<(), ProtocolError> {
    if !p.starts_with('/') {
        return Err(ProtocolError::Malformed("path must be absolute"));
    }
    Ok(())
}

fn read_path(r: &mut Reader<'_>) -> Result<String, ProtocolError> {
    let p = r.string(MAX_PATH_LEN)?;
    check_path(&p)?;
    Ok(p)
}

/// Body for `vfs.stat` and `vfs.mkdir`.
pub fn encode_path_request(path: &str) -> Result<Vec<u8>, ProtocolError> {
    check_path(path)?;
    let mut out = Vec::with_capacity(2 + path.len());
    put_string(&mut out, path, MAX_PATH_LEN)?;
    Ok(out)
}

pub fn decode_path_request(buf: &[u8]) -> Result<String, ProtocolError> {
    let mut r = Reader::new(buf);
    let p = read_path(&mut r)?;
    r.finish_lenient();
    Ok(p)
}

/// Body for `vfs.write_commit` / `vfs.write_abort` requests and the `vfs.write_open` response.
pub fn encode_write_id(id: u32) -> Vec<u8> {
    id.to_le_bytes().to_vec()
}

pub fn decode_write_id(buf: &[u8]) -> Result<u32, ProtocolError> {
    let mut r = Reader::new(buf);
    let id = r.u32()?;
    r.finish_lenient();
    Ok(id)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListRequest {
    pub path: String,
    pub offset: u32,
    pub limit: u32,
}

impl ListRequest {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut out = encode_path_request(&self.path)?;
        out.extend_from_slice(&self.offset.to_le_bytes());
        out.extend_from_slice(&self.limit.to_le_bytes());
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let v = Self { path: read_path(&mut r)?, offset: r.u32()?, limit: r.u32()? };
        r.finish_lenient();
        Ok(v)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ListPage {
    pub entries: Vec<FileEntry>,
    pub has_more: bool,
}

impl ListPage {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut out = Vec::new();
        encode_entries(&mut out, &self.entries)?;
        out.push(u8::from(self.has_more));
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let v = Self { entries: decode_entries(&mut r)?, has_more: r.bool()? };
        r.finish_lenient();
        Ok(v)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadRequest {
    pub path: String,
    pub offset: u64,
    pub length: u32,
}

impl ReadRequest {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        if self.length as usize > MAX_CHUNK {
            return Err(ProtocolError::Malformed("read length over chunk cap"));
        }
        let mut out = encode_path_request(&self.path)?;
        out.extend_from_slice(&self.offset.to_le_bytes());
        out.extend_from_slice(&self.length.to_le_bytes());
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let v = Self { path: read_path(&mut r)?, offset: r.u64()?, length: r.u32()? };
        r.finish_lenient();
        if v.length as usize > MAX_CHUNK {
            return Err(ProtocolError::Malformed("read length over chunk cap"));
        }
        Ok(v)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadChunk {
    pub total_size: u64,
    pub eof: bool,
    pub data: Vec<u8>,
}

impl ReadChunk {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut out = Vec::with_capacity(13 + self.data.len());
        out.extend_from_slice(&self.total_size.to_le_bytes());
        out.push(u8::from(self.eof));
        put_bytes(&mut out, &self.data, MAX_CHUNK)?;
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let v = Self { total_size: r.u64()?, eof: r.bool()?, data: r.bytes(MAX_CHUNK)?.to_vec() };
        r.finish_lenient();
        Ok(v)
    }

    /// Like [`Self::decode`], but takes the response body and keeps its buffer for `data`
    /// (the 13-byte prefix is moved out in place; no second allocation).
    pub fn decode_owned(mut buf: Vec<u8>) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(&buf);
        let total_size = r.u64()?;
        let eof = r.bool()?;
        let len = r.bytes(MAX_CHUNK)?.len();
        // A newer phone's tail follows the data: keep it out of `data`.
        let end = buf.len() - r.rest_len();
        r.finish_lenient();
        buf.truncate(end);
        buf.drain(..end - len);
        Ok(Self { total_size, eof, data: buf })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteOpenRequest {
    pub path: String,
    pub expected_size: u64,
    pub overwrite: bool,
}

impl WriteOpenRequest {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut out = encode_path_request(&self.path)?;
        out.extend_from_slice(&self.expected_size.to_le_bytes());
        out.push(u8::from(self.overwrite));
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let v = Self { path: read_path(&mut r)?, expected_size: r.u64()?, overwrite: r.bool()? };
        r.finish_lenient();
        Ok(v)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteChunkRequest {
    pub write_id: u32,
    pub offset: u64,
    pub data: Vec<u8>,
}

impl WriteChunkRequest {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        Self::encode_parts(self.write_id, self.offset, &self.data)
    }

    /// Encodes without taking ownership of `data`.
    pub fn encode_parts(write_id: u32, offset: u64, data: &[u8]) -> Result<Vec<u8>, ProtocolError> {
        let mut out = Vec::with_capacity(16 + data.len());
        out.extend_from_slice(&write_id.to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        put_bytes(&mut out, data, MAX_CHUNK)?;
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let v = Self { write_id: r.u32()?, offset: r.u64()?, data: r.bytes(MAX_CHUNK)?.to_vec() };
        r.finish_lenient();
        Ok(v)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameRequest {
    pub from: String,
    pub to: String,
    pub overwrite: bool,
}

impl RenameRequest {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut out = encode_path_request(&self.from)?;
        out.extend_from_slice(&encode_path_request(&self.to)?);
        out.push(u8::from(self.overwrite));
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let v = Self { from: read_path(&mut r)?, to: read_path(&mut r)?, overwrite: r.bool()? };
        r.finish_lenient();
        Ok(v)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeleteRequest {
    pub path: String,
    pub recursive: bool,
}

impl DeleteRequest {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut out = encode_path_request(&self.path)?;
        out.push(u8::from(self.recursive));
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let v = Self { path: read_path(&mut r)?, recursive: r.bool()? };
        r.finish_lenient();
        Ok(v)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaQueryRequest {
    pub category: MediaCategory,
    pub search: String,
    pub offset: u32,
    pub limit: u32,
}

impl MediaQueryRequest {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut out = vec![self.category as u8];
        put_string(&mut out, &self.search, MAX_SEARCH_LEN)?;
        out.extend_from_slice(&self.offset.to_le_bytes());
        out.extend_from_slice(&self.limit.to_le_bytes());
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let v = Self {
            category: MediaCategory::try_from(r.u8()?)?,
            search: r.string(MAX_SEARCH_LEN)?,
            offset: r.u32()?,
            limit: r.u32()?,
        };
        r.finish_lenient();
        Ok(v)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MediaPage {
    pub entries: Vec<FileEntry>,
    pub total_count: u32,
}

impl MediaPage {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut out = self.total_count.to_le_bytes().to_vec();
        encode_entries(&mut out, &self.entries)?;
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let total_count = r.u32()?;
        let v = Self { entries: decode_entries(&mut r)?, total_count };
        r.finish_lenient();
        Ok(v)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchRequest {
    pub root: String,
    pub query: String,
    pub limit: u32,
}

fn check_query(q: &str) -> Result<(), ProtocolError> {
    if q.trim().is_empty() {
        return Err(ProtocolError::Malformed("empty search query"));
    }
    Ok(())
}

impl SearchRequest {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        check_query(&self.query)?;
        let mut out = encode_path_request(&self.root)?;
        put_string(&mut out, &self.query, MAX_SEARCH_LEN)?;
        out.extend_from_slice(&self.limit.to_le_bytes());
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let v = Self { root: read_path(&mut r)?, query: r.string(MAX_SEARCH_LEN)?, limit: r.u32()? };
        r.finish_lenient();
        check_query(&v.query)?;
        Ok(v)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThumbRequest {
    pub path: String,
    pub max_px: u16,
}

impl ThumbRequest {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut out = encode_path_request(&self.path)?;
        out.extend_from_slice(&self.max_px.to_le_bytes());
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let v = Self { path: read_path(&mut r)?, max_px: r.u16()? };
        r.finish_lenient();
        Ok(v)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thumbnail {
    pub mime: String,
    pub data: Vec<u8>,
}

impl Thumbnail {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut out = Vec::with_capacity(8 + self.data.len());
        put_string(&mut out, &self.mime, MAX_MIME_LEN)?;
        put_bytes(&mut out, &self.data, MAX_THUMB_BYTES)?;
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let v = Self { mime: r.string(MAX_MIME_LEN)?, data: r.bytes(MAX_THUMB_BYTES)?.to_vec() };
        r.finish_lenient();
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry() -> FileEntry {
        FileEntry {
            path: "/DCIM/Camera/IMG_0001.jpg".into(),
            name: "IMG_0001.jpg".into(),
            is_dir: false,
            size: 3_456_789,
            mtime_ms: 1_700_000_000_123,
            mime: "image/jpeg".into(),
        }
    }

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    /// Shared with the Android `VfsCodecTest`.
    #[test]
    fn file_entry_golden_bytes() {
        let bytes = entry().encode().expect("encode");
        let golden = include_str!("../testdata/file_entry.hex").trim();
        assert_eq!(hex(&bytes), golden);
        assert_eq!(FileEntry::decode(&bytes).expect("decode"), entry());
    }

    #[test]
    fn requests_roundtrip() {
        let l = ListRequest { path: "/DCIM".into(), offset: 10, limit: 200 };
        assert_eq!(ListRequest::decode(&l.encode().expect("e")).expect("d"), l);
        let r = ReadRequest { path: "/a".into(), offset: 1 << 40, length: MAX_CHUNK as u32 };
        assert_eq!(ReadRequest::decode(&r.encode().expect("e")).expect("d"), r);
        let w = WriteOpenRequest { path: "/a".into(), expected_size: 5, overwrite: true };
        assert_eq!(WriteOpenRequest::decode(&w.encode().expect("e")).expect("d"), w);
        let c = WriteChunkRequest { write_id: 7, offset: 3, data: vec![1, 2, 3] };
        assert_eq!(WriteChunkRequest::decode(&c.encode().expect("e")).expect("d"), c);
        let m = RenameRequest { from: "/a".into(), to: "/b c".into(), overwrite: false };
        assert_eq!(RenameRequest::decode(&m.encode().expect("e")).expect("d"), m);
        let d = DeleteRequest { path: "/a".into(), recursive: true };
        assert_eq!(DeleteRequest::decode(&d.encode().expect("e")).expect("d"), d);
        let q = MediaQueryRequest { category: MediaCategory::WhatsApp, search: "img".into(), offset: 0, limit: 50 };
        assert_eq!(MediaQueryRequest::decode(&q.encode().expect("e")).expect("d"), q);
        let t = ThumbRequest { path: "/a.jpg".into(), max_px: 256 };
        assert_eq!(ThumbRequest::decode(&t.encode().expect("e")).expect("d"), t);
        let s = SearchRequest { root: "/".into(), query: "Résumé".into(), limit: MAX_SEARCH_RESULTS };
        assert_eq!(SearchRequest::decode(&s.encode().expect("e")).expect("d"), s);
        assert_eq!(decode_path_request(&encode_path_request("/x").expect("e")).expect("d"), "/x");
        assert_eq!(decode_write_id(&encode_write_id(0xDEAD_BEEF)).expect("d"), 0xDEAD_BEEF);
    }

    #[test]
    fn responses_roundtrip() {
        let p = ListPage { entries: vec![entry(), entry()], has_more: true };
        assert_eq!(ListPage::decode(&p.encode().expect("e")).expect("d"), p);
        let c = ReadChunk { total_size: 10, eof: true, data: vec![9; 10] };
        assert_eq!(ReadChunk::decode(&c.encode().expect("e")).expect("d"), c);
        assert_eq!(ReadChunk::decode_owned(c.encode().expect("e")).expect("owned"), c);
        // R-16: a newer phone's tail is ignored and never leaks into `data`.
        let mut trailing = c.encode().expect("e");
        trailing.push(0xAA);
        assert_eq!(ReadChunk::decode_owned(trailing.clone()).expect("lenient"), c);
        assert_eq!(ReadChunk::decode(&trailing).expect("lenient"), c);
        assert!(ReadChunk::decode_owned(vec![0; 5]).is_err());
        let s = StorageSummary { total_bytes: 128 << 30, used_bytes: 100 << 30, free_bytes: 28 << 30, all_files_access: true };
        assert_eq!(s.encode().len(), 25);
        assert_eq!(StorageSummary::decode(&s.encode()).expect("d"), s);
        let m = MediaPage { entries: vec![entry()], total_count: 1234 };
        assert_eq!(MediaPage::decode(&m.encode().expect("e")).expect("d"), m);
        let t = Thumbnail { mime: "image/jpeg".into(), data: vec![0xFF, 0xD8] };
        assert_eq!(Thumbnail::decode(&t.encode().expect("e")).expect("d"), t);
    }

    #[test]
    fn enforces_caps_and_rejects_malformed() {
        let big = ReadRequest { path: "/a".into(), offset: 0, length: MAX_CHUNK as u32 + 1 };
        assert!(big.encode().is_err());
        let chunk = WriteChunkRequest { write_id: 1, offset: 0, data: vec![0; MAX_CHUNK + 1] };
        assert!(chunk.encode().is_err());
        let thumb = Thumbnail { mime: "image/jpeg".into(), data: vec![0; MAX_THUMB_BYTES + 1] };
        assert!(thumb.encode().is_err());
        assert!(encode_path_request("relative").is_err());
        assert!(decode_path_request(&[3, 0, b'a', b'b', b'c']).is_err(), "relative path on the wire");
        assert!(MediaQueryRequest::decode(&[9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]).is_err(), "bad category");
        assert!(ListPage::decode(&[0xFF, 0xFF, 0, 0, 0]).is_err(), "count over cap");
        let mut e = entry().encode().expect("e");
        e.push(0xAA);
        assert_eq!(FileEntry::decode(&e).expect("tail ignored"), entry(), "tail ignored");
        assert!(StorageSummary::decode(&[0; 24]).is_err(), "truncated");
        assert!(SearchRequest { root: "/".into(), query: "  ".into(), limit: 10 }.encode().is_err(), "blank query");
        assert!(SearchRequest { root: "rel".into(), query: "a".into(), limit: 10 }.encode().is_err(), "relative root");
        let long = SearchRequest { root: "/".into(), query: "x".repeat(MAX_SEARCH_LEN + 1), limit: 10 };
        assert!(long.encode().is_err(), "query over cap");
        // root "/" | query "" | limit 0: a blank query on the wire is refused too.
        assert!(SearchRequest::decode(&[1, 0, b'/', 0, 0, 0, 0, 0, 0]).is_err(), "blank query on the wire");
    }

    /// Shared with the Android `VfsCodecTest`.
    #[test]
    fn search_request_golden_bytes() {
        let s = SearchRequest { root: "/DCIM".into(), query: "img".into(), limit: 500 };
        assert_eq!(hex(&s.encode().expect("e")), "05002f4443494d0300696d67f4010000");
    }
}

//! Checks a finished camera recording before Conduit calls it saved (port of the file check in
//! CameraRecordingController.swift).
//!
//! scrcpy writes an MP4's index (`moov`) only when it exits cleanly on SIGINT; a killed session
//! leaves an `mdat` without one, which no player opens. MKV is playable when cut short, so it only
//! needs its EBML header. Only box headers are read (a few bytes per top-level box), never the
//! media itself, and nothing about the content is logged.

use conduit_scrcpy::config::RecordFormat;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// What the file on disk looks like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingCheck {
    /// The file was never created.
    Missing,
    /// Zero bytes: nothing was recorded.
    Empty,
    /// A complete container.
    Complete { bytes: u64 },
    /// Data was written but the container is not finished (MP4 without `moov`).
    Incomplete { bytes: u64 },
}

impl RecordingCheck {
    /// There is something to open.
    pub fn has_file(self) -> bool {
        matches!(self, RecordingCheck::Complete { .. } | RecordingCheck::Incomplete { .. })
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn is_playable(self) -> bool {
        matches!(self, RecordingCheck::Complete { .. })
    }
}

/// What to tell the user about a finished recording.
pub fn saved_line(path: &Path, check: RecordingCheck) -> String {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match check {
        RecordingCheck::Complete { bytes } => {
            format!("Saved {name} · {}", conduit_scrcpy::camera::format_live_size(bytes))
        }
        RecordingCheck::Incomplete { .. } => format!("{name} may be incomplete"),
        RecordingCheck::Missing | RecordingCheck::Empty => "Nothing was recorded".to_owned(),
    }
}

const EBML_MAGIC: [u8; 4] = [0x1A, 0x45, 0xDF, 0xA3];
/// Top-level boxes walked before giving up (a real file has a handful).
const MAX_BOXES: usize = 4096;

/// Checks the file at `path` as `format`.
pub fn check_file(path: &Path, format: RecordFormat) -> RecordingCheck {
    let Ok(mut f) = std::fs::File::open(path) else { return RecordingCheck::Missing };
    let bytes = f.metadata().map(|m| m.len()).unwrap_or(0);
    if bytes == 0 {
        return RecordingCheck::Empty;
    }
    let complete = match format {
        RecordFormat::Mp4 => mp4_has_moov(&mut f, bytes),
        RecordFormat::Mkv => mkv_has_header(&mut f),
    };
    if complete {
        RecordingCheck::Complete { bytes }
    } else {
        RecordingCheck::Incomplete { bytes }
    }
}

/// Walks the top-level ISO BMFF boxes looking for `moov`.
pub fn mp4_has_moov<R: Read + Seek>(r: &mut R, len: u64) -> bool {
    let mut pos = 0u64;
    for _ in 0..MAX_BOXES {
        if pos.checked_add(8).is_none_or(|end| end > len) {
            return false;
        }
        if r.seek(SeekFrom::Start(pos)).is_err() {
            return false;
        }
        let mut head = [0u8; 8];
        if r.read_exact(&mut head).is_err() {
            return false;
        }
        let size32 = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
        let kind = [head[4], head[5], head[6], head[7]];
        if &kind == b"moov" {
            return true;
        }
        let size = match size32 {
            0 => return false, // box runs to the end of the file: no moov after it
            1 => {
                let mut large = [0u8; 8];
                if r.read_exact(&mut large).is_err() {
                    return false;
                }
                u64::from_be_bytes(large)
            }
            n => u64::from(n),
        };
        if size < 8 {
            return false;
        }
        pos = match pos.checked_add(size) {
            Some(p) => p,
            None => return false,
        };
    }
    false
}

/// How long the recording at `path` says it is; `None` when it doesn't (an MKV, or one cut short).
pub fn seconds_of(path: &Path) -> Option<f64> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    mp4_seconds(&mut f, len)
}

/// The body of the first box called `kind` between `at` and `end`.
fn find_box<R: Read + Seek>(r: &mut R, mut at: u64, end: u64, kind: &[u8; 4]) -> Option<(u64, u64)> {
    for _ in 0..MAX_BOXES {
        if at.checked_add(8)? > end {
            return None;
        }
        r.seek(SeekFrom::Start(at)).ok()?;
        let mut head = [0u8; 8];
        r.read_exact(&mut head).ok()?;
        let (mut size, mut skip) = (u64::from(u32::from_be_bytes([head[0], head[1], head[2], head[3]])), 8);
        if size == 1 {
            let mut large = [0u8; 8];
            r.read_exact(&mut large).ok()?;
            (size, skip) = (u64::from_be_bytes(large), 16);
        }
        let next = at.checked_add(size).filter(|n| size >= skip && *n <= end)?;
        if head[4..] == kind[..] {
            return Some((at + skip, next));
        }
        at = next;
    }
    None
}

/// The length in the movie header of an MP4.
fn mp4_seconds<R: Read + Seek>(r: &mut R, len: u64) -> Option<f64> {
    let (at, end) = find_box(r, 0, len, b"moov")?;
    let (at, _) = find_box(r, at, end, b"mvhd")?;
    r.seek(SeekFrom::Start(at)).ok()?;
    let mut version = [0u8; 4];
    r.read_exact(&mut version).ok()?;
    // Made and changed, then ticks a second and the length; the times are longer in version 1.
    let mut b = [0u8; 28];
    let long = version[0] == 1;
    r.read_exact(&mut b[..if long { 28 } else { 16 }]).ok()?;
    let short = |i: usize| u64::from(u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]));
    let (scale, ticks) = if long { (short(16), (short(20) << 32) | short(24)) } else { (short(8), short(12)) };
    (scale > 0 && ticks > 0).then(|| ticks as f64 / scale as f64)
}

pub fn mkv_has_header<R: Read>(r: &mut R) -> bool {
    let mut magic = [0u8; 4];
    r.read_exact(&mut magic).is_ok() && magic == EBML_MAGIC
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn boxed(kind: &[u8; 4], body: usize) -> Vec<u8> {
        let mut v = ((body + 8) as u32).to_be_bytes().to_vec();
        v.extend_from_slice(kind);
        v.extend(std::iter::repeat_n(0u8, body));
        v
    }

    #[test]
    fn mp4_with_moov_is_complete() {
        let mut data = boxed(b"ftyp", 16);
        data.extend(boxed(b"mdat", 100));
        data.extend(boxed(b"moov", 20));
        let len = data.len() as u64;
        assert!(mp4_has_moov(&mut Cursor::new(data), len));
    }

    #[test]
    fn mp4_without_moov_or_truncated_is_incomplete() {
        let mut data = boxed(b"ftyp", 16);
        data.extend(boxed(b"mdat", 100));
        let len = data.len() as u64;
        assert!(!mp4_has_moov(&mut Cursor::new(data.clone()), len));
        // mdat claims more bytes than exist (killed mid-write).
        let mut cut = boxed(b"ftyp", 16);
        cut.extend_from_slice(&1000u32.to_be_bytes());
        cut.extend_from_slice(b"mdat");
        cut.extend(std::iter::repeat_n(0u8, 10));
        let len = cut.len() as u64;
        assert!(!mp4_has_moov(&mut Cursor::new(cut), len));
        // A zero-size box and a size below the header both stop the walk.
        let mut zero = boxed(b"ftyp", 8);
        zero.extend_from_slice(&0u32.to_be_bytes());
        zero.extend_from_slice(b"mdat");
        let len = zero.len() as u64;
        assert!(!mp4_has_moov(&mut Cursor::new(zero), len));
        let mut tiny = 4u32.to_be_bytes().to_vec();
        tiny.extend_from_slice(b"ftyp");
        assert!(!mp4_has_moov(&mut Cursor::new(tiny), 8));
    }

    #[test]
    fn mp4_large_size_boxes_are_followed() {
        let mut data = 1u32.to_be_bytes().to_vec();
        data.extend_from_slice(b"mdat");
        data.extend_from_slice(&24u64.to_be_bytes());
        data.extend(std::iter::repeat_n(0u8, 8));
        data.extend(boxed(b"moov", 4));
        let len = data.len() as u64;
        assert!(mp4_has_moov(&mut Cursor::new(data), len));
    }

    #[test]
    fn mp4_tells_how_long_it_is() {
        let file = |mvhd: &[u8]| {
            let mut head = boxed(b"mvhd", 0);
            head.extend_from_slice(mvhd);
            let n = head.len() as u32;
            head[..4].copy_from_slice(&n.to_be_bytes());
            let mut moov = boxed(b"free", 4);
            moov.extend(head);
            let mut data = boxed(b"ftyp", 16);
            data.extend(((moov.len() + 8) as u32).to_be_bytes());
            data.extend_from_slice(b"moov");
            data.extend(moov);
            data
        };
        let read = |d: Vec<u8>| {
            let len = d.len() as u64;
            mp4_seconds(&mut Cursor::new(d), len)
        };
        let mut v0 = vec![0u8; 12];
        v0.extend(1000u32.to_be_bytes());
        v0.extend(83_500u32.to_be_bytes());
        assert_eq!(read(file(&v0)), Some(83.5));
        let mut v1 = vec![1, 0, 0, 0];
        v1.extend([0u8; 16]);
        v1.extend(90_000u32.to_be_bytes());
        v1.extend(180_000u64.to_be_bytes());
        assert_eq!(read(file(&v1)), Some(2.0));
        // Written in pieces: the header has no length. Cut short, or no index: nothing either.
        v0[16..].fill(0);
        assert_eq!(read(file(&v0)), None);
        assert_eq!(read(file(&v1[..10])), None);
        assert_eq!(read(boxed(b"mdat", 40)), None);
    }

    #[test]
    fn mkv_needs_the_ebml_magic() {
        assert!(mkv_has_header(&mut Cursor::new(vec![0x1A, 0x45, 0xDF, 0xA3, 1, 2])));
        assert!(!mkv_has_header(&mut Cursor::new(vec![0, 0, 0, 0])));
        assert!(!mkv_has_header(&mut Cursor::new(vec![0x1A])));
    }

    #[test]
    fn files_on_disk() {
        let dir = std::env::temp_dir().join(format!("conduit-rec-check-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let missing = dir.join("none.mp4");
        assert_eq!(check_file(&missing, RecordFormat::Mp4), RecordingCheck::Missing);
        let empty = dir.join("empty.mp4");
        std::fs::write(&empty, b"").expect("write");
        assert_eq!(check_file(&empty, RecordFormat::Mp4), RecordingCheck::Empty);
        let good = dir.join("good.mkv");
        std::fs::write(&good, [0x1A, 0x45, 0xDF, 0xA3, 0, 0]).expect("write");
        assert_eq!(check_file(&good, RecordFormat::Mkv), RecordingCheck::Complete { bytes: 6 });
        let bad = dir.join("bad.mp4");
        std::fs::write(&bad, boxed(b"mdat", 4)).expect("write");
        assert!(!check_file(&bad, RecordFormat::Mp4).is_playable());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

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

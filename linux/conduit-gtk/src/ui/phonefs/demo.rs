//! Sample content (`CONDUIT_DEMO=1` only; every name reads as a sample).

use super::*;
use conduit_ffi::{ActiveTransferItem, StorageInfo, TransferDirection, TransferItem, TransferState};

pub(crate) const DEMO_COUNTS: [u32; 4] = [4812, 213, 96, 340];

/// Entries in each of the sample [`PLACES`].
pub(crate) const DEMO_PLACE_COUNTS: [usize; 6] = [1286, 64, 31, 412, 96, 18];

/// 18 Dec 2026, 21:00 UTC.
pub(crate) const DEMO_NOW_MS: i64 = 1_797_620_400_000;

pub(crate) fn demo_storage() -> StorageInfo {
    StorageInfo {
        total_bytes: 256_000_000_000,
        used_bytes: 168_400_000_000,
        free_bytes: 87_600_000_000,
        all_files_access: true,
    }
}

pub(crate) fn demo_item(dir: &str, name: &str, is_dir: bool, size: u64, age_min: i64, mime: &str) -> FileItem {
    FileItem {
        path: policy::join_path(dir, name),
        name: name.to_owned(),
        is_dir,
        size,
        mtime_ms: DEMO_NOW_MS - age_min * 60_000,
        mime: mime.to_owned(),
    }
}

pub(crate) fn demo_dir(path: &str) -> Vec<FileItem> {
    if path == "/" {
        let mut v: Vec<FileItem> = ["Android", "DCIM", "Documents", "Download", "Movies", "Music", "Pictures", "Recordings"]
            .iter()
            .enumerate()
            .map(|(i, n)| demo_item("/", n, true, 0, 90 * (i as i64 + 1), ""))
            .collect();
        v.push(demo_item("/", "Sample boarding pass.pdf", false, 412_000, 35, "application/pdf"));
        v.push(demo_item("/", "Sample notes.txt", false, 3_200, 260, "text/plain"));
        return v;
    }
    let mut v = vec![demo_item(path, "Sample folder", true, 0, 400, "")];
    v.extend(demo_media(MediaCategory::Recent).into_iter().map(|mut i| {
        i.path = policy::join_path(path, &i.name);
        i
    }));
    v
}

pub(crate) fn demo_media(cat: MediaCategory) -> Vec<FileItem> {
    let photos = (1..=12).map(|i| {
        demo_item("/DCIM/Camera", &format!("Sample photo {i:02}.jpg"), false, 2_400_000 + i * 173_000, i as i64 * 47, "image/jpeg")
    });
    let videos = (1..=3).map(|i| {
        demo_item("/DCIM/Camera", &format!("Sample clip {i:02}.mp4"), false, 48_000_000 * i, i as i64 * 300, "video/mp4")
    });
    let audio = [demo_item("/Recordings", "Sample voice note.m4a", false, 1_800_000, 600, "audio/mp4")];
    let docs = [
        demo_item("/Documents", "Sample report.pdf", false, 1_250_000, 120, "application/pdf"),
        demo_item("/Documents", "Sample budget.xlsx", false, 88_000, 900, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
        demo_item("/Download", "Sample archive.zip", false, 14_600_000, 1500, "application/zip"),
    ];
    match cat {
        MediaCategory::Images => photos.collect(),
        MediaCategory::Videos => videos.collect(),
        MediaCategory::Audio => audio.to_vec(),
        MediaCategory::Documents | MediaCategory::Downloads => docs.to_vec(),
        MediaCategory::WhatsApp => Vec::new(),
        MediaCategory::Recent => {
            let mut v: Vec<FileItem> = photos.take(6).chain(videos.take(1)).chain(docs).chain(audio).collect();
            v.sort_by_key(|i| std::cmp::Reverse(i.mtime_ms));
            v
        }
    }
}

pub(crate) fn demo_transfers() -> Vec<ActiveTransferItem> {
    let now = policy::now_ms();
    vec![
        ActiveTransferItem {
            id: 1,
            direction: TransferDirection::ToPhone,
            state: TransferState::Running,
            name: "Sample slides.pdf".to_owned(),
            total_bytes: 96_000_000,
            done_bytes: 59_500_000,
            started_ms: now - 1_600,
        },
        ActiveTransferItem {
            id: 2,
            direction: TransferDirection::ToMac,
            state: TransferState::Done,
            name: "Sample photo 03.jpg".to_owned(),
            total_bytes: 2_919_000,
            done_bytes: 2_919_000,
            started_ms: now - 9_000,
        },
    ]
}

pub(crate) fn demo_history() -> Vec<TransferItem> {
    let item = |direction, remote: &str, bytes, error: Option<&str>| TransferItem {
        direction,
        remote_path: remote.to_owned(),
        local_path: String::new(),
        bytes,
        timestamp_ms: DEMO_NOW_MS,
        succeeded: error.is_none(),
        error: error.map(str::to_owned),
    };
    vec![
        item(TransferDirection::ToMac, "/DCIM/Camera/Sample photo 03.jpg", 2_919_000, None),
        item(TransferDirection::ToPhone, "/Download/Sample report.pdf", 1_250_000, None),
        item(TransferDirection::ToMac, "/Movies/Sample clip 02.mp4", 0, Some("connection lost")),
    ]
}

/// A sample camera roll: three weeks of photos and clips in a few folders.
pub(crate) fn demo_photos() -> Vec<FileItem> {
    let mut v = Vec::new();
    let mut age = 25i64;
    for n in 1..=148i64 {
        // Bursts within a day, then a gap to another one.
        age += if n % 11 == 0 { 1_900 } else { 13 + n % 7 * 9 };
        v.push(match n % 13 {
            4 => demo_item("/DCIM/Camera", &format!("Sample clip {n:03}.mp4"), false, 21_000_000 + n as u64 * 90_000, age, "video/mp4"),
            7 | 9 => demo_item("/Pictures/Screenshots", &format!("Sample screenshot {n:03}.png"), false, 640_000 + n as u64 * 900, age, "image/png"),
            10 => demo_item("/Download", &format!("Sample picture {n:03}.jpg"), false, 910_000, age, "image/jpeg"),
            12 => demo_item("/Pictures/Holiday", &format!("Sample photo {n:03}.jpg"), false, 3_300_000, age, "image/jpeg"),
            _ => demo_item("/DCIM/Camera", &format!("Sample photo {n:03}.jpg"), false, 2_400_000 + n as u64 * 7_300, age, "image/jpeg"),
        });
    }
    v
}

//! What Quick Look and the Photos viewer show of a phone file: a picture, some text, or nothing
//! but its facts. Read into memory only, decoded off the main thread, never logged.

use super::*;
use conduit_ffi::ConduitClient;
use gtk::{gdk, gdk_pixbuf, prelude::*};
use std::sync::Arc;

/// The core reads at most this much of a file into memory.
pub(crate) const MAX_PICTURE: u64 = 16 * 1024 * 1024;
/// A picture is decoded no larger than this (longest edge).
const MAX_EDGE: i32 = 3072;
/// Text files up to this size are shown, and this much of them.
pub(crate) const MAX_TEXT: u64 = 1024 * 1024;
const TEXT_SHOWN: usize = 48 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PreviewKind {
    Picture,
    Text,
    /// Its icon and facts are all there is to show.
    Facts,
}

/// Endings of text files, whatever the phone makes of their type (the Mac's list). All of them are
/// shown as plain text: nothing in them runs or loads anything.
const TEXT_ENDINGS: [&str; 31] = [
    "txt", "text", "log", "md", "csv", "tsv", "json", "xml", "yml", "yaml", "ini", "cfg", "conf", "srt", "vtt", "html", "htm",
    "xhtml", "css", "js", "ts", "sh", "py", "java", "kt", "c", "h", "cpp", "rs", "swift", "sql",
];

/// Decided from the type, the name and the size alone (pure).
pub(crate) fn preview_kind(i: &FileItem) -> PreviewKind {
    let m = i.mime.as_str();
    let ending = split_name(&i.name).1.trim_start_matches('.').to_lowercase();
    let media = ["image/", "video/", "audio/"].iter().any(|k| m.starts_with(k));
    let text = m.starts_with("text/")
        || matches!(m, "application/json" | "application/xml" | "application/javascript" | "application/x-sh")
        || (!media && TEXT_ENDINGS.contains(&ending.as_str()));
    if i.is_dir || i.size == 0 {
        PreviewKind::Facts
    } else if m.starts_with("image/") && m != "image/svg+xml" && i.size <= MAX_PICTURE {
        PreviewKind::Picture
    } else if text && i.size <= MAX_TEXT {
        PreviewKind::Text
    } else {
        PreviewKind::Facts
    }
}

/// `PDF document`, `JPEG image`, `Folder` (pure).
pub(crate) fn kind_text(i: &FileItem) -> String {
    if i.is_dir {
        return "Folder".to_owned();
    }
    let m = i.mime.as_str();
    let ext = split_name(&i.name).1.trim_start_matches('.').to_uppercase();
    let named = |what: &str| if ext.is_empty() || ext.len() > 5 { capital(what) } else { format!("{ext} {what}") };
    if m.starts_with("image/") {
        named("image")
    } else if m.starts_with("video/") {
        named("video")
    } else if m.starts_with("audio/") {
        named("audio")
    } else if m == "application/vnd.android.package-archive" {
        "Android app".to_owned()
    } else if m == "text/plain" {
        "Plain text".to_owned()
    } else if m.contains("zip") || m.contains("tar") || m.contains("7z") || m.contains("rar") {
        named("archive")
    } else if m == "application/pdf" || m.starts_with("text/") || m.contains("document") || m.contains("sheet") || m.contains("presentation") {
        named("document")
    } else {
        named("file")
    }
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// `JPG image · 3.4 MB · 18 Dec, 20:12 · DCIM › Camera` (pure).
pub(crate) fn facts_of(i: &FileItem, now: i64) -> String {
    let mut v = vec![kind_text(i)];
    if !i.is_dir {
        v.push(policy::format_bytes(i.size));
    }
    v.push(format_date(i.mtime_ms, now));
    v.push(place_trail(&policy::parent_path(&i.path)));
    v.retain(|s| !s.is_empty());
    v.join(" · ")
}

pub(crate) enum Preview {
    Picture(gdk::Texture),
    /// The start of a text file, and whether there is more.
    Text(String, bool),
}

/// Reads and decodes `item`; the error is a sentence for the user.
pub(crate) async fn read_preview(client: Arc<ConduitClient>, item: FileItem) -> Result<Preview, String> {
    let kind = preview_kind(&item);
    let max = if kind == PreviewKind::Text { MAX_TEXT } else { MAX_PICTURE };
    let bytes = client.vfs_read_file(item.path, u32::try_from(max).unwrap_or(u32::MAX)).await.map_err(|e| message(&e))?;
    if kind == PreviewKind::Text {
        let more = bytes.len() > TEXT_SHOWN;
        let end = bytes.len().min(TEXT_SHOWN);
        // A NUL would end the text for the widget.
        let text = String::from_utf8_lossy(&bytes[..end]).replace('\0', " ");
        return Ok(Preview::Text(text, more));
    }
    tokio::task::spawn_blocking(move || decode(&bytes, MAX_EDGE))
        .await
        .ok()
        .flatten()
        .map(Preview::Picture)
        .ok_or_else(|| "This picture's format can't be shown here".to_owned())
}

/// Upright (as the camera was held) and no larger than `max`.
pub fn decode(bytes: &[u8], max: i32) -> Option<gdk::Texture> {
    let loader = gdk_pixbuf::PixbufLoader::new();
    loader.connect_size_prepared(move |l, w, h| {
        let (fit_w, fit_h) = fit(w, h, max);
        if (fit_w, fit_h) != (w, h) {
            l.set_size(fit_w, fit_h);
        }
    });
    let ok = loader.write(bytes).is_ok();
    // Always closed, or it complains when it is dropped.
    let closed = loader.close().is_ok();
    if !ok || !closed {
        return None;
    }
    let p = loader.pixbuf()?;
    let p = p.apply_embedded_orientation().unwrap_or(p);
    Some(gdk::Texture::for_pixbuf(&p))
}

/// `w` x `h` shrunk so neither edge is over `max` (pure).
fn fit(w: i32, h: i32, max: i32) -> (i32, i32) {
    let long = w.max(h);
    if long <= max || long <= 0 {
        return (w, h);
    }
    let k = f64::from(max) / f64::from(long);
    (((f64::from(w) * k).round() as i32).max(1), ((f64::from(h) * k).round() as i32).max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, mime: &str, size: u64) -> FileItem {
        FileItem { path: format!("/{name}"), name: name.into(), is_dir: false, size, mtime_ms: 0, mime: mime.into() }
    }

    #[test]
    fn only_what_fits_is_read() {
        assert_eq!(preview_kind(&file("a.jpg", "image/jpeg", 3_000_000)), PreviewKind::Picture);
        assert_eq!(preview_kind(&file("a.jpg", "image/jpeg", 40_000_000)), PreviewKind::Facts);
        assert_eq!(preview_kind(&file("a.svg", "image/svg+xml", 900)), PreviewKind::Facts, "no scripts, no references");
        assert_eq!(preview_kind(&file("a.txt", "text/plain", 900)), PreviewKind::Text);
        assert_eq!(preview_kind(&file("a.txt", "text/plain", 9_000_000)), PreviewKind::Facts);
        assert_eq!(preview_kind(&file("a.mp4", "video/mp4", 900)), PreviewKind::Facts);
        for name in ["Main.kt", "notes.MD", "conf.yaml", "data.json"] {
            assert_eq!(preview_kind(&file(name, "application/octet-stream", 900)), PreviewKind::Text, "{name}");
        }
        assert_eq!(preview_kind(&file("clip.ts", "video/mp2ts", 900)), PreviewKind::Facts, "a film, not a script");
        assert_eq!(preview_kind(&file("kt", "application/octet-stream", 900)), PreviewKind::Facts, "no ending");
    }

    #[test]
    fn kinds_read_plainly() {
        assert_eq!(kind_text(&file("a.jpg", "image/jpeg", 1)), "JPG image");
        assert_eq!(kind_text(&file("a.pdf", "application/pdf", 1)), "PDF document");
        assert_eq!(kind_text(&file("notes.txt", "text/plain", 1)), "Plain text");
        assert_eq!(kind_text(&file("blob", "application/octet-stream", 1)), "File");
        assert_eq!(kind_text(&FileItem { is_dir: true, ..file("d", "", 0) }), "Folder");
    }

    #[test]
    fn large_pictures_shrink_in_proportion() {
        assert_eq!(fit(4000, 3000, 3072), (3072, 2304));
        assert_eq!(fit(800, 600, 3072), (800, 600));
        assert_eq!(fit(10_000, 2, 1000), (1000, 1));
    }

    #[test]
    fn a_picture_is_decoded_and_junk_is_not() {
        let src = gdk_pixbuf::Pixbuf::new(gdk_pixbuf::Colorspace::Rgb, false, 8, 6, 4).expect("pixbuf");
        src.fill(0x3366_99ff);
        let png = src.save_to_bufferv("png", &[]).expect("png");
        let t = decode(&png, MAX_EDGE).expect("a picture");
        assert_eq!((t.width(), t.height()), (6, 4));
        assert!(decode(b"not a picture", MAX_EDGE).is_none());
    }
}

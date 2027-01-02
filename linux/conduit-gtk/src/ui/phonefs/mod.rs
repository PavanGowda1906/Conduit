//! The phone's files without a view: places, media types and wording here, copying in [`copy`],
//! thumbnails in [`thumbs`], what can be done with files in [`ops`], browsing in [`browser`], the circle
//! that selects one in [`tick`].
//! Files (both looks) and Photos are views on these.
//!
//! * Listings stay on screen until newer ones arrive; a folder seen before opens at once and is
//!   refreshed behind it. Only the newest load may land (`gen`).
//! * Paths are virtual (`/` = shared storage) and jailed by the core; storage roots can never be
//!   renamed, moved or deleted. File names are shown, never logged.
//!
//! `CONDUIT_DEMO=1` (the screenshot harness) shows labelled sample content and never calls the
//! phone.

pub(crate) mod browser;
pub(crate) mod copy;
pub(crate) mod demo;
pub(crate) mod library;
pub(crate) mod ops;
pub(crate) mod overview;
pub(crate) mod preview;
pub(crate) mod thumbs;
pub(crate) mod tick;
#[cfg(test)]
mod tests;

pub(crate) use browser::{Browser, BrowserEvent};
pub(crate) use ops::{hang, open_on, Ops, OpsEvent};

use crate::client::error_text;
use crate::design::icon::sym;
use crate::features::policy;
use conduit_ffi::{ConduitError, FileItem, MediaCategory};
use gtk::glib;
use std::collections::HashSet;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Entries per `vfs.list` page and the cap for one folder.
pub(crate) const LIST_PAGE: u32 = 500;

pub(crate) const MAX_ENTRIES: usize = 20_000;

/// Media items per page; the next page loads when the end comes near.
pub(crate) const MEDIA_PAGE: u32 = 200;

pub(crate) const SEARCH_LIMIT: u32 = 300;

/// Folders whose listing is kept for an instant return.
pub(crate) const FOLDER_CACHE: usize = 32;

/// A load that answers faster than this shows no spinner.
pub(crate) const SPINNER_DELAY: Duration = Duration::from_millis(300);

/// What the pane shows.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Place {
    Folder(String),
    /// Index into [`KINDS`].
    Kind(usize),
}

impl Place {
    pub(crate) fn root() -> Place {
        Place::Folder("/".to_owned())
    }

    pub(crate) fn folder(&self) -> Option<&str> {
        match self {
            Place::Folder(p) => Some(p),
            Place::Kind(_) => None,
        }
    }

    /// Folders as rows, every kind of media as tiles, until the user chooses otherwise.
    pub(crate) fn default_view(&self) -> View {
        match self {
            Place::Folder(_) => View::List,
            Place::Kind(_) => View::Grid,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum View {
    List,
    Grid,
    /// A column per folder on the way (the new look only).
    Columns,
}

/// The settings keys of the one choice for folders and the one for media.
pub(crate) const KEY_FOLDER_VIEW: &str = "files_layout";
pub(crate) const KEY_MEDIA_VIEW: &str = "files_media_layout";

impl View {
    pub(crate) fn id(self) -> Option<&'static str> {
        match self {
            View::List => Some("list"),
            View::Grid => Some("tiles"),
            View::Columns => None,
        }
    }

    pub(crate) fn stored(extra: &serde_json::Map<String, serde_json::Value>, key: &str) -> Option<View> {
        let id = extra.get(key)?.as_str()?;
        [View::List, View::Grid].into_iter().find(|v| v.id() == Some(id))
    }
}

pub(crate) struct Kind {
    pub(crate) symbol: &'static str,
    pub(crate) label: &'static str,
    pub(crate) cat: MediaCategory,
}

pub(crate) const fn kind(symbol: &'static str, label: &'static str, cat: MediaCategory) -> Kind {
    Kind { symbol, label, cat }
}

/// The browser's media types; 1..=4 are also the storage breakdown (see [`BREAKDOWN`]).
pub(crate) const KINDS: [Kind; 7] = [
    kind("schedule", "Recent", MediaCategory::Recent),
    kind("photo", "Photos", MediaCategory::Images),
    kind("movie", "Videos", MediaCategory::Videos),
    kind("music_note", "Music", MediaCategory::Audio),
    kind("description", "Documents", MediaCategory::Documents),
    kind(sym::CHAT, "WhatsApp", MediaCategory::WhatsApp),
    kind(sym::DOWNLOAD, "Downloads", MediaCategory::Downloads),
];

/// The storage breakdown: indices into [`KINDS`], in a fixed order (tints are never cycled).
pub(crate) const BREAKDOWN: [usize; 4] = [1, 2, 3, 4];

/// Those that stand beside "Storage" on the page; the others are in its menu.
pub(crate) const CHIPS: [usize; 5] = [1, 2, 3, 4, 6];
pub(crate) const RECENT: usize = 0;
pub(crate) const WHATSAPP: usize = 5;

/// Quick places: symbol, label, virtual path (shown under the label as a trail).
pub(crate) const PLACES: [(&str, &str, &str); 6] = [
    ("photo_camera", "Camera", "/DCIM/Camera"),
    ("download", "Downloads", "/Download"),
    ("description", "Documents", "/Documents"),
    ("image", "Pictures", "/Pictures"),
    ("music_note", "Music", "/Music"),
    ("movie", "Movies", "/Movies"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SortBy {
    Name,
    Date,
    Size,
}

/// Orders names as a person would: `photo2` before `photo10`, whatever the case (pure).
pub(crate) fn name_key(name: &str) -> (glib::FilenameCollationKey, String) {
    (glib::FilenameCollationKey::from(name.to_lowercase()), name.to_owned())
}

/// Folders first, then by `by`; equal ones by name (pure). The keys are made once per item: folders
/// with thousands of files sort on every keystroke of the filter.
pub(crate) fn sort_items(items: &mut [FileItem], by: SortBy, down: bool) {
    match by {
        SortBy::Name => {
            items.sort_by_cached_key(|i| name_key(&i.name));
            if down {
                items.reverse();
            }
        }
        SortBy::Date => {
            items.sort_by_cached_key(|i| name_key(&i.name));
            items.sort_by(|a, b| if down { b.mtime_ms.cmp(&a.mtime_ms) } else { a.mtime_ms.cmp(&b.mtime_ms) });
        }
        SortBy::Size => {
            items.sort_by_cached_key(|i| name_key(&i.name));
            items.sort_by(|a, b| if down { b.size.cmp(&a.size) } else { a.size.cmp(&b.size) });
        }
    }
    items.sort_by_key(|i| !i.is_dir);
}

pub(crate) fn filter_items(items: &[FileItem], query: &str) -> Vec<FileItem> {
    let q = query.trim().to_lowercase();
    items.iter().filter(|i| q.is_empty() || i.name.to_lowercase().contains(&q)).cloned().collect()
}

/// The fewest characters the whole phone is searched for.
pub(crate) const MIN_QUERY: usize = 2;

/// How well `name` fits `query`: 0 the whole name, 1 the name without its ending, 2 its start, 3 the
/// start of a word in it, 4 anywhere, 5 not as one piece (pure; the Mac's `FileSearch.matchRank`).
pub(crate) fn match_rank(name: &str, query: &str) -> u8 {
    let (n, q) = (name.to_lowercase(), query.trim().to_lowercase());
    let Some(first) = n.find(&q).filter(|_| !q.is_empty()) else { return 5 };
    if n == q {
        return 0;
    }
    if split_name(&n).0 == q {
        return 1;
    }
    if first == 0 {
        return 2;
    }
    let word = |at: usize| n[..at].ends_with([' ', '-', '_', '.', '(', ')', '[', ']']);
    if n.match_indices(&q).any(|(at, _)| word(at)) { 3 } else { 4 }
}

/// Best matches first, then those nearest the top of the storage, then by name (pure).
pub(crate) fn rank_matches(items: &mut [FileItem], query: &str) {
    items.sort_by_cached_key(|i| (match_rank(&i.name, query), i.path.matches('/').count(), name_key(&i.name)));
}

/// `(position, removed, added)`: the one splice that turns `old` into `new`, leaving the common
/// start and end alone so rows, selection and scroll position there survive (pure).
pub(crate) fn splice_range<T: PartialEq>(old: &[T], new: &[T]) -> (usize, usize, usize) {
    let max = old.len().min(new.len());
    let head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let tail = old.iter().rev().zip(new.iter().rev()).take(max - head).take_while(|(a, b)| a == b).count();
    (head, old.len() - head - tail, new.len() - head - tail)
}

pub(crate) fn message(e: &ConduitError) -> String {
    match e {
        ConduitError::PermissionDenied { .. } | ConduitError::Remote { status: 403 } => {
            "Storage permission not granted on the phone".to_owned()
        }
        ConduitError::NotFound | ConduitError::Remote { status: 404 } => "File or folder not found".to_owned(),
        ConduitError::Conflict => "A file or folder with that name already exists".to_owned(),
        other => error_text(other),
    }
}

/// `4812` -> `"4,812"` (pure).
pub(crate) fn group_digits(n: usize) -> String {
    let rev: Vec<char> = n.to_string().chars().rev().collect();
    let groups: Vec<String> = rev.chunks(3).map(|c| c.iter().rev().collect()).collect();
    groups.into_iter().rev().collect::<Vec<_>>().join(",")
}

pub(crate) fn items_text(n: usize) -> String {
    if n == 1 {
        "1 item".to_owned()
    } else {
        format!("{} items", group_digits(n))
    }
}

/// `/home/me/Phone` -> `~/Phone` when it sits under `home` (pure).
pub(crate) fn tilde(path: &str, home: Option<&str>) -> String {
    match home.map(|h| h.trim_end_matches('/')).filter(|h| !h.is_empty()) {
        Some(h) if path == h => "~".to_owned(),
        Some(h) => match path.strip_prefix(h).filter(|rest| rest.starts_with('/')) {
            Some(rest) => format!("~{rest}"),
            None => path.to_owned(),
        },
        None => path.to_owned(),
    }
}

/// The folder an upload lands in, for copy ("Download", or the storage root) (pure).
pub(crate) fn folder_name(path: &str) -> String {
    match path.trim_end_matches('/').rsplit('/').next() {
        Some(n) if !n.is_empty() => n.to_owned(),
        _ => "the top of the phone's storage".to_owned(),
    }
}

/// `/DCIM/Camera` -> `DCIM › Camera` (pure).
pub(crate) fn place_trail(path: &str) -> String {
    let t = path.trim_matches('/').split('/').filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" › ");
    if t.is_empty() {
        "All files".to_owned()
    } else {
        t
    }
}

/// Material symbol for a file (pure).
pub(crate) fn glyph_name(item: &FileItem) -> &'static str {
    if item.is_dir {
        return "folder";
    }
    let m = item.mime.as_str();
    if m.starts_with("image/") {
        "image"
    } else if m.starts_with("video/") {
        "movie"
    } else if m.starts_with("audio/") {
        "music_note"
    } else if m == "application/pdf" {
        "picture_as_pdf"
    } else if m == "application/vnd.android.package-archive" {
        "android"
    } else if m.contains("zip") || m.contains("tar") || m.contains("7z") || m.contains("rar") {
        "folder_zip"
    } else if m.starts_with("text/") || m.contains("document") || m.contains("sheet") {
        "description"
    } else {
        "draft"
    }
}

/// Today's files show the time, this year's the day, older ones the year too.
pub(crate) fn format_date(ms: i64, now_ms: i64) -> String {
    if ms <= 0 {
        return String::new();
    }
    let (Ok(t), Ok(now)) = (glib::DateTime::from_unix_local(ms / 1000), glib::DateTime::from_unix_local(now_ms / 1000)) else {
        return String::new();
    };
    let f = if t.ymd() == now.ymd() {
        "%H:%M"
    } else if t.year() == now.year() {
        "%e %b, %H:%M"
    } else {
        "%e %b %Y"
    };
    t.format(f).map(|s| s.trim().to_owned()).unwrap_or_default()
}

/// `name` split for numbering: `("a", ".txt")`, dot files and folders whole (pure).
pub(crate) fn split_name(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => name.split_at(i),
        _ => (name, ""),
    }
}

/// `name`, or `name (2)` and so on until nothing in `taken` (lower-cased) has it: the phone's
/// storage ignores case (pure).
pub(crate) fn free_name(name: &str, taken: &HashSet<String>) -> String {
    if !taken.contains(&name.to_lowercase()) {
        return name.to_owned();
    }
    let (stem, ext) = split_name(name);
    let mut n = 2u32;
    loop {
        let c = format!("{stem} ({n}){ext}");
        if !taken.contains(&c.to_lowercase()) {
            return c;
        }
        n += 1;
    }
}

/// Where each item lands when `items` move into `dest`; ones that cannot move are left out
/// (already there, a folder into itself, a storage root) (pure).
pub(crate) fn moves(items: &[FileItem], dest: &str) -> Vec<(String, String)> {
    items
        .iter()
        .filter(|i| !policy::is_protected_root(&i.path))
        .filter(|i| policy::parent_path(&i.path) != dest)
        .filter(|i| i.path != dest && !dest.starts_with(&format!("{}/", i.path)))
        .map(|i| (i.path.clone(), policy::join_path(dest, &i.name)))
        .collect()
}

/// `3 selected · 24 MB` (folders have no size to add) (pure).
pub(crate) fn selection_text(items: &[FileItem]) -> String {
    let bytes: u64 = items.iter().filter(|i| !i.is_dir).map(|i| i.size).sum();
    match (items.len(), bytes) {
        (1, b) => items.first().map(|i| if i.is_dir { i.name.clone() } else { format!("{} · {}", i.name, policy::format_bytes(b)) }).unwrap_or_default(),
        (n, 0) => format!("{} selected", group_digits(n)),
        (n, b) => format!("{} selected · {}", group_digits(n), policy::format_bytes(b)),
    }
}

/// The button that selects the rest, while there is a rest. `more`: the phone has files the list doesn't hold yet.
pub(crate) fn select_all_text(picked: usize, shown: usize, more: bool) -> Option<&'static str> {
    (picked > 0 && picked < shown).then_some(if more { "Select all shown" } else { "Select all" })
}

pub(crate) fn search_hint(kind: usize) -> &'static str {
    ["Search recent files", "Search photos", "Search videos", "Search audio", "Search documents", "Search WhatsApp files", "Search downloads"]
        .get(kind)
        .copied()
        .unwrap_or("Search")
}

/// `photo.jpg` or `12 items`.
pub(crate) fn title_of(n: usize, first: Option<&str>) -> String {
    match (n, first) {
        (1, Some(name)) => name.to_owned(),
        _ => items_text(n),
    }
}

/// Heading and body of the delete question (pure).
pub(crate) fn delete_copy(items: &[FileItem]) -> (String, String) {
    let folders = items.iter().filter(|i| i.is_dir).count();
    let heading = match items {
        [one] => format!("Delete \"{}\"?", one.name),
        many => format!("Delete {}?", items_text(many.len())),
    };
    let body = match (items.len(), folders) {
        (_, 0) => "It is removed from the phone at once and can't be brought back.",
        (1, _) => "The folder and everything in it are removed from the phone at once and can't be brought back.",
        _ => "Folders go with everything in them. This happens on the phone at once and can't be undone.",
    };
    let body = if items.len() > 1 && folders == 0 { "They are removed from the phone at once and can't be brought back." } else { body };
    (heading, body.to_owned())
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

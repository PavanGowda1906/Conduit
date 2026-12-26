//! The phone's photos and videos as one timeline, newest first, without a view: Photos draws it.
//!
//! The phone answers pictures and videos separately and in pages. Both are read page by page, the
//! one that lags behind first, and shown up to the day both have reached, so nothing is ever
//! inserted above what is already on screen. A refresh swaps the whole timeline in one step.

use super::ops::Ops;
use super::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

/// Entries per `media.query` page.
const PAGE: u32 = 500;
/// The camera's folder. Phones keep it here; its subfolders (bursts) count too.
pub(crate) const CAMERA: &str = "/DCIM/Camera";

type Item = Rc<FileItem>;

/// What of the timeline is shown.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Shelf {
    All,
    Camera,
    Videos,
    /// Everything in this folder.
    Album(String),
}

impl Shelf {
    pub(crate) fn holds(&self, i: &FileItem) -> bool {
        match self {
            Shelf::All => true,
            Shelf::Camera => i.path.strip_prefix(CAMERA).is_some_and(|r| r.starts_with('/')),
            Shelf::Videos => is_video(i),
            Shelf::Album(dir) => policy::parent_path(&i.path) == *dir,
        }
    }
}

pub(crate) fn is_video(i: &FileItem) -> bool {
    i.mime.starts_with("video/")
}

/// One folder with pictures in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Album {
    pub(crate) dir: String,
    pub(crate) name: String,
    pub(crate) count: usize,
    /// Its newest picture.
    pub(crate) cover: Item,
}

/// One day of the timeline: the items at `start..start + len`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Day {
    pub(crate) title: String,
    pub(crate) start: usize,
    pub(crate) len: usize,
}

/// `12 photos, 3 videos` (pure).
pub(crate) fn count_text(photos: usize, videos: usize) -> String {
    let word = |n: usize, one: &str| format!("{} {one}{}", group_digits(n), if n == 1 { "" } else { "s" });
    match (photos, videos) {
        (p, 0) => word(p, "photo"),
        (0, v) => word(v, "video"),
        (p, v) => format!("{}, {}", word(p, "photo"), word(v, "video")),
    }
}

/// The two streams as one, newest first; equal times keep pictures before videos. While a stream
/// still runs, everything older than what it has reached is held back (pure).
pub(crate) fn timeline(images: &[Item], images_done: bool, videos: &[Item], videos_done: bool) -> Vec<Item> {
    let reached = |v: &[Item], done: bool| match (done, v.last()) {
        (true, _) => i64::MIN,
        (false, Some(i)) => i.mtime_ms,
        (false, None) => i64::MAX,
    };
    let from = reached(images, images_done).max(reached(videos, videos_done));
    let mut out = Vec::with_capacity(images.len() + videos.len());
    let (mut a, mut b) = (images.iter().peekable(), videos.iter().peekable());
    loop {
        let next = match (a.peek(), b.peek()) {
            (Some(x), Some(y)) if y.mtime_ms > x.mtime_ms => b.next(),
            (Some(_), _) => a.next(),
            (None, _) => b.next(),
        };
        match next {
            Some(i) if i.mtime_ms >= from => out.push(Rc::clone(i)),
            _ => return out,
        }
    }
}

/// The folders of `items`, the camera first, then the ones used last (pure).
pub(crate) fn albums(items: &[Item]) -> Vec<Album> {
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<Album> = Vec::new();
    for i in items {
        let dir = policy::parent_path(&i.path);
        if let Some(n) = at.get(&dir) {
            out[*n].count += 1;
            continue;
        }
        at.insert(dir.clone(), out.len());
        let name = if dir == "/" { "Phone storage".to_owned() } else { folder_name(&dir) };
        out.push(Album { name, dir, count: 1, cover: Rc::clone(i) });
    }
    out.sort_by_key(|a| a.dir != CAMERA);
    out
}

/// The start of a local day and of the next one (ms), and the day's `(year, month, day)`.
fn day_bounds(ms: i64) -> Option<(i64, i64, (i32, i32, i32))> {
    let t = glib::DateTime::from_unix_local(ms.div_euclid(1000)).ok()?;
    let start = glib::DateTime::from_local(t.year(), t.month(), t.day_of_month(), 0, 0, 0.0).ok()?;
    let next = start.add_days(1).ok()?;
    Some((start.to_unix() * 1000, next.to_unix() * 1000, (t.year(), t.month(), t.day_of_month())))
}

/// `Today`, `Yesterday`, `Friday`, `12 December`, `3 May 2025`.
pub(crate) fn day_title(ms: i64, now_ms: i64) -> String {
    if ms <= 0 {
        return "No date".to_owned();
    }
    let (Some((start, ..)), Some((today, ..)), Ok(t), Ok(now)) = (
        day_bounds(ms),
        day_bounds(now_ms),
        glib::DateTime::from_unix_local(ms.div_euclid(1000)),
        glib::DateTime::from_unix_local(now_ms.div_euclid(1000)),
    ) else {
        return "No date".to_owned();
    };
    // Days of 23 and 25 hours exist: round.
    let ago = (today - start + 43_200_000).div_euclid(86_400_000);
    let f = match ago {
        0 => return "Today".to_owned(),
        1 => return "Yesterday".to_owned(),
        2..=6 => "%A",
        _ if t.year() == now.year() => "%-e %B",
        _ => "%-e %B %Y",
    };
    t.format(f).map(|s| s.trim().to_owned()).unwrap_or_default()
}

/// Groups a newest-first list by local day.
pub(crate) fn days(items: &[Item], now_ms: i64) -> Vec<Day> {
    let mut out: Vec<Day> = Vec::new();
    let mut open: Option<(i64, i64)> = None;
    for (n, i) in items.iter().enumerate() {
        let same = i.mtime_ms > 0 && open.is_some_and(|(a, b)| i.mtime_ms >= a && i.mtime_ms < b) || i.mtime_ms <= 0 && open == Some((0, 0));
        if let Some(d) = out.last_mut().filter(|_| same) {
            d.len += 1;
            continue;
        }
        open = if i.mtime_ms > 0 { day_bounds(i.mtime_ms).map(|(a, b, _)| (a, b)) } else { Some((0, 0)) };
        out.push(Day { title: day_title(i.mtime_ms, now_ms), start: n, len: 1 });
    }
    out
}

/// The item one step from `cur` in a grid of `cols` columns with one block of rows per day;
/// `None`: there is nothing that way (pure).
pub(crate) fn step(days: &[Day], cols: usize, cur: usize, key: Step) -> Option<usize> {
    let cols = cols.max(1);
    let d = days.iter().position(|d| cur >= d.start && cur < d.start + d.len)?;
    let day = &days[d];
    let last = days.last().map(|l| l.start + l.len - 1)?;
    let at = cur - day.start;
    match key {
        Step::Left => cur.checked_sub(1),
        Step::Right => (cur < last).then_some(cur + 1),
        Step::Up if at >= cols => Some(cur - cols),
        Step::Up => {
            let up = days.get(d.checked_sub(1)?)?;
            // The same column of the last row above.
            let row = (up.len - 1) / cols * cols;
            Some(up.start + (row + at % cols).min(up.len - 1))
        }
        Step::Down if at / cols < (day.len - 1) / cols => Some((cur + cols).min(day.start + day.len - 1)),
        Step::Down => days.get(d + 1).map(|n| n.start + (at % cols).min(n.len - 1)),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Default)]
struct Stream {
    items: Vec<Item>,
    total: usize,
    done: bool,
}

pub(crate) struct Library {
    pub(crate) ops: Rc<Ops>,
    /// Everything shown so far, newest first.
    items: RefCell<Rc<Vec<Item>>>,
    /// `(photos, videos)` on the phone.
    pub(crate) totals: Cell<Option<(usize, usize)>>,
    pub(crate) loading: Cell<bool>,
    pub(crate) error: RefCell<Option<String>>,
    /// The list is complete.
    pub(crate) whole: Cell<bool>,
    loaded_ms: Cell<i64>,
    gen: Cell<u64>,
    task: RefCell<Option<tokio::task::AbortHandle>>,
    listeners: RefCell<Vec<Rc<dyn Fn()>>>,
}

impl Library {
    pub(crate) fn new(ops: &Rc<Ops>) -> Rc<Library> {
        Rc::new(Library {
            ops: Rc::clone(ops),
            items: RefCell::default(),
            totals: Cell::new(None),
            loading: Cell::new(false),
            error: RefCell::new(None),
            whole: Cell::new(false),
            loaded_ms: Cell::new(0),
            gen: Cell::new(0),
            task: RefCell::new(None),
            listeners: RefCell::default(),
        })
    }

    pub(crate) fn connect(&self, f: impl Fn() + 'static) {
        self.listeners.borrow_mut().push(Rc::new(f));
    }

    fn tell(&self) {
        let fs: Vec<Rc<dyn Fn()>> = self.listeners.borrow().iter().map(Rc::clone).collect();
        for f in fs {
            f();
        }
    }

    pub(crate) fn items(&self) -> Rc<Vec<Item>> {
        Rc::clone(&self.items.borrow())
    }

    /// Whether an answer about this phone has arrived.
    pub(crate) fn known(&self) -> bool {
        self.totals.get().is_some()
    }

    /// Milliseconds since the last complete read.
    pub(crate) fn age_ms(&self) -> i64 {
        policy::now_ms() - self.loaded_ms.get()
    }

    /// Another phone is the active one.
    pub(crate) fn forget(&self) {
        self.gen.set(self.gen.get() + 1);
        if let Some(t) = self.task.take() {
            t.abort();
        }
        self.items.replace(Rc::default());
        self.totals.set(None);
        self.loading.set(false);
        self.whole.set(false);
        self.loaded_ms.set(0);
        self.error.replace(None);
    }

    pub(crate) fn load(self: &Rc<Self>) {
        if self.ops.demo {
            let all: Vec<Item> = demo::demo_photos().into_iter().map(Rc::new).collect();
            let videos = all.iter().filter(|i| is_video(i)).count();
            self.totals.set(Some((all.len() - videos, videos)));
            self.items.replace(Rc::new(all));
            self.whole.set(true);
            return self.tell();
        }
        let gen = self.gen.get() + 1;
        self.gen.set(gen);
        if let Some(t) = self.task.take() {
            t.abort();
        }
        let Some(client) = self.ops.ctx.hub.client().filter(|_| self.ops.live()) else {
            self.loading.set(false);
            return self.tell();
        };
        self.loading.set(true);
        self.error.replace(None);
        // What is on screen stays until a refresh is complete.
        let fill = self.items().is_empty();
        self.tell();
        type Part = (bool, Result<(Vec<FileItem>, usize, bool), ConduitError>);
        let (tx, rx) = async_channel::unbounded::<Part>();
        let task = self.ops.ctx.hub.runtime().spawn(async move {
            // Per stream: next offset, the time reached, done.
            let mut at = [(0u32, i64::MAX, false); 2];
            loop {
                // The stream that lags behind (its last item is the newest) goes next.
                let next = (0..2).filter(|n| !at[*n].2).max_by_key(|n| (at[*n].1, 1 - n));
                let Some(n) = next else { return };
                let cat = [MediaCategory::Images, MediaCategory::Videos][n];
                let part = client.media_query(cat, String::new(), at[n].0, PAGE).await.map(|p| {
                    let got = p.entries.len() as u32;
                    at[n].0 = at[n].0.saturating_add(got);
                    at[n].1 = p.entries.last().map_or(at[n].1, |i| i.mtime_ms);
                    at[n].2 = got == 0 || at[n].0 >= p.total_count || at[n].0 as usize >= MAX_ENTRIES;
                    (p.entries, p.total_count as usize, at[n].2)
                });
                let failed = part.is_err();
                if tx.send((n == 1, part)).await.is_err() || failed {
                    return;
                }
            }
        });
        self.task.replace(Some(task.abort_handle()));
        let weak: Weak<Library> = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let mut got = [Stream::default(), Stream::default()];
            let mut seen: HashSet<String> = HashSet::new();
            let mut failed = None;
            while let Ok((video, part)) = rx.recv().await {
                let Some(this) = weak.upgrade().filter(|l| l.gen.get() == gen) else { return };
                match part {
                    Ok((v, total, done)) => {
                        let s = &mut got[usize::from(video)];
                        // Something new on the phone shifts the pages: never list a file twice.
                        s.items.extend(v.into_iter().filter(|i| seen.insert(i.path.clone())).map(Rc::new));
                        (s.total, s.done) = (total, done);
                    }
                    Err(e) => failed = Some(message(&e)),
                }
                if fill && failed.is_none() {
                    this.show(&got);
                }
            }
            let Some(this) = weak.upgrade().filter(|l| l.gen.get() == gen) else { return };
            this.loading.set(false);
            if failed.is_none() {
                this.loaded_ms.set(policy::now_ms());
                this.show(&got);
            } else {
                this.error.replace(failed);
                this.tell();
            }
        });
    }

    fn show(&self, got: &[Stream; 2]) {
        let [images, videos] = got;
        self.items.replace(Rc::new(timeline(&images.items, images.done, &videos.items, videos.done)));
        if images.done || videos.done || !images.items.is_empty() && !videos.items.is_empty() {
            self.totals.set(Some((images.total, videos.total)));
        }
        self.whole.set(images.done && videos.done);
        self.tell();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(path: &str, ms: i64, mime: &str) -> Item {
        Rc::new(FileItem { path: path.into(), name: folder_name(path), is_dir: false, size: 1, mtime_ms: ms, mime: mime.into() })
    }

    fn paths(v: &[Item]) -> Vec<&str> {
        v.iter().map(|i| i.path.as_str()).collect()
    }

    #[test]
    fn two_streams_become_one_timeline() {
        let img = [at("/a", 90, "image/jpeg"), at("/b", 50, "image/jpeg"), at("/c", 10, "image/jpeg")];
        let vid = [at("/v", 70, "video/mp4"), at("/w", 50, "video/mp4")];
        assert_eq!(paths(&timeline(&img, true, &vid, true)), ["/a", "/v", "/b", "/w", "/c"]);
        assert_eq!(paths(&timeline(&img, true, &vid, false)), ["/a", "/v", "/b", "/w"], "older ones wait for the videos");
        assert!(timeline(&img, false, &[], false).is_empty(), "nothing known about videos yet");
        assert_eq!(timeline(&img, true, &[], true).len(), 3);
    }

    #[test]
    fn shelves_and_albums_follow_folders() {
        let v = [
            at("/Pictures/Screenshots/s.png", 9, "image/png"),
            at("/DCIM/Camera/a.jpg", 8, "image/jpeg"),
            at("/DCIM/Camera/b.mp4", 7, "video/mp4"),
            at("/DCIM/Cameras/x.jpg", 6, "image/jpeg"),
        ];
        let n = |s: Shelf| v.iter().filter(|i| s.holds(i)).count();
        assert_eq!((n(Shelf::All), n(Shelf::Camera), n(Shelf::Videos)), (4, 2, 1));
        assert_eq!(n(Shelf::Album("/Pictures/Screenshots".into())), 1);
        let a = albums(&v);
        assert_eq!(a.iter().map(|a| (a.name.as_str(), a.count)).collect::<Vec<_>>(), [("Camera", 2), ("Screenshots", 1), ("Cameras", 1)]);
        assert_eq!(a[0].cover.path, "/DCIM/Camera/a.jpg");
    }

    #[test]
    fn days_have_plain_names() {
        let noon = |back: i64| {
            let t = glib::DateTime::from_local(2026, 12, 18, 12, 0, 0.0).expect("date");
            t.add_days(-(back as i32)).expect("date").to_unix() * 1000
        };
        let now = noon(0);
        assert_eq!(day_title(now - 3_600_000, now), "Today");
        assert_eq!(day_title(noon(1), now), "Yesterday");
        assert!(day_title(noon(400), now).contains("2025"));
        assert!(!day_title(noon(30), now).contains("2026"));
        assert_eq!(day_title(0, now), "No date");
        let v = [at("/a", now, ""), at("/b", now - 60_000, ""), at("/c", noon(1), ""), at("/d", 0, ""), at("/e", 0, "")];
        let d = days(&v, now);
        assert_eq!(d.iter().map(|d| (d.start, d.len)).collect::<Vec<_>>(), [(0, 2), (2, 1), (3, 2)]);
    }

    #[test]
    fn arrows_walk_over_days() {
        let day = |start, len| Day { title: String::new(), start, len };
        // 5 items, then 2, in rows of 3:  0 1 2 / 3 4 | 5 6
        let d = [day(0, 5), day(5, 2)];
        assert_eq!(step(&d, 3, 1, Step::Down), Some(4));
        assert_eq!(step(&d, 3, 2, Step::Down), Some(4), "the short last row still takes it");
        assert_eq!(step(&d, 3, 4, Step::Down), Some(6));
        assert_eq!(step(&d, 3, 6, Step::Up), Some(4));
        assert_eq!(step(&d, 3, 5, Step::Up), Some(3));
        assert_eq!(step(&d, 3, 6, Step::Down), None);
        assert_eq!((step(&d, 3, 0, Step::Left), step(&d, 3, 0, Step::Up)), (None, None));
        assert_eq!((step(&d, 3, 4, Step::Right), step(&d, 3, 6, Step::Right)), (Some(5), None));
        assert_eq!(step(&[], 3, 0, Step::Right), None);
    }

    #[test]
    fn counts_read_plainly() {
        assert_eq!(count_text(4812, 213), "4,812 photos, 213 videos");
        assert_eq!(count_text(1, 0), "1 photo");
        assert_eq!(count_text(0, 1), "1 video");
        assert_eq!(count_text(0, 0), "0 photos");
    }
}

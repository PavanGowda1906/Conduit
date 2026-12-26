//! Screenshots, photos and recordings Conduit made: found on disk by name, with a small picture each.
//! Only files this app wrote itself are listed; nothing about them is logged.

use crate::ui::Ctx;
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

/// Files looked at in one folder; a folder with more is unusual and the newest names win anyway.
const MAX_FILES: usize = 4000;
/// Longest side of a small picture, px.
const THUMB: i32 = 480;
/// A recording that was written this recently is still growing.
const GROWING: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Screenshot,
    Photo,
    ScreenRecording,
    CameraRecording,
}

impl Kind {
    /// From the names this app gives (`env::save_png`, `scrcpy_ui::camera::pick_named`).
    pub fn of(name: &str) -> Option<Kind> {
        let (stem, ext) = name.rsplit_once('.')?;
        match ext {
            "png" if stem.starts_with("Screen ") => Some(Kind::Screenshot),
            "png" if stem.starts_with("Camera ") => Some(Kind::Photo),
            "mp4" | "mkv" if stem.starts_with("Conduit-Screen-") => Some(Kind::ScreenRecording),
            "mp4" | "mkv" if stem.starts_with("Conduit-Camera-") => Some(Kind::CameraRecording),
            _ => None,
        }
    }

    pub fn is_video(self) -> bool {
        matches!(self, Kind::ScreenRecording | Kind::CameraRecording)
    }

    pub fn is_camera(self) -> bool {
        matches!(self, Kind::Photo | Kind::CameraRecording)
    }

    pub fn title(self, seconds: Option<u64>) -> String {
        match (self, seconds) {
            (Kind::Screenshot, _) => "Screenshot".into(),
            (Kind::Photo, _) => "Photo".into(),
            (_, Some(s)) => format!("Recording, {}", clock(s)),
            (_, None) => "Recording".into(),
        }
    }
}

/// `1:12`, `1:02:03`.
fn clock(s: u64) -> String {
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capture {
    pub path: PathBuf,
    pub kind: Kind,
    pub at: SystemTime,
}

/// The newest captures in `dirs`, newest first. Blocks: not for the main thread.
pub fn find(dirs: &[PathBuf], now: SystemTime, keep: impl Fn(Kind) -> bool, most: usize) -> Vec<Capture> {
    let mut out: Vec<Capture> = Vec::new();
    for dir in dirs {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten().take(MAX_FILES) {
            let Some(kind) = e.file_name().to_str().and_then(Kind::of).filter(|k| keep(*k)) else { continue };
            let Ok(meta) = e.metadata() else { continue };
            let (Ok(at), true) = (meta.modified(), meta.is_file() && meta.len() > 0) else { continue };
            if kind.is_video() && now.duration_since(at).is_ok_and(|d| d < GROWING) {
                continue;
            }
            let path = e.path();
            if !out.iter().any(|c| c.path == path) {
                out.push(Capture { path, kind, at });
            }
        }
    }
    out.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| b.path.cmp(&a.path)));
    out.truncate(most);
    out
}

/// `21:04` today, `Yesterday`, else the date.
pub fn when(at: SystemTime, now: &glib::DateTime) -> String {
    let secs = at.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let Ok(t) = glib::DateTime::from_unix_utc(i64::try_from(secs).unwrap_or(0)).and_then(|t| t.to_timezone(&now.timezone())) else {
        return String::new();
    };
    let same = |a: &glib::DateTime| a.ymd() == t.ymd();
    let format = if same(now) {
        "%H:%M"
    } else if now.add_days(-1).is_ok_and(|y| same(&y)) {
        return "Yesterday".into();
    } else if t.year() == now.year() {
        "%-d %b"
    } else {
        "%-d %b %Y"
    };
    t.format(format).map(String::from).unwrap_or_default()
}

/// A small picture and, for a recording, its length in seconds.
#[derive(Clone)]
pub struct Preview {
    pub picture: gdk::Texture,
    pub seconds: Option<u64>,
}

/// Blocks: not for the main thread.
pub(crate) fn preview(c: &Capture) -> Option<Preview> {
    if c.kind.is_video() {
        return film::preview(&c.path);
    }
    let p = gtk::gdk_pixbuf::Pixbuf::from_file_at_scale(&c.path, THUMB, THUMB, true).ok()?;
    Some(Preview { picture: texture(&p), seconds: None })
}

fn texture(p: &gtk::gdk_pixbuf::Pixbuf) -> gdk::Texture {
    let format = if p.has_alpha() { gdk::MemoryFormat::R8g8b8a8 } else { gdk::MemoryFormat::R8g8b8 };
    let stride = usize::try_from(p.rowstride()).unwrap_or(0);
    gdk::MemoryTexture::new(p.width(), p.height(), format, &p.read_pixel_bytes(), stride).upcast()
}

#[cfg(feature = "wireless-video")]
mod film {
    use super::{Preview, THUMB};
    use gstreamer as gst;
    use gstreamer::prelude::*;
    use gstreamer_app as gst_app;
    use gstreamer_video as gst_video;
    use gtk::{gdk, glib, prelude::Cast};
    use std::path::Path;

    /// Stops the pipeline on every way out.
    struct Run(gst::Pipeline);
    impl Drop for Run {
        fn drop(&mut self) {
            let _ = self.0.set_state(gst::State::Null);
        }
    }

    /// The first picture of a recording.
    pub fn preview(path: &Path) -> Option<Preview> {
        const WAIT: gst::ClockTime = gst::ClockTime::from_seconds(5);
        gst::init().ok()?;
        let make = |n: &str| gst::ElementFactory::make(n).build().ok();
        let (src, dec) = (make("filesrc")?, make("decodebin")?);
        let (convert, scale) = (make("videoconvert")?, make("videoscale")?);
        src.set_property("location", path.to_str()?);
        // Fits into the box and keeps the shape.
        let caps = gst::Caps::builder("video/x-raw")
            .field("format", "RGBA")
            .field("width", gst::IntRange::new(1, THUMB))
            .field("height", gst::IntRange::new(1, THUMB))
            .field("pixel-aspect-ratio", gst::Fraction::new(1, 1))
            .build();
        let sink = gst_app::AppSink::builder().caps(&caps).sync(false).max_buffers(1).build();
        let run = Run(gst::Pipeline::new());
        run.0.add_many([&src, &dec, &convert, &scale, sink.upcast_ref()]).ok()?;
        src.link(&dec).ok()?;
        gst::Element::link_many([&convert, &scale, sink.upcast_ref()]).ok()?;
        // Only the picture is wanted: a sound pad would stop the pipeline when it stays unlinked.
        dec.connect("autoplug-continue", false, |v| {
            let caps = v.get(2).and_then(|c| c.get::<gst::Caps>().ok())?;
            Some((!caps.structure(0).is_some_and(|s| s.name().starts_with("audio/"))).to_value())
        });
        let to = convert.static_pad("sink")?;
        dec.connect_pad_added(move |_, pad| {
            let video = pad.current_caps().and_then(|c| c.structure(0).map(|s| s.name().starts_with("video/")));
            if video == Some(true) && !to.is_linked() {
                let _ = pad.link(&to);
            }
        });
        run.0.set_state(gst::State::Paused).ok()?;
        let sample = sink.try_pull_preroll(WAIT)?;
        let info = gst_video::VideoInfo::from_caps(sample.caps()?).ok()?;
        let map = sample.buffer()?.map_readable().ok()?;
        let stride = usize::try_from(*info.stride().first()?).ok()?;
        let (w, h) = (i32::try_from(info.width()).ok()?, i32::try_from(info.height()).ok()?);
        let bytes = glib::Bytes::from(map.as_slice());
        let picture = gdk::MemoryTexture::new(w, h, gdk::MemoryFormat::R8g8b8a8, &bytes, stride).upcast();
        let seconds = run.0.query_duration::<gst::ClockTime>().map(|d| d.seconds());
        Some(Preview { picture, seconds })
    }
}

#[cfg(not(feature = "wireless-video"))]
mod film {
    pub fn preview(_: &std::path::Path) -> Option<super::Preview> {
        None
    }
}

type Previews = HashMap<PathBuf, (SystemTime, Option<Preview>)>;

/// The captures on disk, kept up to date while somebody looks.
pub struct Captures {
    ctx: Ctx,
    list: RefCell<Vec<Capture>>,
    previews: RefCell<Previews>,
    monitors: RefCell<Vec<(PathBuf, gio::FileMonitor)>>,
    changed: RefCell<Vec<(glib::WeakRef<gtk::Widget>, Rc<dyn Fn()>)>>,
    busy: Cell<bool>,
    again: Cell<bool>,
    waiting: Cell<bool>,
}

/// More than any page shows, so that taking one away has the next one ready.
const KEPT: usize = 24;

thread_local! {
    static CAPTURES: RefCell<Option<Rc<Captures>>> = const { RefCell::new(None) };
}

pub fn captures(ctx: &Ctx) -> Rc<Captures> {
    CAPTURES.with(|c| {
        let made = || {
            Rc::new(Captures {
                ctx: ctx.clone(),
                list: RefCell::default(),
                previews: RefCell::default(),
                monitors: RefCell::default(),
                changed: RefCell::default(),
                busy: Cell::new(false),
                again: Cell::new(false),
                waiting: Cell::new(false),
            })
        };
        Rc::clone(c.borrow_mut().get_or_insert_with(made))
    })
}

impl Captures {
    /// Where captures are saved: pictures first, then recordings.
    pub fn dirs(&self) -> Vec<PathBuf> {
        #[cfg(feature = "demo")]
        if let Some(d) = std::env::var_os("CONDUIT_DEMO_CAPTURES") {
            return vec![d.into()];
        }
        let mut out: Vec<PathBuf> = super::env::picture_dir().into_iter().collect();
        let films = crate::scrcpy_ui::get(&self.ctx).camera.recording_dir();
        if !out.contains(&films) {
            out.push(films);
        }
        out
    }

    /// `f` runs after each change for as long as `owner` lives.
    pub fn connect_changed(&self, owner: &impl IsA<gtk::Widget>, f: impl Fn() + 'static) {
        self.changed.borrow_mut().push((owner.upcast_ref::<gtk::Widget>().downgrade(), Rc::new(f)));
    }

    pub fn list(&self) -> Vec<Capture> {
        self.list.borrow().clone()
    }

    pub fn preview(&self, c: &Capture) -> Option<Preview> {
        self.previews.borrow().get(&c.path).filter(|(at, _)| *at == c.at).and_then(|(_, p)| p.clone())
    }

    fn tell(&self) {
        let run: Vec<Rc<dyn Fn()>> = {
            let mut all = self.changed.borrow_mut();
            all.retain(|(w, _)| w.upgrade().is_some());
            all.iter().map(|(_, f)| Rc::clone(f)).collect()
        };
        run.iter().for_each(|f| f());
    }

    /// Looks at the disk again and follows the folders from now on.
    pub fn refresh(self: &Rc<Self>) {
        if self.busy.replace(true) {
            self.again.set(true);
            return;
        }
        let dirs = self.dirs();
        self.watch(&dirs);
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let found = gio::spawn_blocking(move || find(&dirs, SystemTime::now(), |_| true, KEPT)).await.unwrap_or_default();
            let changed = *this.list.borrow() != found;
            this.previews.borrow_mut().retain(|p, (at, _)| found.iter().any(|c| c.path == *p && c.at == *at));
            this.list.replace(found.clone());
            if changed {
                this.tell();
            }
            for c in found {
                let known = this.previews.borrow().get(&c.path).is_some_and(|(at, _)| *at == c.at);
                if known {
                    continue;
                }
                let (path, at) = (c.path.clone(), c.at);
                let p = gio::spawn_blocking(move || preview(&c)).await.ok().flatten();
                let show = p.is_some();
                this.previews.borrow_mut().insert(path, (at, p));
                if show {
                    this.tell();
                }
            }
            this.busy.set(false);
            if this.again.take() {
                this.refresh();
            }
        });
    }

    /// Many events come for one file; one look after them is enough.
    fn soon(self: &Rc<Self>) {
        if self.waiting.replace(true) {
            return;
        }
        let this = Rc::clone(self);
        glib::timeout_add_local_once(GROWING + Duration::from_millis(400), move || {
            this.waiting.set(false);
            this.refresh();
        });
    }

    fn watch(self: &Rc<Self>, dirs: &[PathBuf]) {
        let mut on = self.monitors.borrow_mut();
        on.retain(|(d, _)| dirs.contains(d));
        for d in dirs.iter().filter(|d| d.is_dir()) {
            if on.iter().any(|(have, _)| have == d) {
                continue;
            }
            let file = gio::File::for_path(d);
            if let Ok(m) = file.monitor_directory(gio::FileMonitorFlags::NONE, None::<&gio::Cancellable>) {
                let weak = Rc::downgrade(self);
                m.connect_changed(move |_, _, _, _| {
                    if let Some(c) = weak.upgrade() {
                        c.soon();
                    }
                });
                on.push((d.clone(), m));
            }
        }
    }

    pub fn open(&self, c: &Capture) {
        crate::features::start(&self.ctx).handoff.open_local(&c.path, false);
    }

    pub fn reveal(&self, c: &Capture) {
        crate::features::start(&self.ctx).handoff.open_local(&c.path, true);
    }

    /// Opens the folder captures of this kind go to; made when it isn't there yet.
    pub fn open_folder(&self, camera_films: bool) {
        let dirs = self.dirs();
        let Some(dir) = (if camera_films { dirs.last() } else { dirs.first() }) else {
            return self.ctx.toast("There is no Downloads folder on this computer");
        };
        let _ = std::fs::create_dir_all(dir);
        let ctx = self.ctx.clone();
        gtk::FileLauncher::new(Some(&gio::File::for_path(dir))).launch(self.ctx.window().as_ref(), None::<&gio::Cancellable>, move |r| {
            if r.is_err() {
                ctx.toast("No file manager answered");
            }
        });
    }

    /// Into the trash, from where the user can take it back.
    pub fn delete(self: &Rc<Self>, c: &Capture) {
        let this = Rc::clone(self);
        let path = c.path.clone();
        gio::File::for_path(&path).trash_async(glib::Priority::DEFAULT, None::<&gio::Cancellable>, move |r| {
            if r.is_err() {
                return this.ctx.toast("It could not be moved to the trash");
            }
            this.list.borrow_mut().retain(|c| c.path != path);
            this.tell();
            this.ctx.toast("Moved to the trash");
        });
    }

    /// What dragging a capture out of the window carries.
    pub fn drag_content(path: &Path) -> gdk::ContentProvider {
        gdk::ContentProvider::for_value(&gdk::FileList::from_array(&[gio::File::for_path(path)]).to_value())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_own_names_count() {
        assert_eq!(Kind::of("Screen 2026-12-22 210400.png"), Some(Kind::Screenshot));
        assert_eq!(Kind::of("Camera 2026-12-22 210400 2.png"), Some(Kind::Photo));
        assert_eq!(Kind::of("Conduit-Screen-2026-12-18-061530.mkv"), Some(Kind::ScreenRecording));
        assert_eq!(Kind::of("Conduit-Camera-2026-12-18-061530-2.mp4"), Some(Kind::CameraRecording));
        for n in ["holiday.png", "Screenshot.png", "Conduit-Screen-1.txt", "Screen 1", ".png"] {
            assert_eq!(Kind::of(n), None, "{n}");
        }
        assert_eq!(Kind::ScreenRecording.title(Some(72)), "Recording, 1:12");
        assert_eq!(Kind::CameraRecording.title(Some(3723)), "Recording, 1:02:03");
        assert_eq!(Kind::Photo.title(None), "Photo");
    }

    #[test]
    fn newest_first_without_the_recording_that_still_grows() {
        let dir = std::env::temp_dir().join(format!("conduit-captures-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let base = SystemTime::now() - Duration::from_secs(1000);
        for (name, age) in [("Screen 1.png", 10), ("Camera 1.png", 30), ("Conduit-Screen-1.mkv", 20), ("notes.txt", 40), ("Conduit-Camera-1.mp4", 999)] {
            let f = std::fs::File::create(dir.join(name)).expect("file");
            std::io::Write::write_all(&mut &f, b"x").expect("write");
            f.set_modified(base + Duration::from_secs(age)).expect("time");
        }
        std::fs::File::create(dir.join("Screen 2.png")).expect("an empty file is not a capture");
        let twice = [dir.clone(), dir.clone(), dir.join("missing")];
        let kinds = |most, keep: fn(Kind) -> bool| find(&twice, base + Duration::from_secs(1000), keep, most).iter().map(|c| c.kind).collect::<Vec<_>>();
        assert_eq!(kinds(9, |_| true), [Kind::Photo, Kind::ScreenRecording, Kind::Screenshot]);
        assert_eq!(kinds(9, Kind::is_camera), [Kind::Photo]);
        assert_eq!(kinds(1, |_| true), [Kind::Photo]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_day_is_named() {
        let now = glib::DateTime::from_utc(2026, 12, 22, 12, 0, 0.0).expect("now");
        let back = |s: i64| SystemTime::UNIX_EPOCH + Duration::from_secs(u64::try_from(now.to_unix() - s).expect("time"));
        assert_eq!(when(back(3 * 3600), &now), "09:00");
        assert_eq!(when(back(13 * 3600), &now), "Yesterday");
        assert_eq!(when(back(5 * 86400), &now), "17 Dec");
        assert_eq!(when(back(400 * 86400), &now), "17 Nov 2025");
    }
}

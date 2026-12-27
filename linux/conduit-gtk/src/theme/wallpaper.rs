//! The wallpaper as a source of the theme's colour (the Mac's `WallpaperThemeSource`). Read only while it is the
//! chosen source, and again only on events that can come with a change: a window of ours gets the focus, or GNOME
//! says so. An unchanged file is skipped by path and date. Its path is never logged.

use super::seed::Seed;
use crate::client::ClientHub;
use crate::design::backdrop;
use crate::ui::Ctx;
use gtk::prelude::*;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::SystemTime;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum WallpaperStatus {
    #[default]
    Idle,
    Reading,
    /// With the name of its file.
    Ready(String),
    Failed(&'static str),
}

type FileKey = (PathBuf, Option<SystemTime>);

/// What reading it found; `Unchanged` when it is the file that was read before.
enum Found {
    Unchanged,
    Nothing(&'static str, Option<FileKey>),
    Color(Seed, FileKey),
}

#[derive(Default)]
struct Inner {
    seed: Cell<Option<Seed>>,
    status: RefCell<WallpaperStatus>,
    last: RefCell<Option<FileKey>>,
    /// Counts the reads: only the newest one's answer counts.
    turn: Cell<u64>,
    hub: RefCell<Weak<ClientHub>>,
    changed: RefCell<Option<Rc<dyn Fn()>>>,
    gnome: RefCell<Option<gio::Settings>>,
    focus: Cell<Option<glib::SignalHandlerId>>,
}

#[derive(Default)]
pub struct Wallpaper(Rc<Inner>);

impl Wallpaper {
    pub fn seed(&self) -> Option<Seed> {
        self.0.seed.get()
    }

    pub fn status(&self) -> WallpaperStatus {
        self.0.status.borrow().clone()
    }

    /// Starts or stops following it. `changed` runs after every change of the colour or the status.
    pub fn watch(&self, on: bool, ctx: &Ctx, changed: impl Fn() + 'static) {
        let i = &self.0;
        if on == i.changed.borrow().is_some() {
            return;
        }
        if !on {
            i.changed.replace(None);
            i.gnome.replace(None);
            if let Some(id) = i.focus.take() {
                ctx.app.disconnect(id);
            }
            i.turn.set(i.turn.get() + 1);
            i.last.replace(None);
            i.seed.set(None);
            i.status.replace(WallpaperStatus::Idle);
            return;
        }
        i.changed.replace(Some(Rc::new(changed)));
        i.hub.replace(Rc::downgrade(&ctx.hub));
        let weak = Rc::downgrade(i);
        i.focus.set(Some(ctx.app.connect_active_window_notify(move |app| {
            if let Some(i) = weak.upgrade().filter(|_| app.active_window().is_some()) {
                Wallpaper(i).refresh(false);
            }
        })));
        let has = |id| gio::SettingsSchemaSource::default().and_then(|s| s.lookup(id, true)).is_some();
        if has("org.gnome.desktop.background") {
            let settings = gio::Settings::new("org.gnome.desktop.background");
            let weak = Rc::downgrade(i);
            settings.connect_changed(None, move |_, _| {
                if let Some(i) = weak.upgrade() {
                    Wallpaper(i).refresh(false);
                }
            });
            i.gnome.replace(Some(settings));
        }
        self.refresh(false);
    }

    /// Reads it again when its file changed, or in any case with `force`.
    pub fn refresh(&self, force: bool) {
        let i = &self.0;
        let Some(hub) = i.hub.borrow().upgrade().filter(|_| i.changed.borrow().is_some()) else { return };
        let turn = i.turn.get() + 1;
        i.turn.set(turn);
        if i.seed.get().is_none() {
            i.say(WallpaperStatus::Reading);
        }
        let known = i.last.borrow().clone().filter(|_| !force);
        let weak = Rc::downgrade(i);
        hub.spawn_blocking(
            move || read(known),
            move |found| {
                let Some(i) = weak.upgrade().filter(|i| i.turn.get() == turn) else { return };
                match found {
                    Found::Unchanged => {}
                    Found::Nothing(why, key) => {
                        i.last.replace(key);
                        i.seed.set(None);
                        i.say(WallpaperStatus::Failed(why));
                    }
                    Found::Color(seed, key) => {
                        let name = key.0.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        i.last.replace(Some(key));
                        i.seed.set(Some(seed));
                        i.say(WallpaperStatus::Ready(name));
                    }
                }
            },
        );
    }
}

impl Inner {
    fn say(&self, status: WallpaperStatus) {
        self.status.replace(status);
        let changed = self.changed.borrow().clone();
        if let Some(f) = changed {
            f();
        }
    }
}

/// On a worker.
fn read(known: Option<FileKey>) -> Found {
    let Some((path, _)) = backdrop::discover_from_process() else {
        return Found::Nothing("No wallpaper picture was found on this desktop", None);
    };
    let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    let key = (path, modified);
    if known.as_ref() == Some(&key) {
        return Found::Unchanged;
    }
    match backdrop::decode(&key.0) {
        None => Found::Nothing("Couldn't read the wallpaper picture", Some(key)),
        Some(p) => match Seed::from_pixels(&p) {
            None => Found::Nothing("Wallpaper has too little color to pick a seed", Some(key)),
            Some(seed) => Found::Color(seed, key),
        },
    }
}

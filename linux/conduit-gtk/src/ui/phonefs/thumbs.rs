//! Thumbnails for the cells on screen: newest wish first, at most [`THUMB_JOBS`] at a time,
//! decoded off the main thread, kept inside a memory budget.

use super::*;
use crate::design;
use crate::ui::Ctx;
use gtk::{gdk, prelude::*};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

/// A recycled cell that shows a thumbnail.
pub(crate) trait ThumbSlot {
    /// The picture this cell shows now.
    fn key(&self) -> Option<ThumbKey>;
    fn set_thumb(&self, t: Option<&gdk::Texture>);
}

/// Thumbnail edges for rows and tiles (the phone allows at most 256).
pub(crate) const THUMB_ROW_PX: u16 = 96;

pub(crate) const THUMB_TILE_PX: u16 = 256;

/// Thumbnails fetched at the same time, and the memory all decoded ones may take.
pub(crate) const THUMB_JOBS: usize = 4;

pub(crate) const THUMB_BUDGET: usize = 48 * 1024 * 1024;

/// A picture is known by its path and by what it held: a replaced file gets a new thumbnail.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct ThumbKey {
    pub(crate) path: String,
    pub(crate) mtime_ms: i64,
    pub(crate) size: u64,
    pub(crate) px: u16,
}

impl ThumbKey {
    pub(crate) fn of(i: &FileItem, px: u16) -> Option<ThumbKey> {
        let visual = i.mime.starts_with("image/") || i.mime.starts_with("video/");
        (visual && !i.is_dir).then(|| ThumbKey { path: i.path.clone(), mtime_ms: i.mtime_ms, size: i.size, px })
    }
}

/// The picture a sample file shows (`CONDUIT_DEMO=1` only).
pub(crate) fn sample_picture(path: &str, w: usize, h: usize) -> gdk::Texture {
    let hue = [0.58, 0.56, 0.08, 0.61, 0.10, 0.53, 0.57, 0.63];
    let seed = path.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
    design::backdrop::scene_texture(w, h, hue[seed as usize % 8], seed % 3 != 1, seed % 97)
}

/// Which of `(key, last use, bytes)` to drop so the rest fits `budget`, oldest first (pure).
pub(crate) fn evict<K: Clone>(mut held: Vec<(K, u64, usize)>, budget: usize) -> Vec<K> {
    let mut sum: usize = held.iter().map(|h| h.2).sum();
    held.sort_by_key(|h| h.1);
    let mut out = Vec::new();
    for (k, _, b) in held {
        if sum <= budget {
            break;
        }
        sum -= b;
        out.push(k);
    }
    out
}

/// Fetches thumbnails for the cells on screen. A cell scrolled away before its turn costs
/// nothing; the newest wish goes first.
pub(crate) struct Thumbs {
    pub(crate) ctx: Ctx,
    pub(crate) demo: bool,
    pub(crate) ready: RefCell<HashMap<ThumbKey, (gdk::Texture, u64)>>,
    pub(crate) failed: RefCell<HashSet<ThumbKey>>,
    pub(crate) waiting: RefCell<HashMap<ThumbKey, Vec<Weak<dyn ThumbSlot>>>>,
    pub(crate) queue: RefCell<Vec<ThumbKey>>,
    pub(crate) running: Cell<usize>,
    pub(crate) tick: Cell<u64>,
    /// Bumped when another phone takes over: late answers are dropped.
    pub(crate) epoch: Cell<u64>,
}

impl Thumbs {
    pub(crate) fn new(ctx: &Ctx, demo: bool) -> Rc<Thumbs> {
        Rc::new(Thumbs {
            ctx: ctx.clone(),
            demo,
            ready: RefCell::default(),
            failed: RefCell::default(),
            waiting: RefCell::default(),
            queue: RefCell::default(),
            running: Cell::new(0),
            tick: Cell::new(0),
            epoch: Cell::new(0),
        })
    }

    pub(crate) fn clear(&self) {
        self.epoch.set(self.epoch.get() + 1);
        self.ready.borrow_mut().clear();
        self.failed.borrow_mut().clear();
        self.queue.borrow_mut().clear();
        self.waiting.borrow_mut().clear();
    }

    pub(crate) fn next_tick(&self) -> u64 {
        self.tick.set(self.tick.get() + 1);
        self.tick.get()
    }

    /// Shows `key` in `cell` now, or when it arrives.
    pub(crate) fn want<S: ThumbSlot + 'static>(self: &Rc<Self>, key: ThumbKey, cell: &Rc<S>) {
        let tick = self.next_tick();
        if let Some((t, used)) = self.ready.borrow_mut().get_mut(&key) {
            *used = tick;
            return cell.set_thumb(Some(t));
        }
        if self.failed.borrow().contains(&key) {
            return;
        }
        if self.demo {
            let t = sample_picture(&key.path, 160, 160);
            cell.set_thumb(Some(&t));
            self.ready.borrow_mut().insert(key, (t, tick));
            return;
        }
        let first = {
            let mut w = self.waiting.borrow_mut();
            let cells = w.entry(key.clone()).or_default();
            let weak = Rc::downgrade(cell);
            let weak: Weak<dyn ThumbSlot> = weak;
            cells.push(weak);
            cells.len() == 1
        };
        if first {
            self.queue.borrow_mut().push(key);
            self.pump();
        }
    }

    /// `cell` shows something else now.
    pub(crate) fn drop_wish<S: ThumbSlot>(&self, key: &ThumbKey, cell: &Rc<S>) {
        let mut w = self.waiting.borrow_mut();
        if let Some(cells) = w.get_mut(key) {
            let me = Rc::as_ptr(cell).cast::<()>();
            cells.retain(|c| c.upgrade().is_some_and(|c| !std::ptr::eq(Rc::as_ptr(&c).cast::<()>(), me)));
            if cells.is_empty() {
                w.remove(key);
            }
        }
    }

    pub(crate) fn pump(self: &Rc<Self>) {
        while self.running.get() < THUMB_JOBS {
            let Some(key) = self.queue.borrow_mut().pop() else { return };
            if !self.waiting.borrow().contains_key(&key) {
                continue;
            }
            let Some(client) = self.ctx.hub.client() else {
                self.waiting.borrow_mut().remove(&key);
                continue;
            };
            self.running.set(self.running.get() + 1);
            let epoch = self.epoch.get();
            let (path, px) = (key.path.clone(), key.px);
            let work = self.ctx.hub.runtime().spawn(async move {
                let t = client.media_thumbnail(path, px).await.map_err(|e| matches!(e, ConduitError::NotFound))?;
                // Decoding costs milliseconds per picture: never on the main thread.
                tokio::task::spawn_blocking(move || gdk::Texture::from_bytes(&glib::Bytes::from_owned(t.bytes)).map_err(|_| true))
                    .await
                    .unwrap_or(Err(true))
            });
            let weak = Rc::downgrade(self);
            glib::spawn_future_local(async move {
                let got = work.await.unwrap_or(Err(false));
                let Some(this) = weak.upgrade() else { return };
                this.running.set(this.running.get().saturating_sub(1));
                if this.epoch.get() == epoch {
                    this.landed(key, got);
                }
                this.pump();
            });
        }
    }

    pub(crate) fn landed(&self, key: ThumbKey, got: Result<gdk::Texture, bool>) {
        let cells = self.waiting.borrow_mut().remove(&key).unwrap_or_default();
        match got {
            Ok(t) => {
                for c in cells.iter().filter_map(Weak::upgrade).filter(|c| c.key().as_ref() == Some(&key)) {
                    c.set_thumb(Some(&t));
                }
                let tick = self.next_tick();
                let mut ready = self.ready.borrow_mut();
                ready.insert(key, (t, tick));
                let weigh = |t: &gdk::Texture| t.width().max(1) as usize * t.height().max(1) as usize * 4;
                let held = ready.iter().map(|(k, (t, used))| (k.clone(), *used, weigh(t))).collect();
                for k in evict(held, THUMB_BUDGET) {
                    ready.remove(&k);
                }
            }
            // Not a picture the phone can draw: don't ask again. A lost link may be retried.
            Err(true) => {
                self.failed.borrow_mut().insert(key);
            }
            Err(false) => {}
        }
    }
}

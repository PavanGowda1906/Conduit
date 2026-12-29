//! What is on the phone in numbers: how full it is, how many files of each type, how full the
//! usual folders are. Shown as the answers arrive.

use super::ops::Ops;
use super::*;
use conduit_ffi::StorageInfo;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Entries on the first page and whether there are more; `None` = the folder isn't on this phone.
type Listed = Option<(usize, bool)>;

enum Part {
    /// How many files of a [`KINDS`] entry the phone has.
    Count(usize, u32),
    /// A [`PLACES`] entry.
    Place(usize, Listed),
}

pub(crate) struct Overview {
    ops: Rc<Ops>,
    pub(crate) storage: RefCell<Option<StorageInfo>>,
    /// The phone did not say how full it is.
    pub(crate) storage_failed: Cell<bool>,
    /// Per [`KINDS`] entry, where it was asked ([`BREAKDOWN`] and [`WHATSAPP`]).
    pub(crate) counts: Cell<[Option<u32>; KINDS.len()]>,
    /// Per [`PLACES`] entry; `None` = not known yet.
    pub(crate) places: RefCell<[Option<Listed>; PLACES.len()]>,
    gen: Cell<u64>,
    listeners: RefCell<Vec<Rc<dyn Fn()>>>,
}

impl Overview {
    pub(crate) fn new(ops: &Rc<Ops>) -> Rc<Overview> {
        Rc::new(Overview {
            ops: Rc::clone(ops),
            storage: RefCell::new(None),
            storage_failed: Cell::new(false),
            counts: Cell::new([None; KINDS.len()]),
            places: RefCell::new([None; PLACES.len()]),
            gen: Cell::new(0),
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

    /// Another phone is the active one. Tells nobody.
    pub(crate) fn forget(&self) {
        self.gen.set(self.gen.get() + 1);
        self.storage.replace(None);
        self.storage_failed.set(false);
        self.counts.set([None; KINDS.len()]);
        self.places.replace([None; PLACES.len()]);
    }

    pub(crate) fn load_storage(self: &Rc<Self>) {
        if self.ops.demo {
            self.storage.replace(Some(demo::demo_storage()));
            return self.tell();
        }
        let phone = self.ops.ctx.hub.for_this_phone();
        let weak = Rc::downgrade(self);
        self.ops.ctx.hub.call(
            |c| async move { c.vfs_storage_summary().await },
            move |r: Result<StorageInfo, ConduitError>| {
                let Some(o) = weak.upgrade().filter(|_| phone.is_current()) else { return };
                // A failure keeps the last known numbers.
                o.storage_failed.set(r.is_err());
                if let Ok(s) = r {
                    o.storage.replace(Some(s));
                }
                o.tell();
            },
        );
    }

    pub(crate) fn load(self: &Rc<Self>) {
        if self.ops.demo {
            let mut counts = [None; KINDS.len()];
            for (k, n) in BREAKDOWN.into_iter().zip(demo::DEMO_COUNTS) {
                counts[k] = Some(n);
            }
            self.counts.set(counts);
            self.places.replace(demo::DEMO_PLACE_COUNTS.map(|n| Some(Some((n, false)))));
            return self.tell();
        }
        let gen = self.gen.get() + 1;
        self.gen.set(gen);
        let (tx, rx) = async_channel::unbounded::<Part>();
        let Some(c) = self.ops.ctx.hub.client() else { return };
        let places = crate::design::mac::enabled();
        self.ops.ctx.hub.runtime().spawn(async move {
            for k in BREAKDOWN.into_iter().chain([WHATSAPP]) {
                let Ok(p) = c.media_query(KINDS[k].cat, String::new(), 0, 1).await else { continue };
                if tx.send(Part::Count(k, p.total_count)).await.is_err() {
                    return;
                }
            }
            // Only the other look shows them.
            for (i, (_, _, path)) in PLACES.iter().enumerate().filter(|_| places) {
                let listed = match c.vfs_list((*path).to_owned(), 0, LIST_PAGE).await {
                    Ok(p) => Some((p.entries.len(), p.has_more)),
                    Err(ConduitError::NotFound | ConduitError::Remote { status: 404 }) => None,
                    // No answer: leave it as it is.
                    Err(_) => continue,
                };
                if tx.send(Part::Place(i, listed)).await.is_err() {
                    return;
                }
            }
        });
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Ok(part) = rx.recv().await {
                let Some(o) = weak.upgrade().filter(|o| o.gen.get() == gen) else { return };
                match part {
                    Part::Count(k, n) => {
                        let mut c = o.counts.get();
                        c[k] = Some(n);
                        o.counts.set(c);
                    }
                    Part::Place(i, listed) => o.places.borrow_mut()[i] = Some(listed),
                }
                o.tell();
            }
        });
    }
}

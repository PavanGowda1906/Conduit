//! Files on their way between the phone and this computer: what the transfer panel, its desktop notification and
//! Activity show. Port of the Mac's `TransferMonitor`; the rules are in [`monitor`], the words in [`words`].
//!
//! The core's list is looked at four times a second while something is on it, once a second while the phone is
//! connected, and not at all otherwise.
//!
//! Privacy: file names are shown to the user only, never logged.

pub mod copies;
mod desktop;
pub mod meter;
pub mod monitor;
pub mod placement;
pub mod words;

pub use monitor::{Batch, Feed, Monitor, Receipt};

use crate::client::HubEvent;
use crate::features::handoff::Handoff;
use crate::features::{policy, Observers};
use crate::state::Changes;
use crate::ui::Ctx;
use gtk::glib;
use gtk::prelude::*;
use monitor::Row;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

const FAST: Duration = Duration::from_millis(250);
const IDLE: Duration = Duration::from_secs(1);
const RECEIPT_SHOWS: Duration = Duration::from_secs(12);
/// How long a share's result waits for the batch that carried its files.
const PENDING_WAIT: Duration = Duration::from_secs(2);

thread_local! {
    static PRIVATE: Cell<bool> = const { Cell::new(false) };
}

/// Privacy Blur of the Files page: names are blurred in the panel and in Activity too.
pub fn set_private(on: bool) {
    if PRIVATE.replace(on) != on {
        if let Some(f) = super::FEATURES.with(|f| f.borrow().clone()) {
            f.transfers.changed.notify();
            f.handoff.changed.notify();
            f.calls.caller_may_have_changed();
        }
    }
}

pub fn is_private() -> bool {
    PRIVATE.get()
}

pub struct Transfers {
    ctx: Ctx,
    handoff: Rc<Handoff>,
    monitor: RefCell<Monitor>,
    connected: Cell<bool>,
    /// Counts the loops, so that an older one ends.
    looping: Cell<u64>,
    /// Counts the results, so that an older one's time does not end a newer one.
    receipts: Cell<u64>,
    pendings: Cell<u64>,
    /// The pointer rests on the panel: the result stays until it leaves.
    held: Cell<bool>,
    since: Instant,
    desktop: desktop::Progress,
    /// What can be stopped here.
    pub copies: Rc<copies::Copies>,
    pub changed: Observers,
}

impl Transfers {
    pub fn start(ctx: &Ctx, handoff: &Rc<Handoff>) -> Rc<Transfers> {
        let t = Rc::new(Transfers {
            ctx: ctx.clone(),
            handoff: Rc::clone(handoff),
            monitor: RefCell::default(),
            connected: Cell::new(false),
            looping: Cell::new(0),
            receipts: Cell::new(0),
            pendings: Cell::new(0),
            held: Cell::new(false),
            since: Instant::now(),
            desktop: desktop::Progress::default(),
            copies: Rc::default(),
            changed: Observers::default(),
        });
        let weak = Rc::downgrade(&t);
        handoff.set_on_files(move |r| {
            if let Some(t) = weak.upgrade() {
                t.show_receipt(r);
            }
        });
        let weak = Rc::downgrade(&t);
        ctx.hub.subscribe(move |ev| {
            let Some(t) = weak.upgrade() else { return };
            match ev {
                // A new client counts its transfers from 1 again: never one batch with the old ones.
                HubEvent::ClientChanged(true) => {
                    t.monitor.borrow_mut().end_batch(policy::now_ms(), &*t.handoff);
                    t.restart();
                }
                HubEvent::ClientChanged(false) => t.phone_gone(),
                _ => {}
            }
        });
        let weak = Rc::downgrade(&t);
        ctx.state.listen(move |d, ch| {
            let Some(t) = weak.upgrade().filter(|_| ch.contains(Changes::SESSION)) else { return };
            let active = d.is_active();
            if t.connected.replace(active) != active {
                t.restart();
            }
        });
        t
    }

    pub fn with<R>(&self, f: impl FnOnce(&Monitor) -> R) -> R {
        f(&self.monitor.borrow())
    }

    pub fn handoff(&self) -> &Rc<Handoff> {
        &self.handoff
    }

    /// Hides the panel until these transfers have ended.
    pub fn close(self: &Rc<Self>) {
        self.receipts.set(self.receipts.get() + 1);
        self.monitor.borrow_mut().close();
        self.tell();
    }

    pub fn hold(&self, on: bool) {
        self.held.set(on);
    }

    fn tell(self: &Rc<Self>) {
        self.changed.notify();
        self.desktop.follow(self);
    }

    /// The main window is in front, so its own panel is seen.
    fn window_in_front(&self) -> bool {
        self.ctx.window().is_some_and(|w| w.is_active())
    }

    fn phone_gone(self: &Rc<Self>) {
        self.looping.set(self.looping.get() + 1);
        self.receipts.set(self.receipts.get() + 1);
        self.monitor.borrow_mut().clear_receipt();
        // Nothing is looked at any more: without its rows the panel does not stay.
        self.take_in(Vec::new());
        self.tell();
    }

    /// Looks now, and goes on from there.
    fn restart(self: &Rc<Self>) {
        let run = self.looping.get() + 1;
        self.looping.set(run);
        if crate::design::demo::enabled() {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            loop {
                let Some(t) = weak.upgrade().filter(|t| t.looping.get() == run) else { return };
                let Some(client) = t.ctx.hub.client() else { return };
                let look = t.ctx.hub.runtime().spawn_blocking(move || client.vfs_active_transfers());
                drop(t);
                let Ok(items) = look.await else { return };
                let Some(t) = weak.upgrade().filter(|t| t.looping.get() == run) else { return };
                t.take_in(t.copies.told_apart(items.iter().map(Row::of).collect()));
                let busy = t.with(|m| !m.rows.is_empty());
                if !busy && !t.connected.get() {
                    return;
                }
                drop(t);
                glib::timeout_future(if busy { FAST } else { IDLE }).await;
            }
        });
    }

    fn take_in(self: &Rc<Self>, rows: Vec<Row>) {
        let now = self.since.elapsed().as_secs_f64();
        if self.monitor.borrow_mut().apply(rows, now, policy::now_ms(), &*self.handoff) {
            self.tell();
        }
    }

    fn show_receipt(self: &Rc<Self>, r: Receipt) {
        if !self.window_in_front() && self.handoff.notifier().is_some() {
            self.handoff.notice_saved(r.clone());
        }
        let waits = self.monitor.borrow_mut().show_receipt(r, &*self.handoff);
        self.tell();
        let run = self.receipts.get() + 1;
        self.receipts.set(run);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            glib::timeout_future(RECEIPT_SHOWS).await;
            while let Some(t) = weak.upgrade().filter(|t| t.receipts.get() == run) {
                if !t.held.get() {
                    t.monitor.borrow_mut().clear_receipt();
                    return t.tell();
                }
                drop(t);
                glib::timeout_future(IDLE).await;
            }
        });
        if waits {
            let run = self.pendings.get() + 1;
            self.pendings.set(run);
            let weak = Rc::downgrade(self);
            glib::spawn_future_local(async move {
                glib::timeout_future(PENDING_WAIT).await;
                if let Some(t) = weak.upgrade().filter(|t| t.pendings.get() == run) {
                    t.monitor.borrow_mut().record_pending(policy::now_ms(), &*t.handoff);
                }
            });
            // Its rows are still on the core's list: look now.
            self.restart();
        }
    }

    /// Sample content for design runs.
    pub fn set_sample(&self, m: Monitor) {
        self.monitor.replace(m);
        self.changed.notify();
    }
}

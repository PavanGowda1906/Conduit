//! Follows what the phone's own screen shows while the full view runs (port of PhoneFrontWatch in
//! Helpers/PhoneFront.swift).

use super::double_tap::{Hear, Phone, Watcher, RESTART_DELAYS};
use conduit_adb::Serial;
use conduit_scrcpy::front::PhoneFront;
use conduit_scrcpy::shell;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// Runs [`shell::watch_front`] for as long as a phone is followed.
pub(super) struct FrontWatch {
    me: Weak<FrontWatch>,
    phone: Rc<dyn Phone>,
    wanted: RefCell<Option<Serial>>,
    watcher: RefCell<Option<Rc<dyn Watcher>>>,
    failures: Cell<usize>,
    /// Changes with every start: what an older watcher says no longer counts.
    generation: Cell<u64>,
    front: Cell<Option<PhoneFront>>,
    on_change: RefCell<Option<Rc<dyn Fn(Option<PhoneFront>)>>>,
}

impl FrontWatch {
    pub fn new(phone: Rc<dyn Phone>) -> Rc<FrontWatch> {
        Rc::new_cyclic(|me| FrontWatch {
            me: me.clone(),
            phone,
            wanted: RefCell::default(),
            watcher: RefCell::default(),
            failures: Cell::new(0),
            generation: Cell::new(0),
            front: Cell::new(None),
            on_change: RefCell::default(),
        })
    }

    pub fn connect_changed(&self, f: impl Fn(Option<PhoneFront>) + 'static) {
        *self.on_change.borrow_mut() = Some(Rc::new(f));
    }

    /// `None`: not known. Then the phone gets every click.
    pub fn front(&self) -> Option<PhoneFront> {
        self.front.get()
    }

    /// The phone to follow; `None` ends it.
    pub fn follow(&self, phone: Option<Serial>) {
        if *self.wanted.borrow() == phone {
            return;
        }
        *self.wanted.borrow_mut() = phone;
        self.failures.set(0);
        self.start();
    }

    fn start(&self) {
        let mine = self.generation.get() + 1;
        self.generation.set(mine);
        let old = self.watcher.borrow_mut().take();
        if let Some(w) = old {
            w.close();
        }
        self.set(None);
        let Some(serial) = self.wanted.borrow().clone() else { return };
        let weak = self.me.clone();
        let hear: Hear = Rc::new(move |said| {
            let Some(w) = weak.upgrade().filter(|w| w.generation.get() == mine) else { return };
            match said.map(|line| PhoneFront::parse(&line)) {
                Some(None) => {}
                Some(front) => {
                    w.failures.set(0);
                    w.set(front);
                }
                None => w.restart(mine),
            }
        });
        let (weak, opened) = (self.me.clone(), self.phone.open(&serial, shell::watch_front(), hear));
        glib::spawn_future_local(async move {
            let opened = opened.await;
            match (weak.upgrade().filter(|w| w.generation.get() == mine), opened) {
                (Some(w), Some(o)) => *w.watcher.borrow_mut() = Some(o),
                (Some(w), None) => w.restart(mine),
                (None, Some(o)) => o.close(),
                (None, None) => {}
            }
        });
    }

    fn restart(&self, ended: u64) {
        *self.watcher.borrow_mut() = None;
        self.set(None);
        let delay = RESTART_DELAYS[self.failures.get().min(RESTART_DELAYS.len() - 1)];
        self.failures.set(self.failures.get() + 1);
        let (weak, pause) = (self.me.clone(), self.phone.pause(delay));
        glib::spawn_future_local(async move {
            pause.await;
            if let Some(w) = weak.upgrade().filter(|w| w.generation.get() == ended) {
                w.start();
            }
        });
    }

    fn set(&self, new: Option<PhoneFront>) {
        if self.front.replace(new) != new {
            let f = self.on_change.borrow().clone();
            if let Some(f) = f {
                f(new);
            }
        }
    }
}

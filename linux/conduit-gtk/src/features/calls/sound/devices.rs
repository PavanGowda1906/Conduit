//! Which microphone and which speakers of this computer a call uses (`CallDevices` on the Mac). A choice counts at
//! once and for later calls.

use super::engine::{DeviceList, Devices};
use super::rules::{Choice, Device};
use crate::features::Observers;
use crate::ui::Ctx;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

/// `Settings::extra` keys.
const KEY_MICROPHONE: &str = "call_microphone";
const KEY_SPEAKER: &str = "call_speaker";
/// Plugging something in changes several things one after the other.
const SETTLE: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Listen,
    Play,
}

pub struct SoundDevices {
    me: Weak<SoundDevices>,
    ctx: Ctx,
    list: RefCell<Option<Arc<DeviceList>>>,
    is_opening: Cell<bool>,
    is_known: Cell<bool>,
    news: Cell<u64>,
    microphones: RefCell<Choice>,
    speakers: RefCell<Choice>,
    pub changed: Observers,
}

impl SoundDevices {
    pub fn new(ctx: &Ctx) -> Rc<SoundDevices> {
        let wanted = |key| Choice { wanted: Device::load(&ctx.settings.borrow().extra, key), ..Choice::default() };
        Rc::new_cyclic(|me| SoundDevices {
            me: me.clone(),
            ctx: ctx.clone(),
            list: RefCell::default(),
            is_opening: Cell::new(false),
            is_known: Cell::new(false),
            news: Cell::new(0),
            microphones: RefCell::new(wanted(KEY_MICROPHONE)),
            speakers: RefCell::new(wanted(KEY_SPEAKER)),
            changed: Observers::default(),
        })
    }

    /// Follows what there is from now on. Looks again when it already does.
    pub fn start(&self) {
        if crate::design::demo::enabled() {
            let device = |n: &str| Device { id: n.to_owned(), name: n.to_owned() };
            let (mic, own) = (device("Built-in Microphone"), device("Built-in Speakers"));
            self.microphones.replace(Choice { all: vec![mic.clone(), device("Headset")], usual: Some(mic), wanted: None });
            self.speakers.replace(Choice { all: vec![own.clone(), device("Headset")], usual: Some(own), wanted: None });
            return;
        }
        if self.list.borrow().is_some() {
            return self.read();
        }
        if self.is_opening.replace(true) {
            return;
        }
        let (tx, rx) = async_channel::unbounded();
        let me = self.me.clone();
        glib::spawn_future_local(async move {
            while rx.recv().await.is_ok() {
                let Some(s) = me.upgrade() else { return };
                s.look_soon();
            }
        });
        let me = self.me.clone();
        self.ctx.hub.spawn_blocking(
            move || DeviceList::open(move || _ = tx.try_send(())).map(Arc::new),
            move |list| {
                let Some(s) = me.upgrade() else { return };
                s.is_opening.set(false);
                s.list.replace(list);
                s.read();
            },
        );
    }

    fn look_soon(&self) {
        let news = self.news.get() + 1;
        self.news.set(news);
        let me = self.me.clone();
        super::after(SETTLE, move || {
            if let Some(s) = me.upgrade().filter(|s| s.news.get() == news) {
                s.read();
            }
        });
    }

    fn read(&self) {
        let Some(list) = self.list.borrow().clone() else { return };
        let me = self.me.clone();
        self.ctx.hub.spawn_blocking(
            move || list.read(),
            move |(microphones, speakers)| {
                let Some(s) = me.upgrade() else { return };
                let is_first = !s.is_known.replace(true);
                let mut is_new = false;
                for (choice, now) in [(&s.microphones, microphones), (&s.speakers, speakers)] {
                    let mut c = choice.borrow_mut();
                    if (&c.all, &c.usual) != (&now.all, &now.usual) {
                        (c.all, c.usual) = (now.all, now.usual);
                        is_new = true;
                    }
                }
                if is_new || is_first {
                    s.changed.notify();
                }
            },
        );
    }

    pub fn choice(&self, way: Way) -> Choice {
        self.of(way).borrow().clone()
    }

    fn of(&self, way: Way) -> &RefCell<Choice> {
        match way {
            Way::Listen => &self.microphones,
            Way::Play => &self.speakers,
        }
    }

    pub fn choose(&self, way: Way, device: Option<Device>) {
        self.of(way).borrow_mut().wanted = device.clone();
        let key = if way == Way::Listen { KEY_MICROPHONE } else { KEY_SPEAKER };
        self.ctx.update_settings(|s| Device::store(device.as_ref(), &mut s.extra, key));
        self.changed.notify();
    }

    /// What a call opens. One that isn't there is left to the system.
    pub fn used(&self) -> Devices {
        if !self.is_known.get() {
            // Not asked yet: it is probably there, and if not it is noticed.
            let id = |w: Way| self.of(w).borrow().wanted.as_ref().map(|d| d.id.clone());
            return Devices { microphone: id(Way::Listen), speaker: id(Way::Play) };
        }
        let id = |w: Way| self.of(w).borrow().used().map(|d| d.id.clone());
        Devices { microphone: id(Way::Listen), speaker: id(Way::Play) }
    }

    /// The sound server was asked, and there is none.
    pub fn has_no_microphone(&self) -> bool {
        self.is_known.get() && self.microphones.borrow().all.is_empty()
    }

    /// In a call, when a chosen one has gone.
    pub fn gone_line(&self) -> Option<String> {
        if !self.is_known.get() {
            return None;
        }
        self.microphones.borrow().gone_line("listens with").or_else(|| self.speakers.borrow().gone_line("plays on"))
    }
}

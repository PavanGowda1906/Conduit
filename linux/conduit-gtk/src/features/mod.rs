//! Everyday background features that outlive any one page: the phone notification store, the
//! clipboard Auto-Sync, screenshot and share handoff, the FUSE mount, and App Windows.
//!
//! Sections build lazily, so these services start once from [`start`] (called at app startup and,
//! idempotently, by the Files, Apps and Alerts pages) and live for the whole process on the GTK
//! main thread. Each one subscribes to [`crate::client::HubEvent`]s and to [`crate::state`]
//! changes itself; the pages only read them and register change observers.
//!
//! Privacy: notification, clipboard and share content stays in memory; logs carry counts and
//! state names only.

pub mod app_windows;
pub mod calls;
pub mod choices;
pub mod clipboard;
pub mod clips;
pub mod flashlight;
pub mod hand_over;
pub mod handoff;
pub mod mount;
pub mod notifications;
pub mod open_at_login;
pub(crate) mod patience;
pub mod phone_apps;
pub mod phone_sound;
pub mod player;
pub mod policy;
pub mod remote_pc;
pub mod running;
pub mod surfaces;
pub mod transfers;

use crate::ui::now_playing::store::ArtStore;
use crate::ui::Ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The running feature services.
pub struct Features {
    pub notifications: Rc<notifications::NotificationStore>,
    pub clipboard: Rc<clipboard::ClipboardSync>,
    pub handoff: Rc<handoff::Handoff>,
    pub mount: Rc<mount::MountManager>,
    pub app_windows: Rc<app_windows::AppWindows>,
    pub phone_apps: Rc<phone_apps::PhoneAppEntries>,
    // Home places its indicator (`calls::CallAwareness::indicator`).
    pub calls: Rc<calls::CallAwareness>,
    // Remote PC (phone controls this computer): Settings row `remote_pc::remote_pc_row`,
    // indicator `remote_pc::RemotePc::indicator`.
    pub remote_pc: Rc<remote_pc::RemotePc>,
    pub player: Rc<player::PhonePlayer>,
    pub art: Rc<ArtStore>,
    pub phone_sound: Rc<phone_sound::PhoneSoundService>,
    pub transfers: Rc<transfers::Transfers>,
    pub flashlight: Rc<flashlight::Flashlight>,
    // The phone app's Mirror, PC Mode and Camera tiles.
    pub surfaces: Rc<surfaces::Surfaces>,
}

thread_local! {
    static FEATURES: RefCell<Option<Rc<Features>>> = const { RefCell::new(None) };
}

/// Starts every feature service once and returns them. Later calls return the same instance.
pub fn start(ctx: &Ctx) -> Rc<Features> {
    if let Some(f) = FEATURES.with(|f| f.borrow().clone()) {
        return f;
    }
    let clipboard = clipboard::ClipboardSync::start(ctx);
    let notifications = notifications::NotificationStore::start(ctx, Rc::clone(&clipboard));
    let handoff = handoff::Handoff::start(ctx, Rc::clone(&clipboard));
    let mount = mount::MountManager::start(ctx);
    let app_windows = app_windows::AppWindows::new(ctx);
    let phone_apps = phone_apps::PhoneAppEntries::start(ctx);
    let calls = calls::CallAwareness::start(ctx, &notifications);
    let remote_pc = remote_pc::RemotePc::start(ctx);
    let player = player::PhonePlayer::start(ctx);
    let art = ArtStore::start(ctx);
    let phone_sound = phone_sound::PhoneSoundService::start(ctx);
    let transfers = transfers::Transfers::start(ctx, &handoff);
    let flashlight = flashlight::Flashlight::start(ctx);
    let surfaces = surfaces::Surfaces::start(ctx);
    let f = Rc::new(Features {
        notifications,
        clipboard,
        handoff,
        mount,
        app_windows,
        phone_apps,
        calls,
        remote_pc,
        player,
        art,
        phone_sound,
        transfers,
        flashlight,
        surfaces,
    });
    FEATURES.with(|slot| *slot.borrow_mut() = Some(Rc::clone(&f)));
    answer_alerts(ctx, &f);
    f
}

/// The services, once started.
pub fn existing() -> Option<Rc<Features>> {
    FEATURES.with(|f| f.borrow().clone())
}

/// The buttons of an alert pop-up whose work is done by a feature.
fn answer_alerts(ctx: &Ctx, f: &Rc<Features>) {
    use crate::toasts::{problem, AlertCommand};
    let (notifications, hub) = (Rc::clone(&f.notifications), Rc::downgrade(&ctx.hub));
    let (f, toasts) = (Rc::downgrade(f), Rc::downgrade(&ctx.toasts));
    ctx.toasts.set_alert_handler(Rc::new(move |c| {
        let Some(f) = f.upgrade() else { return };
        match c {
            AlertCommand::CopyCode(code) => f.notifications.copy_code(&code),
            AlertCommand::DropLocal(key) => f.notifications.dismiss(&key),
            AlertCommand::OpenOnPhone { key, package } => {
                let (Some(hub), toasts) = (hub.upgrade(), toasts.clone()) else { return };
                open_alert(&hub, &f, key, package, move |why| problem(&toasts, why));
            }
        }
    }));
    let f = Rc::downgrade(&notifications);
    ctx.toasts.set_alert_painter(Rc::new(move |item, done| match f.upgrade() {
        Some(n) => n.looks(item, done),
        None => done(Default::default()),
    }));
}

/// Opens on the phone what an alert is about, as a tap on it there; only its app where that is all there is.
pub fn open_alert(hub: &crate::client::ClientHub, f: &Rc<Features>, key: String, package: String, refused: impl Fn(String) + 'static) {
    let f = Rc::clone(f);
    hub.call(move |c| async move { c.open_notification(key).await }, move |r| {
        if r.is_err() {
            f.app_windows.open_on_phone_or(&package, refused);
        }
    });
}

/// The app ends: what the clipboard page remembers is overwritten.
pub fn forget_clips() {
    if let Some(f) = FEATURES.with(|f| f.borrow().clone()) {
        f.clipboard.forget_clips();
    }
}

/// The app ends: the phone neither controls this computer nor sees its screen any more.
pub fn end_remote_control() {
    if let Some(f) = FEATURES.with(|f| f.borrow().clone()) {
        f.remote_pc.shutdown();
    }
}

type Observer = Rc<dyn Fn()>;

/// A list of main-thread change observers (`Fn()`). Observers registered by a page hold only
/// weak references to its widgets, so a dropped page costs one no-op call.
#[derive(Default)]
pub struct Observers {
    next: Cell<u64>,
    list: RefCell<Vec<(u64, Observer)>>,
}

impl Observers {
    pub fn add(&self, f: impl Fn() + 'static) -> u64 {
        let id = self.next.get() + 1;
        self.next.set(id);
        self.list.borrow_mut().push((id, Rc::new(f)));
        id
    }

    pub fn remove(&self, id: u64) {
        self.list.borrow_mut().retain(|(i, _)| *i != id);
    }

    /// Calls every observer. Safe if an observer registers another one.
    pub fn notify(&self) {
        let fs: Vec<Observer> = self.list.borrow().iter().map(|(_, f)| Rc::clone(f)).collect();
        for f in fs {
            f();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observers_get_distinct_ids_and_all_run() {
        let o = Observers::default();
        let hits = Rc::new(Cell::new(0));
        let h = Rc::clone(&hits);
        let first = o.add(move || h.set(h.get() + 1));
        let h = Rc::clone(&hits);
        let second = o.add(move || h.set(h.get() + 10));
        assert_ne!(first, second);
        o.notify();
        o.notify();
        assert_eq!(hits.get(), 22);
        o.remove(first);
        o.notify();
        assert_eq!(hits.get(), 32);
    }
}

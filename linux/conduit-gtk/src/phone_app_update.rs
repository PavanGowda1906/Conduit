//! Puts the phone app this package brings over an older one, on a click on Home (`PhoneAppUpdateController` on the Mac).
//! The rules and the words are `conduit_scrcpy::phone_app_update`'s.

use crate::state::Changes;
use crate::ui::Ctx;
use crate::{auto_pair, scrcpy_ui, ui::settings::VERSION};
use conduit_adb::Serial;
use conduit_ffi::ConnState;
use conduit_scrcpy::phone_app_update::{self as rules, Action, Line, Update};
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

/// How long a phone may take to connect again.
const PATIENCE: Duration = Duration::from_secs(90);

struct Updater {
    ctx: Ctx,
    state: RefCell<Update>,
    /// The phone `state` is about.
    phone: RefCell<Option<String>>,
    /// The new app is on the phone, which now has to come back. Counts the waits: only the last one says anything.
    waits: Cell<u32>,
    waiting: Cell<bool>,
    /// The phone whose old app was taken off: without one it does not count as plugged in.
    emptied: RefCell<Option<(Serial, String)>>,
}

thread_local! {
    static UPDATER: RefCell<Option<Rc<Updater>>> = const { RefCell::new(None) };
}

fn running() -> Option<Rc<Updater>> {
    UPDATER.with(|u| u.borrow().clone())
}

pub fn start(ctx: &Ctx) {
    let me = Rc::new(Updater {
        ctx: ctx.clone(),
        state: RefCell::default(),
        phone: RefCell::default(),
        waits: Cell::new(0),
        waiting: Cell::new(false),
        emptied: RefCell::default(),
    });
    UPDATER.with(|u| u.replace(Some(Rc::clone(&me))));
    let weak = Rc::downgrade(&me);
    ctx.state.listen(move |_, ch| {
        if ch.contains(Changes::SESSION | Changes::PAIRING) {
            if let Some(me) = weak.upgrade() {
                // Not inside the update: this may change the state itself.
                glib::idle_add_local_once(move || me.look());
            }
        }
    });
}

/// What Home says about it, and whether it is under way.
pub fn line(ctx: &Ctx) -> Option<(Line, bool)> {
    let me = running()?;
    let state = me.state.borrow();
    if *state == Update::None || (*state == Update::Offer && !is_active(ctx)) {
        return None;
    }
    let on_cable = ctx.phone_serial().is_some();
    let line = state.line(on_cable || bridge().is_some(), on_cable)?;
    Some((line, state.is_busy()))
}

pub fn run(action: Action) {
    let Some(me) = running().filter(|me| !me.state.borrow().is_busy()) else { return };
    glib::spawn_future_local(async move {
        match action {
            Action::Update => me.update().await,
            Action::Replace => me.replace().await,
        }
    });
}

fn is_active(ctx: &Ctx) -> bool {
    ctx.state.with(|d| d.session.state == ConnState::Active)
}

/// adb's encrypted way over Wi-Fi, while it is open.
fn bridge() -> Option<Serial> {
    scrcpy_ui::existing()?.wireless.bridge_serial()
}

impl Updater {
    fn in_use(&self) -> Option<String> {
        self.ctx.state.with(|d| d.paired_summary().map(|p| p.peer_id.clone()))
    }

    fn set(&self, new: Update) {
        self.waiting.set(false);
        if *self.state.borrow() != new {
            self.state.replace(new);
            self.ctx.state.touch(Changes::USB);
        }
    }

    fn look(&self) {
        let busy = self.state.borrow().is_busy();
        if *self.state.borrow() == Update::Replacing && !self.waiting.get() {
            return;
        }
        // The new app has a new name for the phone; otherwise it is another phone.
        let now = self.in_use();
        if *self.phone.borrow() != now {
            self.phone.replace(now);
            if !busy {
                self.set(Update::None);
            }
        }
        if !is_active(&self.ctx) {
            return;
        }
        let Some(version) = self.ctx.state.with(|d| d.session.peer.as_ref().map(|p| p.app_version.clone())) else { return };
        if !rules::is_older(&version, VERSION) {
            self.set(Update::None);
        } else if *self.state.borrow() == Update::None && auto_pair::phone_app().is_some() {
            self.set(Update::Offer);
        }
    }

    /// The phone in use, over the cable or the encrypted way of Screen over Wi-Fi.
    async fn update(self: Rc<Self>) {
        let cable = self.ctx.phone_serial();
        let over_wifi = cable.is_none();
        let Some(serial) = cable.or_else(bridge) else { return };
        self.set(Update::Updating);
        match self.install(serial, over_wifi, false).await {
            Some(problem) => self.set(problem),
            None => self.wait_for_the_phone(),
        }
    }

    /// Its pairing goes with the old app, so the phone is paired again over the same cable, as the same phone.
    async fn replace(self: Rc<Self>) {
        let Some(old) = self.in_use() else { return };
        let emptied = self.emptied.borrow().as_ref().filter(|(_, peer)| *peer == old).map(|(s, _)| s.clone());
        let Some(serial) = emptied.or_else(|| self.ctx.phone_serial()) else { return };
        self.set(Update::Replacing);
        self.emptied.replace(Some((serial.clone(), old.clone())));
        // However it is paired next: by this serial it is the same phone.
        let (peer, cable) = (old.clone(), serial.as_str().to_owned());
        self.ctx.update_settings(move |s| {
            s.record_usb_serial(&peer, &cable);
        });
        match self.install(serial.clone(), false, true).await {
            None => {}
            Some(Update::Failed(why)) => return self.set(Update::ReplaceFailed(why)),
            Some(_) => return self.set(Update::ReplaceFailed(rules::STILL_THERE.into())),
        }
        if !auto_pair::pair_replaced(serial.as_str(), &old).await {
            return self.set(Update::ReplaceFailed(rules::NOT_PAIRED_YET.into()));
        }
        self.emptied.take();
        self.phone.replace(self.in_use());
        self.wait_for_the_phone();
        self.look();
    }

    async fn install(&self, serial: Serial, over_wifi: bool, take_off_first: bool) -> Option<Update> {
        let missing = || Some(Update::Failed(rules::NO_PHONE_APP.into()));
        let Some(adb) = self.ctx.adb() else { return Some(Update::Failed("adb is missing on this computer.".into())) };
        let (tell, told) = tokio::sync::oneshot::channel();
        let put = async move {
            let Some(apk) = tokio::task::spawn_blocking(auto_pair::phone_app).await.ok().flatten() else { return missing() };
            if take_off_first {
                rules::uninstall(&adb, &serial).await;
            }
            rules::update(&adb, &serial, &apk, over_wifi).await
        };
        self.ctx.hub.spawn(put, move |r: Option<Update>| {
            let _ = tell.send(r);
        });
        let r = told.await.unwrap_or_else(|_| Some(Update::Failed(rules::HAS_NOT_COME_BACK.into())));
        log::info!("phone app {}", if r.is_none() { "updated" } else { "not updated" });
        r
    }

    /// [`Updater::look`] ends this when the phone is back with the new app.
    fn wait_for_the_phone(self: &Rc<Self>) {
        let mine = self.waits.get() + 1;
        self.waits.set(mine);
        self.waiting.set(true);
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(PATIENCE, move || {
            let Some(me) = weak.upgrade() else { return };
            if me.waiting.get() && me.waits.get() == mine {
                me.set(Update::Failed(rules::HAS_NOT_COME_BACK.into()));
            }
        });
    }
}

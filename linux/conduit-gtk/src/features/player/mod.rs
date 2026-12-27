//! The playing app's own controls: position, seek, like, speed, volume and the buttons it adds itself. Runs from
//! the start of the app, because the phone tells about them on a change only. A click shows at once and is taken
//! back when the phone does not follow. Labels and icons stay in memory: never logged, never saved.

pub mod icons;
pub mod rules;

use crate::client::{error_text, HubEvent};
use crate::features::Observers;
use crate::ui::Ctx;
use conduit_ffi::{ConduitError, MediaInfo, PlayerButtonInfo, PlayerCommandKind, PlayerInfo, TelemetryInfo, TelemetryUpdate};
use gtk::glib;
use icons::Icons;
use rules::{Change, Optimism, Playing};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

/// Milliseconds of a clock that nobody sets back.
pub fn clock_ms() -> i64 {
    glib::monotonic_time() / 1000
}

struct Volume {
    package: String,
    level: u16,
    click: u64,
}

pub struct PhonePlayer {
    ctx: Ctx,
    optimism: RefCell<Optimism>,
    /// The connected phone app has player controls: it also sends the picture itself, in full size.
    supported: Cell<bool>,
    track: RefCell<Option<[String; 4]>>,
    expiry: Cell<Option<glib::SourceId>>,
    sending_volume: Cell<bool>,
    next_volume: RefCell<Option<Volume>>,
    pub icons: Rc<Icons>,
    pub changed: Observers,
    /// In tests: what the phone would have been asked. It agrees to everything.
    #[cfg(test)]
    pub sent: RefCell<Option<Rc<RefCell<Vec<String>>>>>,
}

impl PhonePlayer {
    pub fn start(ctx: &Ctx) -> Rc<PhonePlayer> {
        let p = Rc::new(PhonePlayer {
            ctx: ctx.clone(),
            optimism: RefCell::default(),
            supported: Cell::new(false),
            track: RefCell::default(),
            expiry: Cell::default(),
            sending_volume: Cell::new(false),
            next_volume: RefCell::default(),
            icons: Rc::default(),
            changed: Observers::default(),
            #[cfg(test)]
            sent: RefCell::default(),
        });
        let weak = Rc::downgrade(&p);
        ctx.hub.subscribe(move |ev| {
            if let Some(p) = weak.upgrade() {
                p.on_event(ev);
            }
        });
        if crate::design::demo::enabled() {
            p.receive(crate::design::demo::player());
        }
        p
    }

    fn on_event(self: &Rc<Self>, ev: &HubEvent) {
        match ev {
            HubEvent::Telemetry(TelemetryUpdate::Player { player }) => self.receive(player.clone()),
            HubEvent::Telemetry(
                TelemetryUpdate::Media { media } | TelemetryUpdate::Snapshot { snapshot: TelemetryInfo { media, .. } },
            ) => self.on_media(media),
            HubEvent::Telemetry(TelemetryUpdate::Offline) | HubEvent::ClientChanged(_) | HubEvent::PhoneChanged => self.reset(),
            _ => {}
        }
    }

    #[cfg(test)]
    pub fn note(&self, command: String) -> bool {
        let sent = self.sent.borrow();
        if let Some(s) = &*sent {
            s.borrow_mut().push(command);
        }
        sent.is_some()
    }

    pub(crate) fn receive(self: &Rc<Self>, info: PlayerInfo) {
        self.supported.set(true);
        let now = clock_ms();
        let playing = info.available.then_some(Playing { info, at: now });
        self.optimism.borrow_mut().receive(playing, now);
        self.publish();
    }

    fn on_media(self: &Rc<Self>, m: &MediaInfo) {
        let track = Some([&m.package, &m.title, &m.artist, &m.album].map(String::clone));
        let before = self.track.replace(track);
        if before.is_some() && before != *self.track.borrow() {
            self.optimism.borrow_mut().track_changed();
            self.publish();
        }
    }

    fn reset(self: &Rc<Self>) {
        self.supported.set(false);
        self.optimism.replace(Optimism::default());
        self.track.replace(None);
        self.next_volume.replace(None);
        self.icons.clear();
        self.publish();
    }

    pub fn is_supported(&self) -> bool {
        self.supported.get()
    }

    /// What `package` offers right now. Nothing while the two reports are about different apps, as for a moment
    /// after another one starts, and always nothing with an older phone app.
    pub fn playing(&self, package: &str) -> Option<Playing> {
        self.optimism.borrow().shown().filter(|p| p.info.package == package)
    }

    // MARK: Clicks

    pub fn change(self: &Rc<Self>, change: Change) {
        let mut o = self.optimism.borrow_mut();
        let Some(package) = o.shown().map(|p| p.info.package) else { return };
        let Some(click) = o.expect(change, clock_ms()) else { return };
        drop(o);
        self.publish();
        let command = match change {
            Change::Seek(position_ms) => PlayerCommandKind::Seek { position_ms },
            Change::Rate(rating) => PlayerCommandKind::Rate { rating },
            Change::Speed(milli) => PlayerCommandKind::Speed { milli },
            Change::Volume(level) => {
                self.next_volume.replace(Some(Volume { package, level, click }));
                return self.send_volume();
            }
        };
        let weak = Rc::downgrade(self);
        self.send(package, command, move |r| {
            if let (Some(p), Err(e)) = (weak.upgrade(), r) {
                p.refused(click, &e);
            }
        });
    }

    pub fn skip(self: &Rc<Self>, seconds: i64) {
        let shown = self.optimism.borrow().shown();
        if let Some(p) = shown {
            self.change(Change::Seek(p.skip_target(seconds, clock_ms())));
        }
    }

    pub fn press(self: &Rc<Self>, button: &PlayerButtonInfo) {
        let Some(package) = self.optimism.borrow().shown().map(|p| p.info.package) else { return };
        if let Some(why) = rules::refusal(&button.id, &package) {
            return self.ctx.toast(why);
        }
        let weak = Rc::downgrade(self);
        self.send(package, PlayerCommandKind::Button { id: button.id.clone() }, move |r| {
            if let (Some(p), Err(e)) = (weak.upgrade(), r) {
                p.say(&e);
            }
        });
    }

    fn send(&self, package: String, command: PlayerCommandKind, done: impl FnOnce(Result<(), ConduitError>) + 'static) {
        #[cfg(test)]
        if self.note(match &command {
            PlayerCommandKind::Seek { position_ms } => format!("Seek {position_ms}"),
            PlayerCommandKind::Button { id } => format!("Button {id}"),
            PlayerCommandKind::Rate { rating } => format!("Rate {rating:?}"),
            PlayerCommandKind::Speed { milli } => format!("Speed {milli}"),
            PlayerCommandKind::Volume { level } => format!("Volume {level}"),
        }) {
            glib::timeout_add_local_once(Duration::from_millis(20), move || done(Ok(())));
            return;
        }
        self.ctx.hub.call(move |c| async move { c.player_command(package, command).await }, done);
    }

    /// One at a time, always the newest: a drag passes many levels.
    fn send_volume(self: &Rc<Self>) {
        if self.sending_volume.get() {
            return;
        }
        let Some(Volume { package, level, click }) = self.next_volume.take() else { return };
        self.sending_volume.set(true);
        let weak = Rc::downgrade(self);
        self.send(package, PlayerCommandKind::Volume { level }, move |r| {
            let Some(p) = weak.upgrade() else { return };
            match r {
                // Some phones let an app change the volume only while it is on their screen. The adb shell may.
                Err(e @ ConduitError::Remote { status: 403 }) => p.volume_over_adb(level, click, e),
                Err(e) => p.volume_sent(Some((click, e))),
                Ok(()) => p.volume_sent(None),
            }
        });
    }

    fn volume_sent(self: &Rc<Self>, failed: Option<(u64, ConduitError)>) {
        self.sending_volume.set(false);
        if let Some((click, e)) = failed {
            self.refused(click, &e);
        }
        self.send_volume();
    }

    fn volume_over_adb(self: &Rc<Self>, level: u16, click: u64, refusal: ConduitError) {
        let Some((_, quick, serial)) = crate::ui::home::adb_target(&self.ctx, true) else {
            return self.volume_sent(Some((click, refusal)));
        };
        let weak = Rc::downgrade(self);
        self.ctx.hub.spawn(
            async move { quick.set_media_volume(&serial, level.into()).await.is_ok() },
            move |ok| {
                if let Some(p) = weak.upgrade() {
                    p.volume_sent((!ok).then_some((click, refusal)));
                }
            },
        );
    }

    fn refused(self: &Rc<Self>, click: u64, e: &ConduitError) {
        self.optimism.borrow_mut().refused(click);
        self.publish();
        self.say(e);
    }

    fn say(&self, e: &ConduitError) {
        match e {
            // Another app plays by now, or the phone is gone: the card shows that itself.
            ConduitError::Remote { status: 409 } | ConduitError::NotConnected => {}
            e => self.ctx.toast(&format!("The phone's player didn't follow: {}", error_text(e))),
        }
    }

    fn publish(self: &Rc<Self>) {
        let (shown, due) = {
            let o = self.optimism.borrow();
            (o.shown(), o.next_expiry())
        };
        if let Some(p) = shown {
            self.load_icons(&p.info);
        }
        if let Some(old) = self.expiry.take() {
            old.remove();
        }
        if let Some(due) = due {
            let weak = Rc::downgrade(self);
            let wait = Duration::from_millis((due - clock_ms()).max(0).unsigned_abs() + 1);
            self.expiry.set(Some(glib::timeout_add_local_once(wait, move || {
                if let Some(p) = weak.upgrade() {
                    p.expiry.set(None);
                    p.optimism.borrow_mut().expire(clock_ms());
                    p.publish();
                }
            })));
        }
        self.changed.notify();
    }

    fn load_icons(self: &Rc<Self>, info: &PlayerInfo) {
        for (icon, asked) in self.icons.wanted(&info.package, &info.buttons) {
            let (weak, package) = (Rc::downgrade(self), info.package.clone());
            self.ctx.hub.call(
                {
                    let package = package.clone();
                    move |c| async move { c.player_icon(package, icon).await }
                },
                move |r| {
                    let Some(p) = weak.upgrade() else { return };
                    let answer = match r {
                        Ok(png) => Some(icons::decode(png)),
                        Err(ConduitError::Remote { status: 404 }) => Some(None),
                        // The link dropped: the next change asks again.
                        Err(_) => None,
                    };
                    if p.icons.arrived(&package, icon, asked, answer) {
                        p.changed.notify();
                    }
                },
            );
        }
    }
}

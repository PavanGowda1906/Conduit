//! Opt-in call awareness (port of the call handling in `TelemetryStore.swift` and the Home call
//! card): when the phone rings, an incoming-call alert with Answer / Decline; while a call is up,
//! an ongoing-call notice and Home's card with End.
//!
//! The opt-in is Call Awareness in the phone app, as on the Mac: the phone reports nothing without
//! it. The "call_alerts" switch here (kept in `Settings::extra`, [`call_alerts_row`] builds its row
//! for Settings) is on until the user turns it off.
//!
//! The phone sends phase, direction, start time and whether it can be controlled, never a caller
//! name or number. Who is calling stands in the alert of the phone's own call app, or in one the
//! companion makes for it where the phone keeps that to itself and the user allowed it (`CallAlert.kt`,
//! `conduit_ffi::caller_name`): it is shown while that alert is there, never for a hidden app and never
//! under Privacy Blur. Presentation (daemon notification or Lens banner) lives in `toasts.rs`
//! ([`crate::toasts::CallPresenter`]); Answer / End go to the phone through `call_control`. Recording the call and
//! talking through this computer is in [`sound`].
//!
//! Privacy: nothing about a call is persisted; logs carry the phase kind only.

mod buttons;
pub mod sound;
mod starter;

use self::buttons::CallButtons;
use crate::client::{error_text, HubEvent};
use crate::design;
use crate::design::widgets::pixel::{card, circle, PillButton, Role};
use crate::design::widgets::{set_accessible_label, text};
use crate::features::notifications::NotificationStore;
use crate::features::Observers;
use crate::state::{Changes, StateData};
use crate::toasts::{call_elapsed, call_place, call_standing, call_symbol, now_ms, CallCard, CallCommand, CallKind, CallPresenter};
use crate::ui::Ctx;
use conduit_ffi::{CallAction, CallControlsInfo, CallInfo, CallPhase, ConduitError, TelemetryInfo, TelemetryUpdate};
use conduit_scrcpy::dial::OwnCall;
use conduit_scrcpy::shell::call_handover;
use gtk::{glib, prelude::*};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// `Settings::extra` key: show call alerts on this computer (bool, default on).
pub const KEY_CALL_ALERTS: &str = "call_alerts";

/// A phone-reported start this far from the local clock is treated as skewed or bogus.
const MAX_SKEW_MS: i64 = 24 * 60 * 60 * 1000;

/// Whether call alerts are on (on unless the user turned them off).
pub fn call_alerts_on(extra: &serde_json::Map<String, serde_json::Value>) -> bool {
    extra.get(KEY_CALL_ALERTS).and_then(serde_json::Value::as_bool).unwrap_or(true)
}

/// Stores the call-alerts choice.
pub fn write_call_alerts(extra: &mut serde_json::Map<String, serde_json::Value>, on: bool) {
    extra.insert(KEY_CALL_ALERTS.to_owned(), serde_json::Value::Bool(on));
}

/// What the call surfaces should show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallView {
    Idle,
    Ringing { incoming: bool, can_control: bool },
    /// Off-hook; `since_ms` is the phone's start time (phone wall clock, 0 if unknown).
    Ongoing { incoming: bool, can_control: bool, since_ms: i64 },
}

impl CallView {
    pub fn kind(self) -> Option<CallKind> {
        match self {
            CallView::Idle => None,
            CallView::Ringing { incoming: true, .. } => Some(CallKind::Incoming),
            CallView::Ringing { incoming: false, .. } => Some(CallKind::Outgoing),
            CallView::Ongoing { .. } => Some(CallKind::Ongoing),
        }
    }

    pub fn can_control(self) -> bool {
        match self {
            CallView::Idle => false,
            CallView::Ringing { can_control, .. } | CallView::Ongoing { can_control, .. } => can_control,
        }
    }
}

/// The call view for the current state (pure). Nothing shows unless call alerts are on here,
/// the phone's Call Awareness is on and permitted, and the telemetry is live.
pub fn call_view(alerts_on: bool, telemetry: Option<&TelemetryInfo>, stale: bool) -> CallView {
    let Some(t) = telemetry else { return CallView::Idle };
    let c = &t.call;
    if !alerts_on || stale || !c.supported || !c.permission_granted || !c.enabled {
        return CallView::Idle;
    }
    match c.phase {
        CallPhase::Idle => CallView::Idle,
        CallPhase::Ringing => CallView::Ringing { incoming: c.is_incoming, can_control: c.can_control },
        CallPhase::OffHook => CallView::Ongoing { incoming: c.is_incoming, can_control: c.can_control, since_ms: c.since_ms },
    }
}

/// When the call started, in local epoch ms: the phone's time when it is plausible, else when
/// this computer first saw the phase.
pub fn call_started_ms(phone_since_ms: i64, first_seen_ms: i64, now_ms: i64) -> i64 {
    if phone_since_ms > 0 && (now_ms - phone_since_ms).abs() < MAX_SKEW_MS {
        phone_since_ms.min(now_ms)
    } else {
        first_seen_ms
    }
}

/// Honest status for the Settings row: why calls will not show, or `None` when they can.
/// `None` telemetry (no phone yet) says nothing.
pub fn phone_call_status(call: Option<&CallInfo>) -> Option<&'static str> {
    let c = call?;
    if !c.supported {
        Some("This phone makes no calls, so there are none to show.")
    } else if !c.enabled {
        Some("Needs a yes on the phone: open Conduit › Settings there and switch on Calls.")
    } else if !c.permission_granted {
        Some("Needs a yes on the phone: allow Conduit to see phone calls.")
    } else {
        None
    }
}

/// The call-awareness service: watches telemetry and settings, drives the presenter, and lets
/// pages show the live call ([`CallAwareness::home_card`]).
pub struct CallAwareness {
    ctx: Ctx,
    notifications: Rc<NotificationStore>,
    presenter: Rc<CallPresenter>,
    view: Cell<CallView>,
    /// Local epoch ms when the current phase was first seen.
    first_seen: Cell<i64>,
    controls: RefCell<Option<CallControlsInfo>>,
    card: RefCell<Option<CallCard>>,
    /// The call's sound on this computer.
    pub sound: Rc<sound::CallSound>,
    /// The call that was started here.
    pub own: RefCell<OwnCall>,
    own_attempt: Cell<u64>,
    own_line: RefCell<Option<String>>,
    /// How that call goes.
    pub own_changed: Observers,
    /// Runs on every view change (main thread).
    pub observers: Observers,
}

impl CallAwareness {
    pub fn start(ctx: &Ctx, notifications: &Rc<NotificationStore>) -> Rc<Self> {
        let demo = design::demo::enabled();
        let this = Rc::new_cyclic(|weak: &std::rc::Weak<CallAwareness>| {
            let weak = weak.clone();
            let (to_phone, phone) = (weak.clone(), weak.clone());
            let presenter = CallPresenter::new(&ctx.toasts, move |cmd| {
                if let Some(this) = weak.upgrade() {
                    this.send(cmd);
                }
            });
            let sound = sound::CallSound::new(
                ctx,
                move |cmd| {
                    if let Some(this) = to_phone.upgrade() {
                        this.send_to_phone(cmd);
                    }
                },
                move || phone.upgrade()?.controls.borrow().clone(),
            );
            CallAwareness {
                ctx: ctx.clone(),
                notifications: Rc::clone(notifications),
                presenter,
                view: Cell::new(CallView::Idle),
                first_seen: Cell::new(0),
                controls: RefCell::default(),
                card: RefCell::new(None),
                sound,
                own: RefCell::default(),
                own_attempt: Cell::new(0),
                own_line: RefCell::default(),
                own_changed: Observers::default(),
                observers: Observers::default(),
            }
        });
        let weak = Rc::downgrade(&this);
        this.sound.changed.add(move || {
            if let Some(this) = weak.upgrade() {
                this.sound_changed();
            }
        });
        if demo {
            this.start_demo();
            return this;
        }
        let weak = Rc::downgrade(&this);
        ctx.state.listen(move |d: &StateData, ch: Changes| {
            if !ch.contains(Changes::TELEMETRY | Changes::SETTINGS | Changes::SESSION) {
                return;
            }
            if let Some(this) = weak.upgrade() {
                this.refresh(d);
            }
        });
        let weak = Rc::downgrade(&this);
        ctx.hub.subscribe(move |ev| {
            if let Some(this) = weak.upgrade() {
                this.on_event(ev);
            }
        });
        // The name comes with the phone's own alert, before or after the ringing.
        let weak = Rc::downgrade(&this);
        let _ = notifications.changed.add(move || {
            if let Some(this) = weak.upgrade() {
                this.caller_may_have_changed();
            }
        });
        this
    }

    /// Who is on the phone: as its alert says, else the number that was typed here.
    fn caller(&self) -> Option<String> {
        if design::demo::enabled() {
            return Some("Ana Torres".into());
        }
        let own = || self.own.borrow().caller().filter(|_| !crate::features::transfers::is_private()).map(str::to_owned);
        self.notifications.caller().or_else(own)
    }

    /// The phone's alerts or Privacy Blur changed.
    pub fn caller_may_have_changed(&self) {
        let Some(card) = self.card() else { return };
        if self.caller() != card.caller {
            self.apply(self.view.get(), card.phone);
        }
    }

    fn on_event(self: &Rc<Self>, ev: &HubEvent) {
        if let HubEvent::PhoneChanged = ev {
            self.forget_own();
        }
        match ev {
            HubEvent::Telemetry(TelemetryUpdate::Call { call } | TelemetryUpdate::Snapshot { snapshot: TelemetryInfo { call, .. } }) => {
                if call.phase != CallPhase::OffHook {
                    self.controls.take();
                }
            }
            // Also a moment before the phone says that the call was answered.
            HubEvent::Telemetry(TelemetryUpdate::CallControls { controls }) => {
                self.controls.replace(Some(controls.clone()));
                if let Some(card) = self.card() {
                    self.apply(self.view.get(), card.phone);
                }
            }
            HubEvent::Telemetry(TelemetryUpdate::Offline) | HubEvent::ClientChanged(_) | HubEvent::PhoneChanged => {
                self.controls.take();
            }
            _ => {}
        }
    }

    fn refresh(self: &Rc<Self>, d: &StateData) {
        let is_incoming = d.telemetry.as_ref().is_some_and(|t| t.call.is_incoming);
        self.follow_own(starter::call_now(d.telemetry.as_ref(), d.telemetry_stale), is_incoming);
        let on = call_alerts_on(&self.ctx.settings.borrow().extra);
        let view = call_view(on, d.telemetry.as_ref(), d.telemetry_stale);
        let is_known = !on || d.telemetry.is_some() && !d.telemetry_stale;
        self.sound.follow(is_known.then_some(view));
        // The connection is gone for a moment, which says nothing about the call: what runs here stays in sight.
        if is_known || !self.sound.standing().is_active() {
            self.apply(view, d.phone_name());
        }
    }

    fn sound_changed(self: &Rc<Self>) {
        if design::demo::enabled() {
            if let Some(card) = self.card() {
                self.apply(self.view.get(), card.phone);
            }
        } else {
            self.ctx.state.with(|d| self.refresh(d));
        }
    }

    fn apply(&self, view: CallView, phone: String) {
        let prev = self.view.replace(view);
        if prev.kind() != view.kind() {
            self.first_seen.set(now_ms());
            log::debug!("calls: phase {:?}", view.kind());
        }
        let sound = self.sound.standing();
        let card = view.kind().map(|kind| CallCard {
            kind,
            can_control: view.can_control(),
            phone,
            caller: self.caller(),
            started_ms: match view {
                CallView::Ongoing { since_ms, .. } => call_started_ms(since_ms, self.first_seen.get(), now_ms()),
                _ => self.first_seen.get(),
            },
            rang_here: matches!(view, CallView::Ringing { incoming: true, .. } | CallView::Ongoing { incoming: true, .. })
                || self.own.borrow().is_up(),
            controls: sound.controls(self.controls.borrow().clone()).filter(|_| kind == CallKind::Ongoing),
            sound,
        });
        let before = self.card.replace(card.clone());
        let is_changed = before != card;
        if prev.kind() != view.kind() && view.kind() == Some(CallKind::Incoming) {
            self.notifications.retract_call_alerts();
        }
        self.presenter.present(card);
        if is_changed {
            self.observers.notify();
        }
    }

    /// The current call, if any (for indicators).
    #[allow(dead_code)]
    pub fn card(&self) -> Option<CallCard> {
        self.card.borrow().clone()
    }

    #[allow(dead_code)]
    pub fn view(&self) -> CallView {
        self.view.get()
    }

    #[allow(dead_code)]
    pub fn answer(&self) {
        self.send(CallCommand::Answer);
    }

    #[allow(dead_code)]
    /// Declines a ringing call or hangs up the current one.
    pub fn end(&self) {
        self.send(CallCommand::End);
    }

    fn send(&self, cmd: CallCommand) {
        match cmd {
            CallCommand::TalkHere => self.sound.talk_here(),
            CallCommand::TalkOnPhone => self.sound.talk_on_phone(None),
            CallCommand::StopRecording => self.sound.stop_recording(None),
            // The microphone that is in use.
            CallCommand::Mute(on) if self.sound.mute(on) => {}
            cmd => self.send_to_phone(cmd),
        }
    }

    fn send_to_phone(&self, cmd: CallCommand) {
        if design::demo::enabled() {
            self.ctx.toasts.info("Sample call: nothing was sent to a phone");
            return;
        }
        use conduit_ffi::CallCommand as Wire;
        let toasts = Rc::clone(&self.ctx.toasts);
        self.ctx.hub.call_quiet(
            move |c| async move {
                let command = match cmd {
                    CallCommand::Answer => return c.call_control(CallAction::Answer).await,
                    CallCommand::End => return c.call_control(CallAction::End).await,
                    CallCommand::Mute(on) => Wire::Mute { on },
                    CallCommand::Hold(on) => Wire::Hold { on },
                    CallCommand::Key(key) => Wire::Key { key: key.to_string() },
                    CallCommand::Route(to) => Wire::Route { to },
                    // This computer's own.
                    CallCommand::TalkHere | CallCommand::TalkOnPhone | CallCommand::StopRecording => return Ok(()),
                };
                c.call_command(command).await
            },
            move |e| {
                toasts.info(&match e {
                    ConduitError::Remote { status: 409 } => "The phone can't do that with this call".to_owned(),
                    e => format!("Call control failed: {}", error_text(&e)),
                });
            },
        );
    }

    /// "More": only ever the user's own click on it.
    fn allow_more(&self, buttons: &Rc<CallButtons>) {
        buttons.say("Asking the phone…");
        let weak = Rc::downgrade(buttons);
        crate::ui::settings::phone_setup::allow_call_handover(&self.ctx, move |trouble| {
            if let Some(b) = weak.upgrade() {
                b.say(trouble.as_deref().unwrap_or(call_handover::DONE));
            }
        });
    }

    /// Demo runs (`CONDUIT_DEMO=1` plus `CONDUIT_DEMO_CALL=incoming|ongoing`): a labelled sample
    /// call for screenshots. Nothing reaches a phone.
    fn start_demo(self: &Rc<Self>) {
        let view = match std::env::var("CONDUIT_DEMO_CALL").ok().as_deref() {
            Some("incoming") => CallView::Ringing { incoming: true, can_control: true },
            Some("ongoing") => CallView::Ongoing { incoming: true, can_control: true, since_ms: now_ms() - 83_000 },
            _ => return,
        };
        use conduit_ffi::CallRoute::{Earpiece, Speaker};
        self.controls.replace(Some(CallControlsInfo {
            can_mute: true,
            can_hold: true,
            can_keypad: true,
            can_route: true,
            needs_allowing: false,
            is_muted: false,
            is_on_hold: false,
            route: Some(Earpiece),
            routes: vec![Earpiece, Speaker],
        }));
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(std::time::Duration::from_millis(1500), move || {
            if let Some(this) = weak.upgrade() {
                if view.kind() == Some(CallKind::Ongoing) {
                    this.sound.show_sample();
                }
                this.apply(view, design::demo::DEVICE_NAME.to_owned());
            }
        });
    }

    /// Home's card for a call, as on the Mac: hidden without one, with Answer and End where the phone lets this
    /// computer control it.
    pub fn home_card(self: &Rc<Self>) -> gtk::Widget {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        let whole = gtk::Box::new(gtk::Orientation::Vertical, 14);
        for side in [gtk::Box::set_margin_start, gtk::Box::set_margin_end, gtk::Box::set_margin_top, gtk::Box::set_margin_bottom] {
            side(&whole, 18);
        }
        let (weak, more) = (Rc::downgrade(self), Rc::downgrade(self));
        let buttons = CallButtons::new(
            move |cmd| {
                if let Some(this) = weak.upgrade() {
                    this.send(cmd);
                }
            },
            move |buttons| {
                if let Some(this) = more.upgrade() {
                    this.allow_more(buttons);
                }
            },
        );
        let (circle, glyph) = circle(home_symbol(None), 44, 22, true);
        circle.add_css_class("px-soft");
        let title = text("", &["cg-row-title", "cg-ink"]);
        let detail = text("", &["cg-caption", "cg-ink-muted", "cg-numeric"]);
        detail.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
        col.set_valign(gtk::Align::Center);
        col.set_hexpand(true);
        col.append(&title);
        col.append(&detail);
        let answer = PillButton::new("call", "Answer", Role::Primary).button;
        // One to refuse a call, one to hang up; only one of them shows. In the order the pop-up has them.
        let decline = PillButton::new("call_end", "Decline", Role::Danger).button;
        set_accessible_label(&decline, "Decline call", true);
        let end = PillButton::new("call_end", "End", Role::Danger).button;
        set_accessible_label(&end, "End call", true);
        row.append(&circle);
        row.append(&col);
        row.append(&decline);
        row.append(&answer);
        row.append(&end);
        whole.append(&row);
        whole.append(&buttons.root);
        let sound = sound::CallSoundRow::new(&self.sound);
        whole.append(&sound.root);
        let root = card(&whole, 24.0);
        root.set_visible(false);
        for (b, f) in [(&answer, Self::answer as fn(&Self)), (&decline, Self::end), (&end, Self::end)] {
            let weak = Rc::downgrade(self);
            b.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    f(&this);
                }
            });
        }

        let ticking = Rc::new(Cell::new(false));
        let weak = Rc::downgrade(self);
        let parts = (root.downgrade(), title.downgrade(), detail.downgrade(), glyph.downgrade(), answer.downgrade(), decline.downgrade(), end.downgrade());
        let render = move || {
            // Nobody else keeps it.
            let _row = &sound;
            let Some(this) = weak.upgrade() else { return };
            let (Some(root), Some(title), Some(detail), Some(glyph), Some(answer), Some(decline), Some(end)) =
                (parts.0.upgrade(), parts.1.upgrade(), parts.2.upgrade(), parts.3.upgrade(), parts.4.upgrade(), parts.5.upgrade(), parts.6.upgrade())
            else {
                return;
            };
            let card = this.card();
            root.set_visible(card.is_some());
            buttons.show(card.as_ref().and_then(|c| c.controls.as_ref()));
            let Some(card) = card else { return };
            let ringing_in = card.kind == CallKind::Incoming;
            title.set_text(card.caller.as_deref().unwrap_or(home_title(card.kind)));
            detail.set_text(&home_detail(&card, now_ms()));
            design::icon::set_symbol(&glyph, home_symbol(Some(card.kind)));
            answer.set_visible(card.can_control && ringing_in);
            decline.set_visible(card.can_control && ringing_in);
            end.set_visible(card.can_control && !ringing_in);
            let who = card.caller.as_ref().map(|c| format!(", {c}")).unwrap_or_default();
            set_accessible_label(&root, &format!("{} on {}{who}", home_title(card.kind), card.phone), false);
            if card.kind == CallKind::Ongoing && !ticking.replace(true) {
                let (weak, detail, ticking) = (Rc::downgrade(&this), detail.downgrade(), Rc::clone(&ticking));
                // Ends itself (Break, never removed from outside) once the call or the label is gone.
                glib::timeout_add_seconds_local(1, move || {
                    match (weak.upgrade().and_then(|t| t.card()), detail.upgrade()) {
                        (Some(c), Some(l)) if c.kind == CallKind::Ongoing => {
                            l.set_text(&home_detail(&c, now_ms()));
                            glib::ControlFlow::Continue
                        }
                        _ => {
                            ticking.set(false);
                            glib::ControlFlow::Break
                        }
                    }
                });
            }
        };
        render();
        let _ = self.observers.add(render);
        root.upcast()
    }
}

fn home_title(kind: CallKind) -> &'static str {
    match kind {
        CallKind::Incoming => "Incoming call",
        CallKind::Outgoing => "Outgoing call",
        CallKind::Ongoing => "On a call",
    }
}

fn home_symbol(kind: Option<CallKind>) -> &'static str {
    match kind {
        _ if !design::fonts::status().symbols => call_symbol(kind),
        Some(CallKind::Incoming | CallKind::Outgoing) => "phone_in_talk",
        Some(CallKind::Ongoing) | None => "call",
    }
}

/// What can be done about it here, and for how long it has been going on (pure).
fn home_detail(c: &CallCard, now: i64) -> String {
    if c.kind == CallKind::Ongoing {
        let time = call_elapsed(c.started_ms, now);
        let recording = c.sound.line(now);
        let standing: Vec<&str> = call_standing(c.controls.as_ref()).into_iter().chain(call_place(c)).collect();
        // The phone's name only stands there when nothing more to the point does.
        let place = match c.can_control {
            false => Some("End it on the phone"),
            true => standing.is_empty().then_some(c.phone.as_str()),
        };
        return std::iter::once(time.as_str())
            .chain(standing)
            .chain(place)
            .chain(recording.as_deref())
            .collect::<Vec<_>>()
            .join(" · ");
    }
    let todo = match (c.can_control, c.kind) {
        (true, CallKind::Incoming) => "Answer or decline it here",
        (true, _) => "End it here or on the phone",
        (false, _) => "Take it on the phone",
    };
    // With a name in the title, what is going on stands here.
    if c.caller.is_some() { format!("{} · {todo}", home_title(c.kind)) } else { todo.to_owned() }
}

/// The Settings switch for call alerts, styled like the other Settings rows (place it in the
/// alerts' list; that list's row activation toggles the switch). The subtitle
/// turns into honest guidance when the phone side is off.
pub fn call_alerts_row(ctx: &Ctx) -> gtk::ListBoxRow {
    const TITLE: &str = "Call alerts";
    const SUBTITLE: &str =
        "Answer, mute or end a call here. It says who is calling when the phone tells.";
    let r = crate::ui::settings::SettingRow::new(Some(call_symbol(None)), TITLE, SUBTITLE);
    let sw = crate::ui::settings::row_switch(call_alerts_on(&ctx.settings.borrow().extra), TITLE);
    let phone = PillButton::new("", "Open on the phone", Role::Surface).button;
    set_accessible_label(&phone, "Open Conduit on the phone", false);
    let c = ctx.clone();
    phone.connect_clicked(move |_| super::start(&c).app_windows.open_on_phone(crate::ui::settings::COMPANION));
    r.set_trailing(&phone);
    r.append_trailing(&sw);
    r.row.set_activatable(true);
    set_accessible_label(&r.row, TITLE, false);
    {
        let ctx = ctx.clone();
        sw.connect_active_notify(move |s| {
            let v = s.is_active();
            ctx.update_settings(|st| write_call_alerts(&mut st.extra, v));
        });
    }
    let subtitle = r.subtitle.downgrade();
    let switch = sw.downgrade();
    let id = ctx.state.listen(move |d: &StateData, ch: Changes| {
        if !ch.contains(Changes::TELEMETRY | Changes::SETTINGS) {
            return;
        }
        let (Some(l), Some(sw)) = (subtitle.upgrade(), switch.upgrade()) else { return };
        let call = d.telemetry.as_ref().map(|t| &t.call);
        let note = sw.is_active().then(|| phone_call_status(call)).flatten();
        phone.set_visible(note.is_some() && call.is_some_and(|c| c.supported));
        l.set_text(note.unwrap_or(SUBTITLE));
        l.set_visible(true);
    });
    let state = Rc::clone(&ctx.state);
    r.row.connect_destroy(move |_| state.unlisten(id));
    r.row
}

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_ffi::{BatteryInfo, ChargeSource, MediaInfo};

    #[test]
    fn home_says_what_the_mac_says_and_how_long() {
        let card = |kind, can_control| CallCard { kind, can_control, phone: "Phone".into(), caller: None, started_ms: 1_000, rang_here: true, controls: None, sound: Default::default() };
        let ana = CallCard { caller: Some("Ana".into()), ..card(CallKind::Incoming, true) };
        assert_eq!(home_detail(&ana, 90_000), "Incoming call · Answer or decline it here");
        assert_eq!(home_title(CallKind::Outgoing), "Outgoing call");
        assert_eq!(home_detail(&card(CallKind::Incoming, true), 90_000), "Answer or decline it here");
        assert_eq!(home_detail(&card(CallKind::Ongoing, true), 84_000), "1:23 · Phone");
        assert_eq!(home_detail(&card(CallKind::Ongoing, false), 84_000), "1:23 · End it on the phone");
        assert_eq!(home_title(CallKind::Ongoing), "On a call");
        let mut here = card(CallKind::Ongoing, true);
        here.sound.place = sound::rules::Place::Here;
        here.sound.recording_since = Some(74_000);
        assert_eq!(home_detail(&here, 84_000), "1:23 · On this computer · Recording · 0:10");
    }

    fn info(phase: CallPhase, incoming: bool) -> TelemetryInfo {
        TelemetryInfo {
            battery: BatteryInfo { level_pct: 50, is_charging: false, charge_source: ChargeSource::None, temp_tenths_c: 0 },
            media: MediaInfo {
                available: false,
                package: String::new(),
                title: String::new(),
                artist: String::new(),
                album: String::new(),
                is_playing: false,
                can_next: false,
                can_prev: false,
                artwork_jpeg: None,
            },
            call: CallInfo {
                supported: true,
                permission_granted: true,
                enabled: true,
                can_control: true,
                phase,
                is_incoming: incoming,
                since_ms: 1_000,
            },
            is_ringing_phone: false,
        }
    }

    #[test]
    fn toggle_defaults_on_and_round_trips() {
        let mut extra = serde_json::Map::new();
        assert!(call_alerts_on(&extra));
        extra.insert(KEY_CALL_ALERTS.into(), serde_json::Value::String("yes".into()));
        assert!(call_alerts_on(&extra));
        write_call_alerts(&mut extra, true);
        assert!(call_alerts_on(&extra));
        write_call_alerts(&mut extra, false);
        assert!(!call_alerts_on(&extra));
    }

    #[test]
    fn view_needs_every_opt_in_and_live_telemetry() {
        let ring = info(CallPhase::Ringing, true);
        assert_eq!(call_view(true, Some(&ring), false), CallView::Ringing { incoming: true, can_control: true });
        assert_eq!(call_view(false, Some(&ring), false), CallView::Idle);
        assert_eq!(call_view(true, Some(&ring), true), CallView::Idle);
        assert_eq!(call_view(true, None, false), CallView::Idle);
        let mut off = ring.clone();
        off.call.enabled = false;
        assert_eq!(call_view(true, Some(&off), false), CallView::Idle);
        let mut noperm = ring.clone();
        noperm.call.permission_granted = false;
        assert_eq!(call_view(true, Some(&noperm), false), CallView::Idle);
        let up = info(CallPhase::OffHook, false);
        assert_eq!(call_view(true, Some(&up), false), CallView::Ongoing { incoming: false, can_control: true, since_ms: 1_000 });
        assert_eq!(call_view(true, Some(&info(CallPhase::Idle, false)), false), CallView::Idle);
        assert_eq!(CallView::Ringing { incoming: false, can_control: false }.kind(), Some(CallKind::Outgoing));
    }

    #[test]
    fn start_time_prefers_a_plausible_phone_clock() {
        let now = 10_000_000_000;
        assert_eq!(call_started_ms(now - 5_000, now - 1_000, now), now - 5_000);
        // Slightly ahead of the local clock: clamp to now.
        assert_eq!(call_started_ms(now + 2_000, now - 1_000, now), now);
        assert_eq!(call_started_ms(0, now - 1_000, now), now - 1_000);
        assert_eq!(call_started_ms(now - MAX_SKEW_MS - 1, now - 1_000, now), now - 1_000);
    }

    #[test]
    fn settings_status_is_honest() {
        let mut c = info(CallPhase::Idle, false).call;
        assert_eq!(phone_call_status(None), None);
        assert_eq!(phone_call_status(Some(&c)), None);
        c.permission_granted = false;
        assert!(phone_call_status(Some(&c)).is_some_and(|s| s.starts_with("Needs a yes on the phone") && s.contains("allow")));
        c.enabled = false;
        assert!(phone_call_status(Some(&c)).is_some_and(|s| s.starts_with("Needs a yes on the phone") && s.contains("switch on Calls")));
        c.supported = false;
        assert!(phone_call_status(Some(&c)).is_some_and(|s| s.contains("no calls")));
    }
}

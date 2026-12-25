//! Opt-in call awareness (port of the call handling in `TelemetryStore.swift` and the Home call
//! card): when the phone rings, an incoming-call alert with Answer / Decline; while a call is up,
//! an ongoing-call notice and a live indicator with End.
//!
//! The opt-in is Call Awareness in the phone app, as on the Mac: the phone reports nothing without
//! it. The "call_alerts" switch here (kept in `Settings::extra`, [`call_alerts_row`] builds its row
//! for Settings) is on until the user turns it off.
//!
//! The phone sends phase, direction, start time and whether it can be controlled, never a caller
//! name or number (`CallStateMonitor` on the phone never reads one). So the only caller label
//! the phone allows is none, and none is shown: the alerts say "Incoming call" on the phone's
//! model name. Presentation (daemon notification or Lens banner) lives in `toasts.rs`
//! ([`crate::toasts::CallPresenter`]); Answer / End go to the phone through `call_control`.
//!
//! Privacy: nothing about a call is persisted; logs carry the phase kind only.

use crate::client::error_text;
use crate::design;
use crate::design::widgets::lens::{centre_in_tile, icon_btn};
use crate::design::widgets::set_accessible_label;
use crate::features::Observers;
use crate::state::{Changes, StateData};
use crate::toasts::{call_elapsed, call_headline, call_symbol, now_ms, CallCard, CallCommand, CallKind, CallPresenter};
use crate::ui::Ctx;
use conduit_ffi::{CallAction, CallInfo, CallPhase, TelemetryInfo};
use gtk::{gdk, glib, prelude::*};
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
    Ongoing { can_control: bool, since_ms: i64 },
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
        CallPhase::OffHook => CallView::Ongoing { can_control: c.can_control, since_ms: c.since_ms },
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
        Some("This phone reports no telephony, so there are no calls to show.")
    } else if !c.enabled {
        Some("Call awareness is off in the Conduit phone app. Turn it on there too.")
    } else if !c.permission_granted {
        Some("The phone app lacks the Phone permission. Grant it in the Conduit phone app.")
    } else {
        None
    }
}

/// The call-awareness service: watches telemetry and settings, drives the presenter, and lets
/// pages show the live call ([`CallAwareness::indicator`]).
pub struct CallAwareness {
    ctx: Ctx,
    presenter: Rc<CallPresenter>,
    view: Cell<CallView>,
    /// Local epoch ms when the current phase was first seen.
    first_seen: Cell<i64>,
    card: RefCell<Option<CallCard>>,
    /// Runs on every view change (main thread).
    pub observers: Observers,
}

impl CallAwareness {
    pub fn start(ctx: &Ctx) -> Rc<Self> {
        let demo = design::demo::enabled();
        let this = Rc::new_cyclic(|weak: &std::rc::Weak<CallAwareness>| {
            let weak = weak.clone();
            let presenter = CallPresenter::new(&ctx.toasts, move |cmd| {
                if let Some(this) = weak.upgrade() {
                    this.send(cmd);
                }
            });
            CallAwareness {
                ctx: ctx.clone(),
                presenter,
                view: Cell::new(CallView::Idle),
                first_seen: Cell::new(0),
                card: RefCell::new(None),
                observers: Observers::default(),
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
        this
    }

    fn refresh(&self, d: &StateData) {
        let on = call_alerts_on(&self.ctx.settings.borrow().extra);
        let view = call_view(on, d.telemetry.as_ref(), d.telemetry_stale);
        self.apply(view, d.phone_name());
    }

    fn apply(&self, view: CallView, phone: String) {
        let prev = self.view.replace(view);
        if prev.kind() != view.kind() {
            self.first_seen.set(now_ms());
            log::debug!("calls: phase {:?}", view.kind());
        }
        let card = view.kind().map(|kind| CallCard {
            kind,
            can_control: view.can_control(),
            phone,
            started_ms: match view {
                CallView::Ongoing { since_ms, .. } => call_started_ms(since_ms, self.first_seen.get(), now_ms()),
                _ => self.first_seen.get(),
            },
        });
        *self.card.borrow_mut() = card.clone();
        self.presenter.present(card);
        if prev != view {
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
        if design::demo::enabled() {
            self.ctx.toasts.info("Sample call: nothing was sent to a phone");
            return;
        }
        let action = match cmd {
            CallCommand::Answer => CallAction::Answer,
            CallCommand::End => CallAction::End,
        };
        let toasts = Rc::clone(&self.ctx.toasts);
        self.ctx.hub.call_quiet(
            move |c| async move { c.call_control(action).await },
            move |e| toasts.info(&format!("Call control failed: {}", error_text(&e))),
        );
    }

    /// Demo runs (`CONDUIT_DEMO=1` plus `CONDUIT_DEMO_CALL=incoming|ongoing`): a labelled sample
    /// call for screenshots. Nothing reaches a phone.
    fn start_demo(self: &Rc<Self>) {
        let view = match std::env::var("CONDUIT_DEMO_CALL").ok().as_deref() {
            Some("incoming") => CallView::Ringing { incoming: true, can_control: true },
            Some("ongoing") => CallView::Ongoing { can_control: true, since_ms: now_ms() - 83_000 },
            _ => return,
        };
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(std::time::Duration::from_millis(1500), move || {
            if let Some(this) = weak.upgrade() {
                this.apply(view, design::demo::DEVICE_NAME.to_owned());
            }
        });
    }

    /// A compact Lens pill for a header or the Home page: hidden without a call; while ringing it
    /// shows "Incoming call" with Decline / Answer, during a call "On a call 3:12" with End.
    pub fn indicator(self: &Rc<Self>) -> gtk::Widget {
        install_css();
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        root.add_css_class("cg-call-indicator");
        root.set_valign(gtk::Align::Center);
        root.set_visible(false);
        let tile = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        tile.add_css_class("cg-icon-tile");
        tile.add_css_class("cg-accent");
        tile.set_size_request(32, 32);
        tile.set_valign(gtk::Align::Center);
        let glyph = design::icon(call_symbol(None), 17, true);
        tile.append(&glyph);
        centre_in_tile(&tile, &glyph);
        root.append(&tile);
        let title = gtk::Label::new(None);
        title.add_css_class("cg-row-title");
        title.add_css_class("cg-ink-strong");
        title.set_use_markup(false);
        root.append(&title);
        let timer = gtk::Label::new(None);
        timer.add_css_class("cg-row-title");
        timer.add_css_class("cg-numeric");
        timer.add_css_class("cg-ink-muted");
        root.append(&timer);
        let end_symbol = if design::fonts::status().symbols { "call_end" } else { design::icon::sym::CLOSE };
        let end = icon_btn(end_symbol, "End call", false);
        end.add_css_class("cg-call-end-btn");
        let answer = icon_btn(call_symbol(Some(CallKind::Incoming)), "Answer", true);
        root.append(&end);
        root.append(&answer);
        {
            let weak = Rc::downgrade(self);
            end.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.end();
                }
            });
            let weak = Rc::downgrade(self);
            answer.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.answer();
                }
            });
        }

        let ticking = Rc::new(Cell::new(false));
        let render: Rc<dyn Fn()> = {
            let weak = Rc::downgrade(self);
            let (root, title, timer, end, answer) =
                (root.downgrade(), title.downgrade(), timer.downgrade(), end.downgrade(), answer.downgrade());
            let ticking = Rc::clone(&ticking);
            Rc::new(move || {
                let (Some(this), Some(root), Some(title), Some(timer), Some(end), Some(answer)) =
                    (weak.upgrade(), root.upgrade(), title.upgrade(), timer.upgrade(), end.upgrade(), answer.upgrade())
                else {
                    return;
                };
                let card = this.card();
                root.set_visible(card.is_some());
                let Some(card) = card else { return };
                title.set_text(call_headline(card.kind));
                let ongoing = card.kind == CallKind::Ongoing;
                timer.set_visible(ongoing);
                if ongoing {
                    timer.set_text(&call_elapsed(card.started_ms, now_ms()));
                }
                let ringing_in = card.kind == CallKind::Incoming;
                end.set_visible(card.can_control);
                set_accessible_label(&end, if ringing_in { "Decline call" } else { "End call" }, true);
                answer.set_visible(card.can_control && ringing_in);
                set_accessible_label(&root, &format!("{} on {}", call_headline(card.kind), card.phone), false);
                if ongoing && !ticking.replace(true) {
                    let weak = Rc::downgrade(&this);
                    let timer = timer.downgrade();
                    let ticking = Rc::clone(&ticking);
                    // Ends itself (Break, never removed from outside) once the call or the label
                    // is gone.
                    glib::timeout_add_seconds_local(1, move || {
                        let card = weak.upgrade().and_then(|t| t.card());
                        match (card, timer.upgrade()) {
                            (Some(c), Some(l)) if c.kind == CallKind::Ongoing => {
                                l.set_text(&call_elapsed(c.started_ms, now_ms()));
                                glib::ControlFlow::Continue
                            }
                            _ => {
                                ticking.set(false);
                                glib::ControlFlow::Break
                            }
                        }
                    });
                }
            })
        };
        render();
        let r = Rc::clone(&render);
        let _ = self.observers.add(move || r());
        root.upcast()
    }
}

/// The Settings switch for call alerts, styled like the other Settings rows (place it in the
/// "Alerts and clipboard" list; that list's row activation toggles the switch). The subtitle
/// turns into honest guidance when the phone side is off.
pub fn call_alerts_row(ctx: &Ctx) -> gtk::ListBoxRow {
    const TITLE: &str = "Call Alerts";
    const SUBTITLE: &str =
        "Incoming calls with Answer and Decline, and the call in progress. The phone never shares who is calling.";
    let r = crate::ui::settings::SettingRow::new(Some(call_symbol(None)), TITLE, SUBTITLE);
    let sw = crate::ui::settings::row_switch(call_alerts_on(&ctx.settings.borrow().extra), TITLE);
    r.set_trailing(&sw);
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
        let note = sw.is_active().then(|| phone_call_status(d.telemetry.as_ref().map(|t| &t.call))).flatten();
        l.set_text(note.unwrap_or(SUBTITLE));
        l.set_visible(true);
    });
    let state = Rc::clone(&ctx.state);
    r.row.connect_destroy(move |_| state.unlisten(id));
    r.row
}

const CSS: &str = r#"
.cg-call-indicator {
  padding: 4px 4px 4px 6px;
  border-radius: 999px;
  background-color: @cg_tile;
  box-shadow: inset 0 1px @cg_rim_soft;
}
.cg-call-indicator .cg-icon-tile { border-radius: 999px; }
.cg-call-indicator button.cg-call-end-btn { background-color: alpha(@cg_error, 0.16); color: @cg_error; }
.cg-call-indicator button.cg-call-end-btn:hover { background-color: alpha(@cg_error, 0.26); }
"#;

fn install_css() {
    thread_local! {
        static DONE: Cell<bool> = const { Cell::new(false) };
    }
    if DONE.with(|d| d.replace(true)) {
        return;
    }
    let Some(display) = gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 2);
}

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_ffi::{BatteryInfo, ChargeSource, MediaInfo};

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
        assert_eq!(call_view(true, Some(&up), false), CallView::Ongoing { can_control: true, since_ms: 1_000 });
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
        assert!(phone_call_status(Some(&c)).is_some_and(|s| s.contains("Phone permission")));
        c.enabled = false;
        assert!(phone_call_status(Some(&c)).is_some_and(|s| s.contains("off in the Conduit phone app")));
        c.supported = false;
        assert!(phone_call_status(Some(&c)).is_some_and(|s| s.contains("no telephony")));
    }
}

//! Live phone alerts and short in-app messages.
//!
//! macOS shows phone alerts in non-activating `NSPanel` toasts. Wayland gives clients no free
//! positioning, so on Linux the notification server is the floating surface:
//! `conduit_platform::notify` (org.freedesktop.Notifications, with actions and `inline-reply`)
//! when a daemon answers, else an `adw::Toast` in the main window. The daemon's action and reply
//! signals are routed back to the phone through the `ClientHub` (`invoke_notification_action`,
//! `reply_notification`), and an alert the phone removes is closed here too.
//!
//! In-app toasts are Lens glass (`cg-toasts`, styled from the design system's `@cg_*` colours):
//! a floating tinted slab with a rim light and a soft shadow. A phone alert's toast carries the
//! sender's picture or the app's icon, the text, a code to copy and what the app offers ([`card`]; a one-time code
//! is masked only while Privacy Blur is on).
//!
//! Privacy: notification text and OTPs go to the notification server / toast only, never to a
//! log. Reply text is passed straight to the core and dropped.

mod card;

pub use card::AlertLooks;

use crate::client::{error_text, ClientHub};
use crate::design::{self, icon::sym, widgets::lens::centre_in_tile};
use crate::features::calls::sound::rules::{Place, Standing};
use crate::features::notifications::{drawn_code, drawn_text, is_local_key};
use crate::features::transfers::is_private;
use conduit_ffi::{CallControlsInfo, CallRoute, NotificationItem};
use conduit_platform::notify::{Alert, Notifier, NotifierEvent};
use conduit_platform::settings::Settings;
use adw::prelude::*;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// Action key: a click on the bubble. It opens on the phone what the alert is about, a test alert Conduit's window.
pub const ACTION_DEFAULT: &str = "default";
/// Action key: copy the one-time code.
pub const ACTION_COPY_OTP: &str = "copy-otp";
/// Prefix of the phone's own actions: `act:<index>`.
pub const ACTION_PHONE_PREFIX: &str = "act:";
/// Action key: write a reply in a small window (a daemon with its own reply field gets that instead).
pub const ACTION_REPLY: &str = "reply";
/// Action key: the same as a button, for those who don't think of clicking the bubble.
pub const ACTION_OPEN_PHONE: &str = "open-phone";
/// Action key: dismiss the alert on the phone.
pub const ACTION_DISMISS: &str = "dismiss";
/// The button of [`Toasts::offer`].
const ACTION_OFFER: &str = "offer";
/// The app's own actions one alert offers, and how much of a title fits, as on the Mac.
const APP_ACTIONS: usize = 2;
const APP_ACTION_CHARS: usize = 18;
/// Buttons GNOME Shell draws; it leaves out the rest without a word.
const GNOME_BUTTONS: usize = 3;

/// What to show for one phone alert, independent of the surface (unit-tested).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertPlan {
    pub app_name: String,
    pub summary: String,
    pub body: String,
    /// `(key, label)` pairs; `default` first.
    pub actions: Vec<(String, String)>,
    /// The phone action that accepts free text, if any.
    pub reply_index: Option<u8>,
    pub otp: Option<String>,
    /// Hidden for privacy: only the app is named.
    pub hidden: bool,
    pub posted_ms: i64,
}

/// Builds the alert for `item`. Redacted items show only the app name. Open on Phone and Dismiss are
/// always there, as on the Mac (a test alert has no app to open).
pub fn plan_alert(item: &NotificationItem) -> AlertPlan {
    let app_name = if item.app_label.trim().is_empty() {
        item.package.clone()
    } else {
        item.app_label.clone()
    };
    let opens = !is_local_key(&item.key);
    let click = if opens { "Open on Phone" } else { "Open Conduit" };
    let mut actions = vec![(ACTION_DEFAULT.to_owned(), click.to_owned())];
    let mut ends = vec![(ACTION_DISMISS.to_owned(), "Dismiss".to_owned())];
    if opens {
        ends.insert(0, (ACTION_OPEN_PHONE.to_owned(), "Open on Phone".to_owned()));
    }
    if item.redacted {
        actions.append(&mut ends);
        return AlertPlan {
            app_name: app_name.clone(),
            summary: app_name,
            body: "Hidden for privacy".to_owned(),
            actions,
            reply_index: None,
            otp: None,
            hidden: true,
            posted_ms: item.post_time_ms,
        };
    }
    if let Some(otp) = &item.otp {
        actions.push((ACTION_COPY_OTP.to_owned(), format!("Copy {otp}")));
    }
    let reply_index = item.actions.iter().find(|a| a.has_reply).map(|a| a.index);
    if reply_index.is_some() {
        actions.push((ACTION_REPLY.to_owned(), "Reply".to_owned()));
    }
    for a in item.actions.iter().filter(|a| !a.has_reply && !a.title.trim().is_empty()).take(APP_ACTIONS) {
        let title = a.title.chars().take(APP_ACTION_CHARS).collect();
        actions.push((format!("{ACTION_PHONE_PREFIX}{}", a.index), title));
    }
    actions.append(&mut ends);
    let summary = if item.title.trim().is_empty() {
        app_name.clone()
    } else {
        item.title.clone()
    };
    AlertPlan {
        app_name,
        summary,
        body: item.text.clone(),
        actions,
        reply_index,
        otp: item.otp.clone(),
        hidden: false,
        posted_ms: item.post_time_ms,
    }
}

/// The buttons for one notification server: without Reply where it has its own reply field, and at
/// most `limit` of them (the click on the bubble is not one). Open on Phone goes first, which that click
/// does, then the app's own actions, then Dismiss, which the bubble's close button is close to.
fn daemon_actions(mut actions: Vec<(String, String)>, own_reply: bool, limit: Option<usize>) -> Vec<(String, String)> {
    if own_reply {
        actions.retain(|(k, _)| k != ACTION_REPLY);
    }
    let Some(limit) = limit else { return actions };
    while actions.iter().filter(|(k, _)| k != ACTION_DEFAULT).count() > limit {
        let spare = actions
            .iter()
            .rposition(|(k, _)| k == ACTION_OPEN_PHONE)
            .or_else(|| actions.iter().rposition(|(k, _)| k.starts_with(ACTION_PHONE_PREFIX)))
            .or_else(|| actions.iter().rposition(|(k, _)| k == ACTION_DISMISS))
            .or_else(|| actions.iter().rposition(|(k, _)| k != ACTION_DEFAULT));
        let Some(i) = spare else { break };
        actions.remove(i);
    }
    actions
}

/// Parses `act:<index>`.
pub fn parse_phone_action(key: &str) -> Option<u8> {
    key.strip_prefix(ACTION_PHONE_PREFIX)?.parse().ok()
}

/// An alert on screen: what its buttons need.
#[derive(Clone)]
struct Live {
    key: String,
    package: String,
    app_name: String,
    /// Who or what it is about, for the reply window.
    title: String,
    otp: Option<String>,
    reply_index: Option<u8>,
    /// The hub's generation it came in: after another phone took over, nothing goes to that one.
    generation: u64,
}

/// A button whose work is not done here (`features::start` answers it).
pub enum AlertCommand {
    CopyCode(String),
    /// Open on the phone what the alert is about.
    OpenOnPhone { key: String, package: String },
    /// Drop a test alert, which the phone does not know.
    DropLocal(String),
}

pub type AlertHandler = Rc<dyn Fn(AlertCommand)>;

/// Finds the pictures of an alert, and answers soon: the alert waits for them.
pub type AlertPainter = Rc<dyn Fn(&NotificationItem, Box<dyn FnOnce(AlertLooks)>)>;

pub struct Toasts {
    app: adw::Application,
    hub: Rc<ClientHub>,
    settings: Rc<RefCell<Settings>>,
    /// The main window's, then Settings'.
    overlays: RefCell<Vec<glib::WeakRef<adw::ToastOverlay>>>,
    notifier: RefCell<Option<Arc<Notifier>>>,
    live: RefCell<HashMap<u32, Live>>,
    /// Alerts shown in the window, by their key.
    in_window: RefCell<Vec<(String, glib::WeakRef<adw::Toast>)>>,
    alert_view: RefCell<Option<AlertView>>,
    alert_handler: RefCell<Option<AlertHandler>>,
    alert_painter: RefCell<Option<AlertPainter>>,
    /// Alerts whose pictures are on their way, by key: the turn of the newest.
    waiting: RefCell<HashMap<String, u64>>,
    turn: Cell<u64>,
    /// What the button of a message outside the window does ([`Toasts::offer`]).
    offers: RefCell<HashMap<u32, Rc<dyn Fn()>>>,
    /// The last notification of [`Toasts::tell`], or 0.
    told: Cell<u32>,
    /// A ringing call has its own notice: the phone app's alert would say it twice.
    call_rings: Cell<bool>,
}

/// Another place that shows alerts (PC Mode's window). `true`: the user sees it there, so it is not
/// shown a second time.
pub type AlertView = Rc<dyn Fn(&NotificationItem) -> bool>;

impl Toasts {
    pub fn new(
        app: &adw::Application,
        hub: Rc<ClientHub>,
        settings: Rc<RefCell<Settings>>,
    ) -> Rc<Self> {
        Rc::new(Self {
            app: app.clone(),
            hub,
            settings,
            overlays: RefCell::default(),
            notifier: RefCell::new(None),
            live: RefCell::new(HashMap::new()),
            in_window: RefCell::default(),
            alert_view: RefCell::new(None),
            alert_handler: RefCell::new(None),
            alert_painter: RefCell::new(None),
            waiting: RefCell::default(),
            turn: Cell::new(0),
            offers: RefCell::default(),
            told: Cell::new(0),
            call_rings: Cell::new(false),
        })
    }

    pub fn set_alert_view(&self, view: Option<AlertView>) {
        *self.alert_view.borrow_mut() = view;
    }

    pub fn set_alert_handler(&self, handler: AlertHandler) {
        *self.alert_handler.borrow_mut() = Some(handler);
    }

    pub fn set_alert_painter(&self, painter: AlertPainter) {
        *self.alert_painter.borrow_mut() = Some(painter);
    }

    /// A window's overlay for in-app toasts, the main window's first.
    pub fn set_overlay(&self, overlay: &adw::ToastOverlay) {
        install_css();
        overlay.add_css_class(OVERLAY_CLASS);
        self.overlays.borrow_mut().push(overlay.downgrade());
    }

    /// Where a message is seen: the window in front, else the main one.
    fn overlay(&self) -> glib::WeakRef<adw::ToastOverlay> {
        let all = self.overlays.borrow();
        let front = |w: &&glib::WeakRef<adw::ToastOverlay>| {
            let window = w.upgrade().and_then(|o| o.root()).and_downcast::<gtk::Window>();
            window.is_some_and(|w| w.is_active())
        };
        all.iter().find(front).or_else(|| all.first()).cloned().unwrap_or_default()
    }

    /// Connects to the session notification daemon on the hub runtime (zbus needs tokio).
    /// `done(true)` when a daemon answered; its action and reply signals are then routed back to
    /// the phone.
    pub fn connect_daemon(self: &Rc<Self>, done: impl FnOnce(bool) + 'static) {
        let this = Rc::clone(self);
        self.hub.spawn(
            async {
                match Notifier::connect().await {
                    Ok(n) if n.available() => Some(Arc::new(n)),
                    _ => None,
                }
            },
            move |n: Option<Arc<Notifier>>| {
                let ok = n.is_some();
                if let Some(n) = n {
                    this.listen_daemon(&n);
                    *this.notifier.borrow_mut() = Some(n);
                }
                done(ok);
            },
        );
    }

    fn listen_daemon(self: &Rc<Self>, n: &Arc<Notifier>) {
        // tokio's broadcast receiver is executor-agnostic: it is drained on the GLib loop.
        let mut rx = n.events();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            loop {
                match rx.recv().await {
                    Ok(ev) => {
                        let Some(this) = weak.upgrade() else { break };
                        this.on_daemon_event(ev);
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }

    fn on_daemon_event(self: &Rc<Self>, ev: NotifierEvent) {
        match ev {
            NotifierEvent::Action { id, key } => {
                let offer = self.offers.borrow_mut().remove(&id);
                if let Some(take) = offer {
                    return if key == ACTION_OFFER { take() } else { self.app.activate() };
                }
                let Some(at) = self.live.borrow().get(&id).cloned() else { return };
                self.press(&key, at);
            }
            NotifierEvent::Reply { id, text } => {
                let Some(at) = self.live.borrow().get(&id).cloned() else { return };
                if at.reply_index.is_some() {
                    self.send_reply(at, text);
                }
            }
            NotifierEvent::Closed { id } => {
                self.live.borrow_mut().remove(&id);
                self.offers.borrow_mut().remove(&id);
            }
        }
    }

    /// A button of the alert `at` was pressed.
    fn press(self: &Rc<Self>, action: &str, at: Live) {
        let ask = |c: AlertCommand| {
            let handler = self.alert_handler.borrow().clone();
            if let Some(h) = handler {
                h(c);
            }
        };
        match action {
            ACTION_DEFAULT if is_local_key(&at.key) => self.app.activate(),
            ACTION_COPY_OTP => {
                if let Some(code) = at.otp {
                    ask(AlertCommand::CopyCode(code));
                }
            }
            ACTION_REPLY => self.ask_reply(at, "", None),
            ACTION_DEFAULT | ACTION_OPEN_PHONE => ask(AlertCommand::OpenOnPhone { key: at.key, package: at.package }),
            ACTION_DISMISS if is_local_key(&at.key) => ask(AlertCommand::DropLocal(at.key)),
            ACTION_DISMISS => {
                let weak = Rc::downgrade(self);
                self.hub.call_quiet(
                    move |c| async move { c.dismiss_notification(at.key).await },
                    move |e| problem(&weak, format!("Couldn't dismiss: {}", error_text(&e))),
                );
            }
            _ => {
                let Some(index) = parse_phone_action(action) else { return };
                let weak = Rc::downgrade(self);
                self.hub.call_quiet(
                    move |c| async move { c.invoke_notification_action(at.key, index).await },
                    move |e| problem(&weak, format!("Action failed: {}", error_text(&e))),
                );
            }
        }
    }

    fn send_reply(self: &Rc<Self>, at: Live, text: String) {
        if self.hub.generation() != at.generation {
            return problem(&Rc::downgrade(self), "Reply not sent: the connection to the phone changed".to_owned());
        }
        let (weak, key) = (Rc::downgrade(self), at.key.clone());
        let draft = text.clone();
        self.hub.call(
            move |c| async move { c.reply_notification(key, text).await },
            move |r| {
                let Some(this) = weak.upgrade() else { return };
                match r {
                    Ok(()) => this.info("Reply sent"),
                    // The words are kept, so they can be sent again.
                    Err(e) => this.ask_reply(at, &draft, Some(format!("Reply not sent: {}", error_text(&e)))),
                }
            },
        );
    }

    /// The reply field, for a server without one: in the window when it is in front, else in a small
    /// window of its own.
    fn ask_reply(self: &Rc<Self>, at: Live, draft: &str, problem: Option<String>) {
        let ask = adw::AlertDialog::new(Some(&format!("Reply to {}", at.title)), problem.as_deref());
        let entry = gtk::Entry::new();
        entry.set_text(draft);
        entry.set_placeholder_text(Some("Reply…"));
        entry.set_max_length(4096);
        entry.set_activates_default(true);
        entry.update_property(&[gtk::accessible::Property::Label(&format!("Reply to {}", at.app_name))]);
        ask.set_extra_child(Some(&entry));
        ask.add_response("cancel", "Cancel");
        ask.add_response("send", "Send");
        ask.set_response_appearance("send", adw::ResponseAppearance::Suggested);
        ask.set_default_response(Some("send"));
        ask.set_close_response("cancel");
        let ready = |e: &gtk::Entry| !e.text().trim().is_empty();
        ask.set_response_enabled("send", ready(&entry));
        let dialog = ask.downgrade();
        entry.connect_changed(move |e| {
            if let Some(d) = dialog.upgrade() {
                d.set_response_enabled("send", ready(e));
            }
        });
        let (weak, field) = (Rc::downgrade(self), entry.clone());
        ask.connect_response(Some("send"), move |_, _| {
            if let Some(this) = weak.upgrade() {
                this.send_reply(at.clone(), field.text().trim().to_owned());
            }
        });
        ask.present(self.front().as_ref());
        entry.grab_focus();
    }

    /// The window in front, if it is one of Conduit's.
    fn front(&self) -> Option<gtk::Window> {
        let window = self.overlay().upgrade()?.root().and_downcast::<gtk::Window>()?;
        window.is_active().then_some(window)
    }

    /// Shows a phone alert, honouring the Floating Alerts setting.
    pub fn alert(self: &Rc<Self>, item: &NotificationItem) {
        {
            let s = self.settings.borrow();
            if !s.floating_alerts {
                return;
            }
            if s.screenshot_popups && crate::features::notifications::repeats_screenshot(&item.package) {
                return;
            }
            if item.is_call && self.call_rings.get() {
                return;
            }
            // Per-app mute from the Alerts page: the alert is still listed, just not floated.
            if crate::features::notifications::muted_apps(&s.extra).contains(&item.package) {
                return;
            }
        }
        let view = self.alert_view.borrow().clone();
        if view.is_some_and(|v| v(item)) {
            return;
        }
        let painter = self.alert_painter.borrow().clone();
        let Some(paint) = painter else { return self.show_alert(item, AlertLooks::default()) };
        let turn = self.turn.get() + 1;
        self.turn.set(turn);
        self.waiting.borrow_mut().insert(item.key.clone(), turn);
        let (weak, item) = (Rc::downgrade(self), item.clone());
        let shown = item.clone();
        paint(
            &item,
            Box::new(move |looks| {
                let Some(this) = weak.upgrade() else { return };
                // The phone took it back, or a newer one of the same came meanwhile.
                if this.waiting.borrow().get(&shown.key) != Some(&turn) {
                    return;
                }
                this.waiting.borrow_mut().remove(&shown.key);
                this.show_alert(&shown, looks);
            }),
        );
    }

    fn show_alert(self: &Rc<Self>, item: &NotificationItem, looks: AlertLooks) {
        let plan = plan_alert(item);
        let live = Live {
            key: item.key.clone(),
            package: item.package.clone(),
            app_name: plan.app_name.clone(),
            title: plan.summary.clone(),
            otp: plan.otp.clone(),
            reply_index: plan.reply_index,
            generation: self.hub.generation(),
        };
        let notifier = self.notifier.borrow().clone();
        match notifier {
            Some(n) => self.alert_daemon(n, live, plan, &looks),
            None => self.alert_inline(live, plan, &looks),
        }
    }

    fn alert_daemon(self: &Rc<Self>, n: Arc<Notifier>, live: Live, plan: AlertPlan, looks: &AlertLooks) {
        let replaces = self
            .live
            .borrow()
            .iter()
            .find(|(_, l)| l.key == live.key)
            .map(|(id, _)| *id);
        let gnome = n.server_info().is_some_and(|s| s.name.eq_ignore_ascii_case("gnome-shell"));
        let actions = daemon_actions(plan.actions, n.supports_inline_reply(), gnome.then_some(GNOME_BUTTONS));
        let alert = Alert {
            app_name: plan.app_name,
            summary: plan.summary,
            body: plan.body,
            icon_png: looks.face().map(|t| t.save_to_png_bytes().to_vec()),
            actions,
            inline_reply: plan.reply_index.is_some(),
            replaces_id: replaces.unwrap_or(0),
            ..Default::default()
        };
        let (this, generation) = (Rc::clone(self), live.generation);
        self.hub.spawn(
            async move { n.show(&alert).await.ok() },
            move |id: Option<u32>| {
                if let Some(id) = id {
                    this.live.borrow_mut().insert(id, live);
                    // Another phone became the active one meanwhile: a reply would go to it.
                    if this.hub.generation() != generation {
                        this.retract_all();
                    }
                }
            },
        );
    }

    fn alert_inline(self: &Rc<Self>, live: Live, plan: AlertPlan, looks: &AlertLooks) {
        let Some(overlay) = self.overlay().upgrade() else {
            return;
        };
        // The plain title is the accessible text; the custom title is what is drawn.
        let line = if plan.summary == plan.app_name || plan.body.is_empty() {
            format!(
                "{}: {}",
                plan.app_name,
                if plan.body.is_empty() {
                    &plan.summary
                } else {
                    &plan.body
                }
            )
        } else {
            format!("{}: {}", plan.summary, plan.body)
        };
        let line = drawn_text(&line, plan.otp.as_deref(), is_private());
        let toast = adw::Toast::new(&first_line(&line, 120));
        toast.set_use_markup(false);
        toast.set_timeout(if plan.otp.is_some() { 15 } else { 6 });
        let (this, shown, at) = (Rc::downgrade(self), toast.downgrade(), live.clone());
        let press = Rc::new(move |action: &str| {
            if let Some(t) = shown.upgrade() {
                t.dismiss();
            }
            if let Some(this) = this.upgrade() {
                this.press(action, at.clone());
            }
        });
        toast.set_custom_title(Some(&card::window_card(&plan, looks, press)));
        self.drop_in_window(|key| key == live.key);
        self.in_window.borrow_mut().push((live.key, toast.downgrade()));
        overlay.add_toast(toast);
    }

    /// Closes the window's alerts `which` picks, and forgets those that are gone.
    fn drop_in_window(&self, which: impl Fn(&str) -> bool) {
        let mut gone = Vec::new();
        self.in_window.borrow_mut().retain(|(key, toast)| match toast.upgrade() {
            Some(t) if which(key) => {
                gone.push(t);
                false
            }
            t => t.is_some(),
        });
        for t in gone {
            t.dismiss();
        }
    }

    /// Another phone is the active one: close every bubble of the previous one.
    pub fn retract_all(&self) {
        self.waiting.borrow_mut().clear();
        self.drop_in_window(|_| true);
        let ids: Vec<u32> = self.live.borrow_mut().drain().map(|(id, _)| id).collect();
        let Some(n) = self.notifier.borrow().clone() else { return };
        self.hub.spawn(
            async move {
                for id in ids {
                    let _ = n.close(id).await;
                }
            },
            |_| {},
        );
    }

    /// The phone removed an alert: close its bubble.
    pub fn retract(&self, key: &str) {
        self.waiting.borrow_mut().remove(key);
        self.drop_in_window(|k| k == key);
        let id = self
            .live
            .borrow()
            .iter()
            .find(|(_, l)| l.key == key)
            .map(|(id, _)| *id);
        let (Some(id), Some(n)) = (id, self.notifier.borrow().clone()) else {
            return;
        };
        self.live.borrow_mut().remove(&id);
        self.hub.spawn(
            async move {
                let _ = n.close(id).await;
            },
            |_| {},
        );
    }

    /// The answer to something that also works with no window open, such as a shortcut: in the window when that
    /// is in front, else as a desktop notification that takes the last one's place (never phone content).
    pub fn tell(self: &Rc<Self>, text: &str) {
        let notifier = self.notifier.borrow().clone();
        let Some(n) = notifier.filter(|_| self.front().is_none()) else { return self.info(text) };
        let alert = Alert {
            app_name: "Conduit".into(),
            summary: "Conduit".into(),
            body: text.into(),
            replaces_id: self.told.get(),
            expire_timeout_ms: 4_000,
            ..Default::default()
        };
        let this = Rc::clone(self);
        self.hub.spawn(async move { n.show(&alert).await.ok() }, move |id: Option<u32>| this.told.set(id.unwrap_or(0)));
    }

    /// A short message in the window (never phone content).
    pub fn info(&self, text: &str) {
        show_in(&self.overlay(), text);
    }

    /// Something Conduit did by itself: a desktop notification, as no window may be open (never phone content).
    pub fn note(&self, title: &str, text: &str) {
        let Some(n) = self.notifier.borrow().clone() else {
            return self.info(&format!("{title}. {text}"));
        };
        let alert = Alert { app_name: "Conduit".into(), summary: title.into(), body: text.into(), ..Default::default() };
        self.hub.spawn(async move { n.show(&alert).await.is_ok() }, |_| {});
    }

    /// A message with one button that has to be seen whatever is open: in the window when that is in front,
    /// else as a desktop notification (never phone content).
    pub fn offer(self: &Rc<Self>, text: &str, button: &str, seconds: u32, on_click: impl Fn() + 'static) {
        let notifier = self.notifier.borrow().clone();
        let Some(n) = notifier.filter(|_| self.front().is_none()) else {
            self.action(text, button, seconds, on_click);
            return;
        };
        let alert = Alert {
            app_name: "Conduit".into(),
            summary: "Conduit".into(),
            body: text.into(),
            actions: vec![(ACTION_DEFAULT.into(), "Open Conduit".into()), (ACTION_OFFER.into(), button.into())],
            expire_timeout_ms: i32::try_from(seconds.saturating_mul(1000)).unwrap_or(-1),
            ..Default::default()
        };
        let this = Rc::clone(self);
        self.hub.spawn(async move { n.show(&alert).await.ok() }, move |id: Option<u32>| {
            if let Some(id) = id {
                this.offers.borrow_mut().insert(id, Rc::new(on_click));
            }
        });
    }

    /// A window toast with one button, e.g. "Phone is ringing" with Stop (never phone content).
    /// `timeout_s` 0 keeps it until the button is pressed or the caller dismisses the returned
    /// toast. `None` when the window has no overlay yet.
    pub fn action(
        &self,
        text: &str,
        button: &str,
        timeout_s: u32,
        on_click: impl Fn() + 'static,
    ) -> Option<adw::Toast> {
        let overlay = self.overlay().upgrade()?;
        let t = adw::Toast::new(text);
        t.set_use_markup(false);
        t.set_timeout(timeout_s);
        t.set_priority(adw::ToastPriority::High);
        t.set_button_label(Some(button));
        t.connect_button_clicked(move |_| on_click());
        overlay.add_toast(t.clone());
        Some(t)
    }
}

/// Something a bubble's button could not do. The bubble is gone by then, so it is said where the
/// user looks: in the window when it is in front, else by the notification server.
pub fn problem(toasts: &std::rc::Weak<Toasts>, text: String) {
    if let Some(this) = toasts.upgrade() {
        this.tell(&text);
    }
}

fn show_in(overlay: &glib::WeakRef<adw::ToastOverlay>, text: &str) {
    if let Some(o) = overlay.upgrade() {
        let t = adw::Toast::new(text);
        t.set_use_markup(false);
        o.add_toast(t);
    }
}

/// CSS class on the window's toast overlay.
const OVERLAY_CLASS: &str = "cg-toasts";

/// On the overlay of a window with a dock: toasts sit above it, not on it.
pub const OVER_DOCK_CLASS: &str = "cg-over-dock";

/// In-app toasts (colours from the design system's `@cg_*` names). Solid in both looks: they lie over text.
const CSS: &str = r#"
toastoverlay.cg-toasts > toast {
  margin: 18px;
  min-height: 52px;
  padding: 6px 6px 6px 14px;
  border-radius: 26px;
  background-color: @cg_solid;
  background-image: none;
  color: @cg_ink;
  box-shadow: inset 0 1px @cg_rim, inset 0 -1px @cg_shade, 0 18px 40px -10px @cg_lens_shadow, 0 1px 2px @cg_lens_shadow;
}
toastoverlay.cg-toasts.cg-over-dock > toast { margin-bottom: 88px; }
toastoverlay.cg-toasts > toast .heading { font-weight: 600; color: @cg_ink_strong; }
toastoverlay.cg-toasts > toast button {
  min-height: 40px;
  padding: 0 16px;
  border-radius: 999px;
  background-color: @cg_accent_soft;
  background-image: none;
  border: none;
  box-shadow: none;
  color: @cg_accent_soft_ink;
  font-weight: 600;
}
toastoverlay.cg-toasts > toast .cg-toast-actions > flowboxchild { padding: 0; }
toastoverlay.cg-toasts > toast .cg-toast-actions button, toastoverlay.cg-toasts > toast .cg-toast-code button { min-height: 32px; padding: 0 13px; }
toastoverlay.cg-toasts > toast button.cg-toast-main { background-color: @cg_accent; color: @cg_on_accent; }
toastoverlay.cg-toasts > toast button.cg-toast-main:hover { background-color: alpha(@cg_accent, 0.88); }
.cg-toast-alert { padding: 9px 0; }
.cg-toast-face { border-radius: 11px; }
.cg-toast-code { padding: 6px 6px 6px 14px; border-radius: 15px; background-color: alpha(@cg_ink, 0.07); }
.cg-toast-digits { font-size: 23px; font-weight: 600; letter-spacing: 2.5px; font-feature-settings: "tnum"; color: @cg_ink_strong; }
toastoverlay.cg-toasts > toast button:hover { background-color: @cg_accent_soft_hover; }
toastoverlay.cg-toasts > toast button.circular {
  min-width: 40px;
  padding: 0;
  background-color: transparent;
  color: @cg_ink_muted;
}
toastoverlay.cg-toasts > toast button.circular:hover { background-color: alpha(@cg_ink, 0.08); color: @cg_ink_strong; }
toastoverlay.cg-toasts > toast button:focus-visible { outline: 2px solid @cg_lens_accent; outline-offset: 2px; }
"#;

fn install_css() {
    if design::mac::enabled() {
        return crate::ui::mac::style::install();
    }
    thread_local! {
        static DONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if DONE.with(|d| d.replace(true)) {
        return;
    }
    let Some(display) = gdk::Display::default() else {
        return;
    };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 3,
    );
}

/// Copies `text` to the desktop clipboard through GDK.
pub fn copy_text(text: &str) {
    if let Some(display) = gdk::Display::default() {
        display.clipboard().set_text(text);
    }
}

/// The first line of `s`, cut at `max` characters with an ellipsis.
pub fn first_line(s: &str, max: usize) -> String {
    let line = s.lines().next().unwrap_or("");
    if line.chars().count() <= max {
        return line.to_owned();
    }
    let mut out: String = line.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

// ---- Calls: incoming-call alert and ongoing-call notice ------------------------------------------
//
// Opt-in call awareness (`features::calls` decides what to show; this section only presents it).
// The phone reports phase and direction only. Who is calling comes from the call's alert and is shown
// here, never logged.
//
// * Ringing: a critical, persistent daemon notification with Answer / Decline when a daemon
//   answers, else a persistent Lens banner in the window with the same two pills.
// * Off-hook: a low-urgency, persistent daemon notification ("On a call", End) that replaces the
//   ringing one in place, else a short Lens banner with a live timer and End. The banner is
//   transient so it never holds the window's toast queue for a whole call; the persistent
//   in-window indicator is `features::calls::CallAwareness::indicator`.

/// Action key: answer the ringing call.
pub const ACTION_CALL_ANSWER: &str = "call-answer";
/// Action key: decline the ringing call, or end the current one.
pub const ACTION_CALL_END: &str = "call-end";
const ACTION_CALL_MUTE: &str = "call-mute";
const ACTION_CALL_UNMUTE: &str = "call-unmute";
const ACTION_CALL_HERE: &str = "call-here";
const ACTION_CALL_THERE: &str = "call-there";
const ACTION_CALL_STOP_RECORDING: &str = "call-stop-recording";
/// Action keys: where the call is heard.
const ACTION_CALL_ROUTES: [(CallRoute, &str); 4] = [
    (CallRoute::Earpiece, "call-to-phone"),
    (CallRoute::Bluetooth, "call-to-bluetooth"),
    (CallRoute::Headset, "call-to-headset"),
    (CallRoute::Speaker, "call-to-speaker"),
];

/// Seconds an in-window ongoing-call banner stays up.
const CALL_BANNER_SECS: u32 = 10;

/// What the phone's call is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallKind {
    /// Ringing, incoming.
    Incoming,
    /// Ringing, outgoing (Android reports dialing as off-hook, so this is rare).
    Outgoing,
    /// Off-hook: answered or placed.
    Ongoing,
}

/// One call to present. `started_ms` is local epoch milliseconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallCard {
    pub kind: CallKind,
    /// The phone holds Answer-phone-calls permission (Answer / End work).
    pub can_control: bool,
    pub phone: String,
    /// Who is calling, if the phone's own alert says so and it may be shown.
    pub caller: Option<String>,
    pub started_ms: i64,
    /// It rang here or was started here: then it stays on screen until it ends, as on the Mac.
    pub rang_here: bool,
    /// While it is up: what the phone lets this computer do with it. `None` from an older phone app.
    pub controls: Option<CallControlsInfo>,
    /// Its sound on this computer.
    pub sound: Standing,
}

impl CallCard {
    /// The same call, whatever was learned about it meanwhile.
    fn is_same_call(&self, other: &CallCard) -> bool {
        self.kind == other.kind && self.phone == other.phone && self.started_ms == other.started_ms
    }
}

/// A user request from a call surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallCommand {
    Answer,
    /// Decline while ringing, hang up otherwise (the phone's `endCall`).
    End,
    Mute(bool),
    Hold(bool),
    Key(char),
    Route(CallRoute),
    /// With this computer's microphone and speakers.
    TalkHere,
    TalkOnPhone,
    StopRecording,
}

/// Two places need one button only, which goes to the other one; more need a list.
pub fn speaker_switches_to(c: &CallControlsInfo) -> Option<CallRoute> {
    match c.routes[..] {
        [a, b] if c.can_route && (a == CallRoute::Speaker || b == CallRoute::Speaker) => {
            let other = if a == CallRoute::Speaker { b } else { a };
            Some(if c.route == Some(CallRoute::Speaker) { other } else { CallRoute::Speaker })
        }
        _ => None,
    }
}

/// `On hold · Muted`, or nothing.
pub fn call_standing(c: Option<&CallControlsInfo>) -> Vec<&'static str> {
    let on = |f: fn(&CallControlsInfo) -> bool, words| c.is_some_and(f).then_some(words);
    [on(|c| c.is_on_hold, "On hold"), on(|c| c.is_muted, "Muted")].into_iter().flatten().collect()
}

/// Where it is, when that is here.
pub fn call_place(c: &CallCard) -> Option<&'static str> {
    (c.sound.place == Place::Here).then_some("On this computer")
}

/// Daemon text and actions for a call (pure, unit-tested).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallPlan {
    pub summary: String,
    pub body: String,
    /// `(key, label)` pairs; `default` first.
    pub actions: Vec<(String, String)>,
    /// Stays on screen until it ends or is closed.
    pub critical: bool,
}

/// The headline for a call.
pub fn call_headline(kind: CallKind) -> &'static str {
    match kind {
        CallKind::Incoming => "Incoming call",
        CallKind::Outgoing => "Calling",
        CallKind::Ongoing => "On a call",
    }
}

/// Builds the daemon notification for `card`. `since` is the local start time ("14:02").
pub fn plan_call(card: &CallCard, since: &str) -> CallPlan {
    let mut actions = vec![(ACTION_DEFAULT.to_owned(), "Open Conduit".to_owned())];
    let phone = if card.phone.trim().is_empty() { "the phone" } else { card.phone.as_str() };
    let headline = call_headline(card.kind);
    let state = match (card.kind, &card.caller) {
        (CallKind::Incoming, None) => format!("Ringing on {phone}"),
        (CallKind::Incoming, Some(_)) => format!("{headline} on {phone}"),
        (_, None) => format!("On {phone} since {since}"),
        (_, Some(_)) => format!("{headline} on {phone} since {since}"),
    };
    let state = std::iter::once(state.as_str())
        .chain(call_standing(card.controls.as_ref()))
        .chain(call_place(card))
        .chain(card.sound.recording_since.map(|_| "Recording"))
        .collect::<Vec<_>>()
        .join(" · ");
    let body = match (card.can_control, card.kind) {
        (true, _) => state,
        (false, CallKind::Incoming) => format!("{state}. Answer it on the phone."),
        (false, _) => format!("{state}. End it on the phone."),
    };
    if card.can_control {
        if card.kind == CallKind::Incoming {
            actions.push((ACTION_CALL_ANSWER.to_owned(), "Answer".to_owned()));
            actions.push((ACTION_CALL_END.to_owned(), "Decline".to_owned()));
        } else {
            // GNOME shows three.
            if let Some(c) = card.controls.as_ref() {
                if c.can_mute {
                    let (key, label) = if c.is_muted { (ACTION_CALL_UNMUTE, "Unmute") } else { (ACTION_CALL_MUTE, "Mute") };
                    actions.push((key.to_owned(), label.to_owned()));
                }
                if let Some((to, key)) = speaker_switches_to(c).and_then(|to| ACTION_CALL_ROUTES.into_iter().find(|(r, _)| *r == to)) {
                    actions.push((key.to_owned(), if to == CallRoute::Speaker { "Speaker" } else { "Speaker off" }.to_owned()));
                }
            }
            if card.sound.place != Place::Phone {
                actions.push((ACTION_CALL_THERE.to_owned(), "Back to phone".to_owned()));
            }
            actions.push((ACTION_CALL_END.to_owned(), "End call".to_owned()));
        }
    }
    if card.sound.is_recording() {
        actions.push((ACTION_CALL_STOP_RECORDING.to_owned(), "Stop recording".to_owned()));
    }
    if card.sound.can_talk && card.sound.place == Place::Phone {
        actions.push((ACTION_CALL_HERE.to_owned(), "Talk on this computer".to_owned()));
    }
    CallPlan {
        summary: card.caller.clone().unwrap_or_else(|| headline.to_owned()),
        body,
        actions,
        critical: card.kind == CallKind::Incoming || card.kind == CallKind::Ongoing && card.rang_here || card.sound.is_active(),
    }
}

/// Maps a daemon action key to a call command.
pub fn parse_call_action(key: &str) -> Option<CallCommand> {
    match key {
        ACTION_CALL_ANSWER => Some(CallCommand::Answer),
        ACTION_CALL_END => Some(CallCommand::End),
        ACTION_CALL_MUTE => Some(CallCommand::Mute(true)),
        ACTION_CALL_UNMUTE => Some(CallCommand::Mute(false)),
        ACTION_CALL_HERE => Some(CallCommand::TalkHere),
        ACTION_CALL_THERE => Some(CallCommand::TalkOnPhone),
        ACTION_CALL_STOP_RECORDING => Some(CallCommand::StopRecording),
        _ => ACTION_CALL_ROUTES.into_iter().find(|(_, k)| *k == key).map(|(to, _)| CallCommand::Route(to)),
    }
}

/// Call duration as `m:ss`, or `h:mm:ss` past an hour. Negative spans read as `0:00`.
pub fn call_elapsed(started_ms: i64, now_ms: i64) -> String {
    let secs = (now_ms.saturating_sub(started_ms)).max(0) / 1000;
    let (h, m, s) = (secs / 3600, (secs / 60) % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Local wall-clock `HH:MM` for epoch milliseconds (empty if GLib cannot convert it).
pub fn local_clock(epoch_ms: i64) -> String {
    glib::DateTime::from_unix_local(epoch_ms / 1000)
        .and_then(|d| d.format("%H:%M"))
        .map(|s| s.to_string())
        .unwrap_or_default()
}

/// Local epoch milliseconds now.
pub fn now_ms() -> i64 {
    glib::real_time() / 1000
}

/// The Material symbol for a call surface, falling back to a glyph with an Adwaita equivalent when
/// the symbol font is missing.
pub fn call_symbol(kind: Option<CallKind>) -> &'static str {
    if !design::fonts::status().symbols {
        return sym::RING;
    }
    match kind {
        Some(CallKind::Incoming) | None => "call",
        Some(CallKind::Outgoing) | Some(CallKind::Ongoing) => "phone_in_talk",
    }
}

type CallHandler = Box<dyn Fn(CallCommand)>;

/// Presents at most one call at a time on the daemon or in the window. Owned by
/// `features::calls::CallAwareness`; `on_command` sends Answer / End to the phone.
pub struct CallPresenter {
    toasts: Rc<Toasts>,
    on_command: CallHandler,
    card: RefCell<Option<CallCard>>,
    /// Bumped on every change; a daemon `show` that finishes late for an old card is closed.
    gen: std::cell::Cell<u64>,
    daemon_id: std::cell::Cell<Option<u32>>,
    /// The user closed it: it does not come back for this call.
    closed: std::cell::Cell<bool>,
    /// One of its buttons was just pressed: servers that don't know `resident` close it then.
    pressed: std::cell::Cell<bool>,
    /// When the notification was last put up.
    shown_at: std::cell::Cell<i64>,
    listening: std::cell::Cell<bool>,
    toast: RefCell<Option<adw::Toast>>,
    tick: RefCell<Option<glib::SourceId>>,
}

impl CallPresenter {
    pub fn new(toasts: &Rc<Toasts>, on_command: impl Fn(CallCommand) + 'static) -> Rc<Self> {
        Rc::new(Self {
            toasts: Rc::clone(toasts),
            on_command: Box::new(on_command),
            card: RefCell::new(None),
            gen: std::cell::Cell::new(0),
            daemon_id: std::cell::Cell::new(None),
            closed: std::cell::Cell::new(false),
            pressed: std::cell::Cell::new(false),
            shown_at: std::cell::Cell::new(0),
            listening: std::cell::Cell::new(false),
            toast: RefCell::new(None),
            tick: RefCell::new(None),
        })
    }

    /// Shows `card` (or clears every call surface for `None`). Repeating the current card is a
    /// no-op, so telemetry refreshes do not re-alert.
    pub fn present(self: &Rc<Self>, card: Option<CallCard>) {
        if *self.card.borrow() == card {
            return;
        }
        let is_news = !matches!((self.card.borrow().as_ref(), card.as_ref()), (Some(old), Some(new)) if new.is_same_call(old));
        let was_active = self.card.borrow().as_ref().is_some_and(|c| c.sound.is_active());
        let is_news = is_news || !was_active && card.as_ref().is_some_and(|c| c.sound.is_active());
        *self.card.borrow_mut() = card.clone();
        self.pressed.set(false);
        self.toasts.call_rings.set(card.as_ref().is_some_and(|c| c.kind == CallKind::Incoming));
        if is_news {
            self.closed.set(false);
        } else if self.closed.get() {
            return;
        }
        let gen = self.gen.get() + 1;
        self.gen.set(gen);
        self.clear_banner();
        let notifier = self.toasts.notifier.borrow().clone();
        match (card, notifier) {
            (None, _) => self.close_daemon(),
            (Some(c), Some(n)) => self.show_daemon(n, c, gen),
            (Some(c), None) => {
                self.close_daemon();
                self.show_banner(&c);
            }
        }
    }

    fn show_daemon(self: &Rc<Self>, n: Arc<Notifier>, card: CallCard, gen: u64) {
        self.listen(&n);
        self.shown_at.set(now_ms());
        let plan = plan_call(&card, &local_clock(card.started_ms));
        let alert = Alert {
            app_name: "Conduit".to_owned(),
            summary: plan.summary,
            body: plan.body,
            actions: plan.actions,
            urgency: if plan.critical {
                conduit_platform::notify::Urgency::Critical
            } else {
                conduit_platform::notify::Urgency::Low
            },
            persistent: true,
            resident: true,
            replaces_id: self.daemon_id.get().unwrap_or(0),
            ..Default::default()
        };
        let weak = Rc::downgrade(self);
        let closer = Arc::clone(&n);
        self.toasts.hub.spawn(
            async move { n.show(&alert).await.ok() },
            move |id: Option<u32>| {
                let Some(this) = weak.upgrade() else { return };
                match id {
                    Some(id) if this.gen.get() == gen => this.daemon_id.set(Some(id)),
                    Some(id) => {
                        // The call moved on while the daemon answered: do not leave it up.
                        if this.daemon_id.get() != Some(id) {
                            this.toasts.hub.spawn(
                                async move {
                                    let _ = closer.close(id).await;
                                },
                                |_| {},
                            );
                        }
                    }
                    None if this.gen.get() == gen => {
                        // The daemon refused: fall back to the window.
                        this.daemon_id.set(None);
                        this.show_banner(&card);
                    }
                    None => {}
                }
            },
        );
    }

    /// Routes the daemon's signals for our call notification. Phone alerts are handled by
    /// `Toasts::on_daemon_event`, which ignores ids it did not show.
    fn listen(self: &Rc<Self>, n: &Arc<Notifier>) {
        if self.listening.replace(true) {
            return;
        }
        let mut rx = n.events();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            loop {
                match rx.recv().await {
                    Ok(ev) => {
                        let Some(this) = weak.upgrade() else { break };
                        this.on_daemon_event(ev);
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }

    fn on_daemon_event(self: &Rc<Self>, ev: NotifierEvent) {
        match ev {
            NotifierEvent::Action { id, key } if self.daemon_id.get() == Some(id) => {
                if key == ACTION_DEFAULT {
                    self.toasts.app.activate();
                } else if let Some(cmd) = parse_call_action(&key) {
                    self.pressed.set(true);
                    (self.on_command)(cmd);
                }
            }
            NotifierEvent::Closed { id } if self.daemon_id.get() == Some(id) => {
                self.daemon_id.set(None);
                self.closed.set(!self.pressed.take());
                // A microphone or a recording that is on stays in sight. Not for a server that closes everything at once.
                let card = self.card.borrow().clone().filter(|c| c.sound.is_active() && now_ms() - self.shown_at.get() > 3_000);
                if let (Some(c), Some(n)) = (card, self.toasts.notifier.borrow().clone()) {
                    self.closed.set(false);
                    self.show_daemon(n, c, self.gen.get());
                }
            }
            _ => {}
        }
    }

    fn close_daemon(&self) {
        let (Some(id), Some(n)) = (self.daemon_id.take(), self.toasts.notifier.borrow().clone()) else {
            return;
        };
        self.toasts.hub.spawn(
            async move {
                let _ = n.close(id).await;
            },
            |_| {},
        );
    }

    fn clear_banner(&self) {
        let tick = self.tick.borrow_mut().take();
        if let Some(src) = tick {
            src.remove();
        }
        // Taken first: `dismiss` runs the dismissed handler, which reads the slot.
        let toast = self.toast.borrow_mut().take();
        if let Some(t) = toast {
            t.dismiss();
        }
    }

    fn show_banner(self: &Rc<Self>, card: &CallCard) {
        let Some(overlay) = self.toasts.overlay().upgrade() else {
            return;
        };
        install_call_css();
        let headline = card.caller.as_deref().unwrap_or(call_headline(card.kind));
        let toast = adw::Toast::new(&format!("{headline} on {}", card.phone));
        toast.set_use_markup(false);
        if card.kind == CallKind::Incoming {
            // Up while it rings; the phase change clears it.
            toast.set_timeout(0);
            toast.set_priority(adw::ToastPriority::High);
        } else {
            toast.set_timeout(CALL_BANNER_SECS);
        }
        let weak = Rc::downgrade(self);
        let send = move |cmd: CallCommand| {
            if let Some(this) = weak.upgrade() {
                (this.on_command)(cmd);
            }
        };
        let (content, timer) = call_banner(card, send);
        toast.set_custom_title(Some(&content));
        let weak = Rc::downgrade(self);
        toast.connect_dismissed(move |t| {
            let Some(this) = weak.upgrade() else { return };
            let mine = this.toast.borrow().as_ref() == Some(t);
            if mine {
                this.closed.set(true);
                this.toast.borrow_mut().take();
                let tick = this.tick.borrow_mut().take();
                if let Some(src) = tick {
                    src.remove();
                }
            }
        });
        if let Some(label) = timer {
            let started = card.started_ms;
            let label = label.downgrade();
            // Always `Continue`: the source is removed with the banner (removing a source that
            // already ended would panic in `SourceId::remove`).
            let src = glib::timeout_add_seconds_local(1, move || {
                if let Some(l) = label.upgrade() {
                    l.set_text(&call_elapsed(started, now_ms()));
                }
                glib::ControlFlow::Continue
            });
            *self.tick.borrow_mut() = Some(src);
        }
        overlay.add_toast(toast.clone());
        *self.toast.borrow_mut() = Some(toast);
    }
}

impl Drop for CallPresenter {
    fn drop(&mut self) {
        self.clear_banner();
        self.close_daemon();
    }
}

/// The drawn content of a call banner: call tile, phone and headline (and a live timer once the
/// call is up), then Answer / Decline or End when the phone allows control. Returns the timer
/// label for ongoing calls.
fn call_banner(card: &CallCard, send: impl Fn(CallCommand) + Clone + 'static) -> (gtk::Box, Option<gtk::Label>) {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.add_css_class("cg-toast-alert");
    row.add_css_class("cg-call-banner");
    if design::mac::enabled() {
        let tile = design::mac::AppTile::new(34);
        tile.set_symbol(design::mac::ic::CALL, design::mac::Plate::Green);
        row.append(&tile);
    } else {
        let tile = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        tile.add_css_class("cg-icon-tile");
        tile.add_css_class("cg-accent");
        tile.set_size_request(36, 36);
        tile.set_valign(gtk::Align::Center);
        let glyph = design::icon(call_symbol(Some(card.kind)), 18, true);
        tile.append(&glyph);
        centre_in_tile(&tile, &glyph);
        row.append(&tile);
    }

    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.set_valign(gtk::Align::Center);
    col.set_hexpand(true);
    let label = |s: &str, classes: &[&str]| {
        let l = gtk::Label::new(Some(s));
        l.set_xalign(0.0);
        l.set_ellipsize(gtk::pango::EllipsizeMode::End);
        l.set_max_width_chars(36);
        l.set_use_markup(false);
        for c in classes {
            l.add_css_class(c);
        }
        l
    };
    let place = match card.caller {
        Some(_) => format!("{} on {}", call_headline(card.kind), card.phone),
        None => card.phone.clone(),
    };
    let meta = if card.can_control {
        place
    } else if card.kind == CallKind::Incoming {
        format!("{place} · answer on the phone")
    } else {
        format!("{place} · controls on the phone")
    };
    col.append(&label(&meta, &["cg-caption", "cg-ink-muted", "cg-toast-meta"]));
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let title = card.caller.as_deref().unwrap_or(call_headline(card.kind));
    line.append(&label(title, &["cg-row-title", "cg-ink-strong", "cg-toast-title"]));
    let timer = (card.kind == CallKind::Ongoing).then(|| {
        let t = label(&call_elapsed(card.started_ms, now_ms()), &["cg-row-title", "cg-numeric", "cg-ink-muted", "cg-toast-meta", "mac-tnum"]);
        line.append(&t);
        t
    });
    col.append(&line);
    row.append(&col);

    if card.can_control {
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        buttons.set_valign(gtk::Align::Center);
        buttons.add_css_class("cg-call-actions");
        let end_label = if card.kind == CallKind::Incoming { "Decline" } else { "End" };
        let end = call_pill("call_end", end_label, "cg-call-end");
        let s = send.clone();
        end.connect_clicked(move |b| {
            b.set_sensitive(false);
            s(CallCommand::End);
        });
        if let Some(c) = card.controls.as_ref().filter(|c| c.can_mute && card.kind == CallKind::Ongoing) {
            let (symbol, label, on) = if c.is_muted { ("mic_off", "Unmute", false) } else { ("mic", "Mute", true) };
            let mute = call_pill(symbol, label, "cg-call-mute");
            let s = send.clone();
            mute.connect_clicked(move |_| s(CallCommand::Mute(on)));
            buttons.append(&mute);
        }
        if card.kind == CallKind::Incoming {
            let answer = call_pill("call", "Answer", "cg-call-answer");
            answer.connect_clicked(move |b| {
                b.set_sensitive(false);
                send(CallCommand::Answer);
            });
            buttons.append(&answer);
        }
        buttons.append(&end);
        row.append(&buttons);
    }
    (row, timer)
}

/// A call button (symbol and label); the class picks the answer or end colour.
fn call_pill(symbol: &str, label: &str, class: &str) -> gtk::Button {
    let b = gtk::Button::new();
    b.add_css_class(class);
    let inner = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    inner.set_halign(gtk::Align::Center);
    if design::mac::enabled() {
        inner.set_spacing(0);
    } else if design::fonts::status().symbols {
        inner.append(&design::icon(symbol, 18, true));
    }
    let l = gtk::Label::new(Some(label));
    inner.append(&l);
    b.set_child(Some(&inner));
    design::widgets::set_accessible_label(&b, label, false);
    b
}

/// Call buttons inside the toast (more specific than the generic toast button rule).
const CALL_CSS: &str = r#"
toastoverlay.cg-toasts > toast .cg-call-actions button {
  min-height: 36px;
  padding: 0 16px;
  border-radius: 999px;
  border: none;
  background-image: none;
  background-color: alpha(@cg_ink, 0.08);
  color: @cg_ink;
  box-shadow: none;
  font-weight: 600;
}
toastoverlay.cg-toasts > toast .cg-call-actions button:hover { background-color: alpha(@cg_ink, 0.14); }
toastoverlay.cg-toasts > toast .cg-call-actions button.cg-call-answer { background-color: @cg_lens_accent; color: @cg_on_accent; }
toastoverlay.cg-toasts > toast .cg-call-actions button.cg-call-answer:hover { background-color: @cg_accent_hover; }
toastoverlay.cg-toasts > toast .cg-call-actions button.cg-call-end { color: @cg_error; }
toastoverlay.cg-toasts > toast .cg-call-actions button:disabled { opacity: 0.38; }
toastoverlay.cg-toasts > toast .cg-call-banner { margin-right: 4px; }
"#;

fn install_call_css() {
    if design::mac::enabled() {
        return;
    }
    thread_local! {
        static DONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if DONE.with(|d| d.replace(true)) {
        return;
    }
    let Some(display) = gdk::Display::default() else {
        return;
    };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CALL_CSS);
    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 4,
    );
}

#[cfg(test)]
mod call_tests {
    use super::*;

    fn card(kind: CallKind, can_control: bool) -> CallCard {
        CallCard { kind, can_control, phone: "Sample phone".into(), caller: None, started_ms: 0, rang_here: false, controls: None, sound: Standing::default() }
    }

    #[test]
    fn a_known_caller_is_the_headline() {
        let ana = |kind, can_control| CallCard { caller: Some("Ana".into()), ..card(kind, can_control) };
        let says = |kind, can_control| {
            let p = plan_call(&ana(kind, can_control), "14:02");
            (p.summary, p.body)
        };
        assert_eq!(says(CallKind::Incoming, true), ("Ana".into(), "Incoming call on Sample phone".into()));
        assert_eq!(says(CallKind::Incoming, false).1, "Incoming call on Sample phone. Answer it on the phone.");
        assert_eq!(says(CallKind::Ongoing, true), ("Ana".into(), "On a call on Sample phone since 14:02".into()));
        assert!(ana(CallKind::Incoming, true).is_same_call(&card(CallKind::Incoming, true)), "the name came late");
        assert!(!ana(CallKind::Ongoing, true).is_same_call(&card(CallKind::Incoming, true)));
    }

    #[test]
    fn ringing_plan_offers_answer_and_decline_only_with_control() {
        let p = plan_call(&card(CallKind::Incoming, true), "14:02");
        assert_eq!(p.summary, "Incoming call");
        assert!(p.critical);
        let keys: Vec<&str> = p.actions.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, vec![ACTION_DEFAULT, ACTION_CALL_ANSWER, ACTION_CALL_END]);
        let p = plan_call(&card(CallKind::Incoming, false), "14:02");
        assert_eq!(p.actions.len(), 1);
        assert!(p.body.contains("on the phone"));
    }

    #[test]
    fn ongoing_plan_is_quiet_with_end() {
        let p = plan_call(&card(CallKind::Ongoing, true), "14:02");
        assert_eq!(p.summary, "On a call");
        assert!(!p.critical);
        assert_eq!(p.body, "On Sample phone since 14:02");
        assert_eq!(p.actions.last().map(|(k, _)| k.as_str()), Some(ACTION_CALL_END));
    }

    #[test]
    fn a_call_that_rang_here_stays_and_can_be_muted() {
        use CallRoute::*;
        let controls = |route, routes: &[CallRoute]| CallControlsInfo {
            can_mute: true,
            can_hold: true,
            can_keypad: true,
            can_route: true,
            needs_allowing: false,
            is_muted: false,
            is_on_hold: false,
            route: Some(route),
            routes: routes.to_vec(),
        };
        let up = |c| CallCard { rang_here: true, controls: Some(c), ..card(CallKind::Ongoing, true) };
        let labels = |c| plan_call(&up(c), "14:02").actions.into_iter().skip(1).map(|(_, l)| l).collect::<Vec<_>>();
        assert!(plan_call(&up(controls(Earpiece, &[Earpiece])), "14:02").critical);
        assert_eq!(labels(controls(Earpiece, &[Earpiece, Speaker])), ["Mute", "Speaker", "End call"]);
        assert_eq!(labels(controls(Speaker, &[Earpiece, Speaker])), ["Mute", "Speaker off", "End call"]);
        assert_eq!(labels(controls(Speaker, &[Earpiece, Bluetooth, Speaker])), ["Mute", "End call"], "that needs a list");
        assert_eq!(speaker_switches_to(&CallControlsInfo { can_route: false, ..controls(Earpiece, &[Earpiece, Speaker]) }), None);
        let still = CallControlsInfo { is_muted: true, is_on_hold: true, ..controls(Earpiece, &[]) };
        assert_eq!(plan_call(&up(still), "14:02").body, "On Sample phone since 14:02 · On hold · Muted");
        // While this computer has it, and while it is recorded.
        let mut here = up(CallControlsInfo { can_route: false, ..controls(Earpiece, &[]) });
        (here.rang_here, here.sound) = (false, Standing { can_record: true, can_talk: true, ..Standing::default() });
        let labels_of = |c: &CallCard| plan_call(c, "14:02").actions.into_iter().skip(1).map(|(_, l)| l).collect::<Vec<_>>();
        assert_eq!(labels_of(&here), ["Mute", "End call", "Talk on this computer"]);
        assert!(!plan_call(&here, "14:02").critical);
        (here.sound.place, here.sound.recording_since) = (Place::Here, Some(5));
        assert_eq!(labels_of(&here), ["Mute", "Back to phone", "End call", "Stop recording"]);
        let plan = plan_call(&here, "14:02");
        assert!(plan.critical && plan.body == "On Sample phone since 14:02 · On this computer · Recording", "{}", plan.body);
        for (key, cmd) in [("call-here", CallCommand::TalkHere), ("call-there", CallCommand::TalkOnPhone), ("call-stop-recording", CallCommand::StopRecording)] {
            assert_eq!(parse_call_action(key), Some(cmd));
        }
        assert!(up(controls(Speaker, &[])).is_same_call(&card(CallKind::Ongoing, true)), "no new alert for a pressed button");
        for (key, cmd) in [("call-mute", CallCommand::Mute(true)), ("call-unmute", CallCommand::Mute(false)), ("call-to-speaker", CallCommand::Route(Speaker))] {
            assert_eq!(parse_call_action(key), Some(cmd));
        }
    }

    #[test]
    fn action_keys_and_elapsed() {
        assert_eq!(parse_call_action(ACTION_CALL_ANSWER), Some(CallCommand::Answer));
        assert_eq!(parse_call_action(ACTION_CALL_END), Some(CallCommand::End));
        assert_eq!(parse_call_action("act:1"), None);
        assert_eq!(call_elapsed(0, 7_400), "0:07");
        assert_eq!(call_elapsed(0, 723_000), "12:03");
        assert_eq!(call_elapsed(0, 3_723_000), "1:02:03");
        assert_eq!(call_elapsed(10_000, 0), "0:00");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_ffi::NotificationActionItem;

    fn item() -> NotificationItem {
        NotificationItem {
            key: "k1".into(),
            package: "com.example.chat".into(),
            app_label: "Chat".into(),
            post_time_ms: 1,
            is_ongoing: false,
            is_silent: false,
            is_call: false,
            live: None,
            is_sensitive: false,
            redacted: false,
            title: "Ana".into(),
            text: "hello".into(),
            otp: Some("123456".into()),
            actions: vec![
                NotificationActionItem {
                    index: 0,
                    title: "Reply".into(),
                    has_reply: true,
                },
                NotificationActionItem {
                    index: 1,
                    title: "Mark read".into(),
                    has_reply: false,
                },
            ],
        }
    }

    #[test]
    fn plan_maps_actions_reply_and_otp() {
        let p = plan_alert(&item());
        assert_eq!(p.summary, "Ana");
        assert_eq!(p.reply_index, Some(0));
        let keys: Vec<&str> = p.actions.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, vec!["default", "copy-otp", "reply", "act:1", "open-phone", "dismiss"]);
        assert_eq!(p.actions.last().map(|(_, l)| l.as_str()), Some("Dismiss"));
        assert_eq!(parse_phone_action("act:1"), Some(1));
        assert_eq!(parse_phone_action("act:x"), None);
        assert_eq!(parse_phone_action("copy-otp"), None);
    }

    #[test]
    fn redacted_alerts_carry_no_content() {
        let mut i = item();
        i.redacted = true;
        i.title.clear();
        i.text.clear();
        i.otp = None;
        let p = plan_alert(&i);
        assert_eq!(p.summary, "Chat");
        assert_eq!(p.body, "Hidden for privacy");
        // Open on Phone and Dismiss say nothing about it.
        assert_eq!(keys(&p.actions), ["default", "open-phone", "dismiss"]);
        assert_eq!(p.reply_index, None);
    }

    fn keys(actions: &[(String, String)]) -> Vec<&str> {
        actions.iter().map(|(k, _)| k.as_str()).collect()
    }

    #[test]
    fn two_app_actions_with_short_titles_as_on_the_mac() {
        let mut i = item();
        i.otp = None;
        i.actions = (0..4)
            .map(|n| NotificationActionItem { index: n, title: format!("{n} a rather long action title"), has_reply: false })
            .collect();
        let p = plan_alert(&i);
        assert_eq!(keys(&p.actions), ["default", "act:0", "act:1", "open-phone", "dismiss"]);
        assert_eq!(p.actions[1].1.chars().count(), 18);
    }

    #[test]
    fn a_test_alert_has_no_app_to_open() {
        let mut i = item();
        i.key = format!("{}1", crate::features::notifications::TEST_KEY_PREFIX);
        i.actions.clear();
        assert_eq!(keys(&plan_alert(&i).actions), ["default", "copy-otp", "dismiss"]);
    }

    #[test]
    fn a_server_gets_the_buttons_it_can_draw() {
        let all = plan_alert(&item()).actions;
        assert_eq!(daemon_actions(all.clone(), false, None), all);
        // Its own reply field stands in for the button.
        assert!(!keys(&daemon_actions(all.clone(), true, None)).contains(&"reply"));
        assert_eq!(keys(&daemon_actions(all, false, Some(3))), ["default", "copy-otp", "reply", "dismiss"]);
        let mut plain = item();
        (plain.otp, plain.actions) = (None, vec![]);
        assert_eq!(keys(&daemon_actions(plan_alert(&plain).actions, false, Some(3))), ["default", "open-phone", "dismiss"]);
    }

    #[test]
    fn first_line_truncates() {
        assert_eq!(first_line("a\nb", 10), "a");
        assert_eq!(first_line("abcdef", 4), "abc…");
        assert_eq!(first_line("", 4), "");
    }
}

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
//! app tile, the app, the title and one line of body (a one-time code is masked only while Privacy Blur is on).
//!
//! Privacy: notification text and OTPs go to the notification server / toast only, never to a
//! log. Reply text is passed straight to the core and dropped.

use crate::client::{error_text, ClientHub};
use crate::design::{self, icon::sym, widgets::lens::centre_in_tile};
use crate::features::notifications::{drawn_code, drawn_text, is_local_key};
use crate::features::transfers::is_private;
use conduit_ffi::NotificationItem;
use conduit_platform::notify::{Alert, Notifier, NotifierEvent};
use conduit_platform::settings::Settings;
use adw::prelude::*;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// Action key: open the main window (the freedesktop "default" action is a click on the bubble).
pub const ACTION_DEFAULT: &str = "default";
/// Action key: copy the one-time code.
pub const ACTION_COPY_OTP: &str = "copy-otp";
/// Prefix of the phone's own actions: `act:<index>`.
pub const ACTION_PHONE_PREFIX: &str = "act:";
/// Action key: write a reply in a small window (a daemon with its own reply field gets that instead).
pub const ACTION_REPLY: &str = "reply";
/// Action key: open the app on the phone's own screen.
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
}

/// Builds the alert for `item`. Redacted items show only the app name. Open on Phone and Dismiss are
/// always there, as on the Mac (a test alert has no app to open).
pub fn plan_alert(item: &NotificationItem) -> AlertPlan {
    let app_name = if item.app_label.trim().is_empty() {
        item.package.clone()
    } else {
        item.app_label.clone()
    };
    let mut actions = vec![(ACTION_DEFAULT.to_owned(), "Open Conduit".to_owned())];
    let mut ends = vec![(ACTION_DISMISS.to_owned(), "Dismiss".to_owned())];
    if !is_local_key(&item.key) {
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
    }
}

/// The buttons for one notification server: without Reply where it has its own reply field, and at
/// most `limit` of them (the click on the bubble is not one). The app's own actions go first, then
/// Dismiss, which the bubble's close button is close to.
fn daemon_actions(mut actions: Vec<(String, String)>, own_reply: bool, limit: Option<usize>) -> Vec<(String, String)> {
    if own_reply {
        actions.retain(|(k, _)| k != ACTION_REPLY);
    }
    let Some(limit) = limit else { return actions };
    while actions.iter().filter(|(k, _)| k != ACTION_DEFAULT).count() > limit {
        let spare = actions
            .iter()
            .rposition(|(k, _)| k.starts_with(ACTION_PHONE_PREFIX))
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
    /// Open this app on the phone.
    OpenOnPhone(String),
    /// Drop a test alert, which the phone does not know.
    DropLocal(String),
}

pub type AlertHandler = Rc<dyn Fn(AlertCommand)>;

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
    /// What the button of a message outside the window does ([`Toasts::offer`]).
    offers: RefCell<HashMap<u32, Rc<dyn Fn()>>>,
    /// The last notification of [`Toasts::tell`], or 0.
    told: Cell<u32>,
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
            offers: RefCell::default(),
            told: Cell::new(0),
        })
    }

    pub fn set_alert_view(&self, view: Option<AlertView>) {
        *self.alert_view.borrow_mut() = view;
    }

    pub fn set_alert_handler(&self, handler: AlertHandler) {
        *self.alert_handler.borrow_mut() = Some(handler);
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
            ACTION_DEFAULT => self.app.activate(),
            ACTION_COPY_OTP => {
                if let Some(code) = at.otp {
                    ask(AlertCommand::CopyCode(code));
                }
            }
            ACTION_REPLY => self.ask_reply(at, "", None),
            ACTION_OPEN_PHONE => ask(AlertCommand::OpenOnPhone(at.package)),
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
            // Per-app mute from the Alerts page: the alert is still listed, just not floated.
            if crate::features::notifications::muted_apps(&s.extra).contains(&item.package) {
                return;
            }
        }
        let view = self.alert_view.borrow().clone();
        if view.is_some_and(|v| v(item)) {
            return;
        }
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
            Some(n) => self.alert_daemon(n, live, plan),
            None => self.alert_inline(live, plan),
        }
    }

    fn alert_daemon(self: &Rc<Self>, n: Arc<Notifier>, live: Live, plan: AlertPlan) {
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

    fn alert_inline(self: &Rc<Self>, live: Live, plan: AlertPlan) {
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
        let content = gtk::Box::new(gtk::Orientation::Vertical, 10);
        content.append(&alert_title(&plan));
        let buttons = gtk::FlowBox::new();
        buttons.add_css_class("cg-toast-actions");
        buttons.set_selection_mode(gtk::SelectionMode::None);
        buttons.set_max_children_per_line(3);
        buttons.set_column_spacing(8);
        buttons.set_row_spacing(8);
        buttons.set_halign(gtk::Align::Start);
        for (action, label) in plan.actions.iter().filter(|(k, _)| k != ACTION_DEFAULT) {
            let b = gtk::Button::with_label(&match &plan.otp {
                Some(code) if action == ACTION_COPY_OTP => format!("Copy {}", drawn_code(code, is_private())),
                _ => label.clone(),
            });
            let (this, toast, action, live) = (Rc::downgrade(self), toast.downgrade(), action.clone(), live.clone());
            b.connect_clicked(move |_| {
                if let Some(t) = toast.upgrade() {
                    t.dismiss();
                }
                if let Some(this) = this.upgrade() {
                    this.press(&action, live.clone());
                }
            });
            buttons.append(&b);
            if let Some(cell) = b.parent() {
                cell.set_focusable(false);
            }
        }
        content.append(&buttons);
        toast.set_custom_title(Some(&content));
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

/// The drawn content of a phone alert toast: app tile, app, title and one line of body (the
/// one-time code masked; "Copy code" copies it in full).
fn alert_title(plan: &AlertPlan) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.add_css_class("cg-toast-alert");
    let symbol = if plan.otp.is_some() { sym::LOCK } else { sym::ALERTS };
    if design::mac::enabled() {
        let tile = design::mac::AppTile::new(34);
        if plan.otp.is_some() {
            tile.set_symbol(design::mac::ic::LOCK, design::mac::Plate::Gray);
        } else {
            tile.set_letter(&plan.app_name);
        }
        row.append(&tile);
    } else {
        let tile = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        tile.add_css_class("cg-icon-tile");
        if plan.otp.is_some() {
            tile.add_css_class("cg-accent");
        }
        tile.set_size_request(36, 36);
        tile.set_valign(gtk::Align::Center);
        let glyph = design::icon(symbol, 18, plan.otp.is_some());
        tile.append(&glyph);
        centre_in_tile(&tile, &glyph);
        row.append(&tile);
    }
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.set_valign(gtk::Align::Center);
    let label = |s: &str, classes: &[&str]| {
        let l = gtk::Label::new(Some(s));
        l.set_xalign(0.0);
        l.set_ellipsize(gtk::pango::EllipsizeMode::End);
        l.set_max_width_chars(46);
        l.set_use_markup(false);
        for c in classes {
            l.add_css_class(c);
        }
        l
    };
    let drawn = |s: &str| drawn_text(s, plan.otp.as_deref(), is_private());
    col.append(&label(
        &format!("{} · now", plan.app_name),
        &["cg-caption", "cg-ink-muted", "cg-toast-meta"],
    ));
    if plan.summary != plan.app_name {
        col.append(&label(
            &first_line(&drawn(&plan.summary), 120),
            &["cg-row-title", "cg-ink-strong", "cg-toast-title"],
        ));
    }
    if !plan.body.trim().is_empty() {
        col.append(&label(
            &first_line(&drawn(&plan.body), 160),
            &["cg-caption", "cg-ink-body", "cg-toast-line"],
        ));
    }
    row.append(&col);
    row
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
  font-family: "Google Sans Flex", "Plus Jakarta Sans", sans-serif;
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
toastoverlay.cg-toasts > toast .cg-toast-actions button { min-height: 34px; padding: 0 14px; }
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
// The phone reports phase and direction only, never a caller name or number (the companion's
// `CallStateMonitor` never reads one), so no surface here can carry or log caller identity.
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
    /// The phone's model name (never a caller).
    pub phone: String,
    pub started_ms: i64,
}

/// A user request from a call surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallCommand {
    Answer,
    /// Decline while ringing, hang up otherwise (the phone's `endCall`).
    End,
}

/// Daemon text and actions for a call (pure, unit-tested).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallPlan {
    pub summary: String,
    pub body: String,
    /// `(key, label)` pairs; `default` first.
    pub actions: Vec<(String, String)>,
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
    let body = match (card.kind, card.can_control) {
        (CallKind::Incoming, true) => format!("Ringing on {phone}"),
        (CallKind::Incoming, false) => format!("Ringing on {phone}. Answer it on the phone."),
        (_, true) => format!("On {phone} since {since}"),
        (_, false) => format!("On {phone} since {since}. End it on the phone."),
    };
    if card.can_control {
        if card.kind == CallKind::Incoming {
            actions.push((ACTION_CALL_ANSWER.to_owned(), "Answer".to_owned()));
            actions.push((ACTION_CALL_END.to_owned(), "Decline".to_owned()));
        } else {
            actions.push((ACTION_CALL_END.to_owned(), "End call".to_owned()));
        }
    }
    CallPlan {
        summary: call_headline(card.kind).to_owned(),
        body,
        actions,
        critical: card.kind == CallKind::Incoming,
    }
}

/// Maps a daemon action key to a call command.
pub fn parse_call_action(key: &str) -> Option<CallCommand> {
    match key {
        ACTION_CALL_ANSWER => Some(CallCommand::Answer),
        ACTION_CALL_END => Some(CallCommand::End),
        _ => None,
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
        let gen = self.gen.get() + 1;
        self.gen.set(gen);
        *self.card.borrow_mut() = card.clone();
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

    fn on_daemon_event(&self, ev: NotifierEvent) {
        match ev {
            NotifierEvent::Action { id, key } if self.daemon_id.get() == Some(id) => {
                if key == ACTION_DEFAULT {
                    self.toasts.app.activate();
                } else if let Some(cmd) = parse_call_action(&key) {
                    (self.on_command)(cmd);
                }
            }
            NotifierEvent::Closed { id } if self.daemon_id.get() == Some(id) => {
                self.daemon_id.set(None);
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
        let headline = call_headline(card.kind);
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
/// call is up), then Decline / Answer or End when the phone allows control. Returns the timer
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
    let meta = if card.can_control {
        card.phone.clone()
    } else if card.kind == CallKind::Incoming {
        format!("{} · answer on the phone", card.phone)
    } else {
        format!("{} · controls on the phone", card.phone)
    };
    col.append(&label(&meta, &["cg-caption", "cg-ink-muted", "cg-toast-meta"]));
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    line.append(&label(call_headline(card.kind), &["cg-row-title", "cg-ink-strong", "cg-toast-title"]));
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
        buttons.append(&end);
        if card.kind == CallKind::Incoming {
            let answer = call_pill("call", "Answer", "cg-call-answer");
            answer.connect_clicked(move |b| {
                b.set_sensitive(false);
                send(CallCommand::Answer);
            });
            buttons.append(&answer);
        }
        row.append(&buttons);
    }
    (row, timer)
}

/// A 40 px call pill (symbol and label); the class picks the answer or end colour.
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

/// Call pills inside the Lens toast (more specific than the generic toast button rule).
const CALL_CSS: &str = r#"
toastoverlay.cg-toasts > toast .cg-call-actions button {
  min-height: 40px;
  padding: 0 16px;
  border-radius: 14px;
  border: none;
  background-image: none;
  font-weight: 600;
}
toastoverlay.cg-toasts > toast .cg-call-actions button.cg-call-answer {
  background-color: @cg_lens_accent;
  color: @cg_on_accent;
  box-shadow: inset 0 1px alpha(white, 0.45), 0 6px 18px alpha(@cg_lens_accent, 0.28);
}
toastoverlay.cg-toasts > toast .cg-call-actions button.cg-call-answer:hover { background-color: @cg_accent_hover; }
toastoverlay.cg-toasts > toast .cg-call-actions button.cg-call-end {
  background-color: alpha(@cg_error, 0.16);
  color: @cg_error;
  box-shadow: inset 0 0 0 1px alpha(@cg_error, 0.28), inset 0 1px @cg_rim_soft;
}
toastoverlay.cg-toasts > toast .cg-call-actions button.cg-call-end:hover { background-color: alpha(@cg_error, 0.26); }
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
        CallCard { kind, can_control, phone: "Sample phone".into(), started_ms: 0 }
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
        assert_eq!(keys(&daemon_actions(all, false, Some(3))), ["default", "copy-otp", "reply", "open-phone"]);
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

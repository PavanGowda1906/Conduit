//! "Set up your phone" (`PhoneSetupController.swift` and its part of `UI/SettingsView.swift` on the Mac):
//! what Conduit needs on the phone, checked over adb (the cable, or Conduit's encrypted bridge) and granted
//! with one click, each read back. Logs carry counts only.

use super::*;
use crate::mirror::broken;
use conduit_adb::{Adb, Serial};
use conduit_scrcpy::phone_maker::Kind;
use conduit_scrcpy::shell::phone_setup::{self as rules, Answer, Grant, Granted, Wanted};
use conduit_scrcpy::shell::{call_handover, stays_allowed, ShellCommand};

const TIMEOUT: Duration = Duration::from_secs(10);

struct OverAdb {
    adb: Adb,
    serial: Serial,
}

impl rules::Phone for OverAdb {
    async fn run(&self, command: ShellCommand) -> Option<Answer> {
        let o = self.adb.shell(&self.serial, &command.to_shell_line(), TIMEOUT).await.ok()?;
        Some(Answer {
            succeeded: o.success(),
            output: o.stdout_text(),
            error: String::from_utf8_lossy(&o.stderr).into_owned(),
        })
    }
}

/// What the phone says about itself.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct About {
    pub kind: Option<Kind>,
    /// [`stays_allowed::is_on`].
    pub stays_allowed: Option<bool>,
    /// [`call_handover::is_on`].
    pub hands_over_calls: Option<bool>,
}

/// After a pairing over the cable: allows what the phone would otherwise send the user into its settings
/// for, except silent capture, remote input and the camera. Runs once per pairing, so what the user takes away later
/// stays away.
pub(crate) fn after_pairing(ctx: &Ctx, serial: &str, done: impl FnOnce(Granted, About) + 'static) {
    let Some((adb, serial)) = ctx.adb().zip(Serial::parse(serial).ok()) else { return };
    run_on(ctx, adb, serial, Some(Wanted::Automatic), done);
}

/// Allows what is `wanted`, or only looks, and says what is in place then; nothing when the phone is gone. And what kind
/// of phone it is.
pub(crate) fn run_on(
    ctx: &Ctx,
    adb: Adb,
    serial: Serial,
    wanted: Option<Wanted>,
    done: impl FnOnce(Granted, About) + 'static,
) {
    let phone = OverAdb { adb, serial };
    ctx.hub.spawn(
        async move {
            let after = match wanted {
                Some(wanted) => rules::grant_all(&phone, wanted).await,
                None => rules::check_all(&phone).await,
            };
            let about = About {
                kind: rules::kind(&phone).await,
                stays_allowed: stays_allowed::ask(&phone).await,
                hands_over_calls: call_handover::ask(&phone).await,
            };
            (after, about)
        },
        move |(after, about)| {
            if wanted.is_some() {
                log::info!("phone setup: {} of {} in place", after.values().filter(|on| **on).count(), after.len());
            }
            done(after, about);
        },
    );
}

/// The switch "Keep this computer allowed": only ever the user's own click on it. Says what the phone has then.
pub(crate) fn keep_allowed(ctx: &Ctx, adb: Adb, serial: Serial, on: bool, done: impl FnOnce(About) + 'static) {
    let phone = OverAdb { adb, serial };
    ctx.hub.spawn(
        async move { About { stays_allowed: stays_allowed::switch(&phone, on).await, kind: rules::kind(&phone).await, ..About::default() } },
        done,
    );
}

/// "More" on the card of a call: only ever the user's own click on it. What went wrong, or `None`.
pub(crate) fn allow_call_handover(ctx: &Ctx, done: impl FnOnce(Option<String>) + 'static) {
    match crate::scrcpy_ui::get(ctx).stream_target().zip(ctx.adb()) {
        Some((serial, adb)) => hand_over_calls(ctx, adb, serial, true, |_, trouble| done(trouble)),
        None => done(Some(call_handover::NO_WAY.to_owned())),
    }
}

/// Says what the phone has then, and what went wrong.
fn hand_over_calls(ctx: &Ctx, adb: Adb, serial: Serial, on: bool, done: impl FnOnce(Option<bool>, Option<String>) + 'static) {
    let phone = OverAdb { adb, serial };
    ctx.hub.spawn(
        async move {
            let now = call_handover::switch(&phone, on).await;
            let trouble = match stays_allowed::trouble(on, now) {
                Some(t) => Some(call_handover::words(t, rules::kind(&phone).await)),
                None => None,
            };
            (now, trouble)
        },
        |(now, trouble)| done(now, trouble),
    );
}

/// What the phone refused of what needs no question.
pub(crate) fn refused(after: &Granted) -> Option<String> {
    still_needed(&after.iter().filter(|(g, _)| !g.needs_explicit_consent()).map(|(g, on)| (*g, *on)).collect())
}

/// What is left to do on the phone, if anything.
fn still_needed(after: &Granted) -> Option<String> {
    let left: Vec<&str> = after.iter().filter(|(_, on)| !**on).map(|(g, _)| g.title()).collect();
    (!left.is_empty()).then(|| left.join(", "))
}

#[derive(Default)]
struct Facts {
    granted: Granted,
    busy: bool,
    message: Option<String>,
    /// adb reaches the phone right now.
    reachable: bool,
    /// `None`: nothing to switch on this phone.
    stays_allowed: Option<bool>,
    hands_over_calls: Option<bool>,
    /// Also list what the phone allows already.
    all: bool,
}

impl Facts {
    fn missing(&self) -> usize {
        self.granted.values().filter(|on| !**on).count()
    }

    fn chip(&self) -> (String, Health) {
        match self.missing() {
            _ if self.busy => ("Checking…".into(), Health::Unknown),
            _ if !self.reachable => ("Not checked".into(), Health::Unknown),
            0 => ("All set".into(), Health::Ok),
            n => (format!("{n} to do"), Health::Unknown),
        }
    }

    /// Only what is left to do: rows that say "fine" come and go with the connection.
    fn lists(&self, grant: Grant) -> bool {
        self.granted.get(&grant).is_some_and(|on| self.all || !on)
    }

    fn detail(&self) -> &'static str {
        if !self.reachable {
            "Connect the phone by cable, or turn on Screen over Wi-Fi, to check what it still needs."
        } else if self.missing() == 0 {
            "Everything Conduit needs is allowed. Nothing to do in the phone's settings."
        } else {
            "No digging through the phone's settings: Conduit can allow these for you, then checks each one."
        }
    }
}

/// What a run of "Set up everything" came to.
fn outcome(after: &Granted) -> String {
    if after.is_empty() {
        return "The phone went away. Connect it and try again.".into();
    }
    match still_needed(after) {
        None => "Your phone is set up. Nothing else to do on the phone.".into(),
        Some(left) => format!("Android refused: {left}. Open Conduit on the phone to allow it there."),
    }
}

struct Row {
    grant: Grant,
    root: gtk::ListBoxRow,
    mark: gtk::Label,
    remote: gtk::Label,
}

struct Setup {
    ctx: Ctx,
    facts: RefCell<Facts>,
    /// The phone the answers are about.
    checked: RefCell<Option<Serial>>,
    head: SettingRow,
    chip: StatusChip,
    rows: Vec<Row>,
    set_up: gtk::Button,
    again: gtk::Button,
    every: PillButton,
    message: gtk::Label,
    broken: SettingRow,
    broken_switch: gtk::Switch,
    stays: SettingRow,
    stays_switch: gtk::Switch,
    calls: SettingRow,
    calls_switch: gtk::Switch,
    /// The switch follows the phone; that is no click.
    following: Cell<bool>,
}

impl Setup {
    fn target(&self) -> Option<Serial> {
        crate::scrcpy_ui::get(&self.ctx).stream_target()
    }

    /// Also when another phone, or none, is there: nothing said about the last one counts.
    fn refresh(self: &Rc<Self>) {
        if self.facts.borrow().busy || crate::design::demo::enabled() {
            return;
        }
        let target = self.target();
        if *self.checked.borrow() != target {
            self.checked.replace(target.clone());
            self.facts.replace(Facts::default());
        }
        match target.zip(self.ctx.adb()) {
            Some((serial, adb)) => self.run(OverAdb { adb, serial }, false),
            None => {
                {
                    let mut f = self.facts.borrow_mut();
                    f.reachable = false;
                    f.granted.clear();
                    f.stays_allowed = None;
                    f.hands_over_calls = None;
                }
                self.show();
            }
        }
    }

    /// Grants everything missing, with those that need consent: this click is it.
    fn set_up_everything(self: &Rc<Self>) {
        if self.facts.borrow().busy {
            return;
        }
        if let Some((serial, adb)) = self.target().zip(self.ctx.adb()) {
            self.checked.replace(Some(serial.clone()));
            self.facts.borrow_mut().message = None;
            self.run(OverAdb { adb, serial }, true);
        }
    }

    fn run(self: &Rc<Self>, phone: OverAdb, grant: bool) {
        self.facts.borrow_mut().busy = true;
        self.show();
        let (weak, serial) = (Rc::downgrade(self), phone.serial.clone());
        run_on(&self.ctx, phone.adb, phone.serial, grant.then_some(Wanted::Everything), move |after, about| {
            let Some(s) = weak.upgrade() else { return };
            s.facts.borrow_mut().busy = false;
            if s.target().as_ref() != Some(&serial) {
                return s.refresh();
            }
            if grant {
                s.facts.borrow_mut().message = Some(outcome(&after));
                // The checklist further down shows what the phone app says.
                session::refresh_phone_info(&s.ctx);
                crate::ui::phone_ready::set_up_in_settings(&s.ctx, &after, about);
            }
            {
                let mut f = s.facts.borrow_mut();
                f.reachable = !after.is_empty();
                f.granted = after;
                f.stays_allowed = about.stays_allowed;
                f.hands_over_calls = about.hands_over_calls;
            }
            s.show();
        });
    }

    fn keep_allowed(self: &Rc<Self>, on: bool) {
        let target = self.target().zip(self.ctx.adb()).filter(|_| !self.facts.borrow().busy);
        let Some((serial, adb)) = target else { return self.show() };
        {
            let mut f = self.facts.borrow_mut();
            f.busy = true;
            f.message = None;
        }
        self.show();
        let (weak, about) = (Rc::downgrade(self), serial.clone());
        keep_allowed(&self.ctx, adb, serial, on, move |now| {
            let Some(s) = weak.upgrade() else { return };
            s.facts.borrow_mut().busy = false;
            if s.target().as_ref() != Some(&about) {
                return s.refresh();
            }
            {
                let mut f = s.facts.borrow_mut();
                f.stays_allowed = now.stays_allowed.or(f.stays_allowed);
                f.message = stays_allowed::trouble(on, now.stays_allowed).map(|t| stays_allowed::words(t, now.kind));
            }
            s.show();
        });
    }

    fn hand_over_calls(self: &Rc<Self>, on: bool) {
        let target = self.target().zip(self.ctx.adb()).filter(|_| !self.facts.borrow().busy);
        let Some((serial, adb)) = target else { return self.show() };
        {
            let mut f = self.facts.borrow_mut();
            f.busy = true;
            f.message = None;
        }
        self.show();
        let (weak, about) = (Rc::downgrade(self), serial.clone());
        hand_over_calls(&self.ctx, adb, serial, on, move |now, trouble| {
            let Some(s) = weak.upgrade() else { return };
            s.facts.borrow_mut().busy = false;
            if s.target().as_ref() != Some(&about) {
                return s.refresh();
            }
            {
                let mut f = s.facts.borrow_mut();
                f.hands_over_calls = now.or(f.hands_over_calls);
                f.message = trouble;
            }
            s.show();
        });
    }

    fn show(&self) {
        let f = self.facts.borrow();
        let (words, health) = f.chip();
        self.chip.set(&words, health);
        self.head.light(f.reachable && f.missing() == 0);
        self.head.set_subtitle(f.detail());
        for r in &self.rows {
            let on = f.granted.get(&r.grant).copied();
            r.root.set_visible(f.lists(r.grant));
            let on = on == Some(true);
            r.mark.set_text(if on { "✓" } else { "•" });
            r.remote.set_visible(!on);
            set_accessible_label(&r.root, &format!("{}: {}", r.grant.title(), if on { "allowed" } else { "to do" }), false);
        }
        let broken = broken::is_on(&self.ctx);
        self.broken.row.set_visible(broken.is_some());
        let broken = broken == Some(true);
        self.broken.set_subtitle(&if broken { broken::when_on(f.stays_allowed) } else { broken::WHEN_OFF.into() });
        self.broken.light(broken);
        self.stays.row.set_visible(f.stays_allowed.is_some());
        let stays = f.stays_allowed == Some(true);
        self.stays.set_subtitle(if stays { stays_allowed::WHEN_ON } else { stays_allowed::WHEN_OFF });
        self.stays.light(stays);
        self.stays.row.set_sensitive(!f.busy);
        self.following.set(true);
        self.broken_switch.set_active(broken);
        self.stays_switch.set_active(stays);
        let calls = f.hands_over_calls == Some(true);
        self.calls_switch.set_active(calls);
        self.following.set(false);
        self.calls.row.set_visible(f.hands_over_calls.is_some());
        self.calls.set_subtitle(if calls { call_handover::WHEN_ON } else { call_handover::WHEN_OFF });
        self.calls.light(calls);
        self.calls.row.set_sensitive(!f.busy);
        self.set_up.set_sensitive(!f.busy && f.reachable && f.missing() > 0);
        self.again.set_sensitive(!f.busy);
        self.every.button.set_visible(!f.granted.is_empty());
        self.every.set("", if f.all { "Hide allowed" } else { "Show all" }, Role::Tonal);
        self.message.set_text(f.message.as_deref().unwrap_or(""));
        self.message.set_visible(f.message.is_some());
    }
}

pub(super) fn group(ctx: &Ctx) -> gtk::Widget {
    let (root, _) = section("Set up your phone");
    let list = switch_list();
    let head = SettingRow::new(Some("smartphone"), "Phone permissions", "");
    head.row.set_activatable(false);
    let chip = StatusChip::plain();
    head.append_trailing(&chip.root);
    list.append(&head.row);
    let rows = Grant::ALL.map(|grant| {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let mark = text("", &["cg-label"]);
        mark.set_width_chars(2);
        let title = wrap_label(grant.title(), &["cg-label"]);
        title.set_hexpand(true);
        // What it is for.
        let remote = text(grant.feature(), &["cg-caption", "cg-ink-muted"]);
        line.append(&mark);
        line.append(&title);
        line.append(&remote);
        let root = bare_row(&line);
        list.append(&root);
        Row { grant, root, mark, remote }
    });
    // None of these is one of the permissions above: "Set up everything" leaves them alone.
    let (broken, broken_switch) = plain_switch_row("broken_screen", "mobile_off", broken::TITLE, "", false);
    list.append(&broken.row);
    let (stays, stays_switch) = plain_switch_row("stays_allowed", "schedule", stays_allowed::TITLE, "", false);
    list.append(&stays.row);
    let (calls, calls_switch) = plain_switch_row("call_handover", "dialpad", call_handover::TITLE, "", false);
    list.append(&calls.row);
    let set_up = PillButton::new("auto_awesome", "Set up everything", Role::Primary).button;
    set_up.set_tooltip_text(Some(
        "Grants what is missing over the encrypted link and checks each one: notifications, files, background, \
         Bluetooth finder, screen wake, Wireless debugging keeper, the camera, and remote control (mirror without a tap, control \
         and typing from this computer).",
    ));
    let again = PillButton::new("refresh", "Check again", Role::Tonal).button;
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    flow(&buttons);
    buttons.append(&set_up);
    buttons.append(&again);
    let every = PillButton::new("", "Show all", Role::Tonal);
    buttons.append(&every.button);
    list.append(&bare_row(&buttons));
    let message = note("");
    root.append(&list);
    root.append(&message);

    let s = Rc::new(Setup {
        ctx: ctx.clone(),
        facts: RefCell::default(),
        checked: RefCell::default(),
        head,
        chip,
        rows: rows.into(),
        set_up,
        again,
        every,
        message,
        broken,
        broken_switch,
        stays,
        stays_switch,
        calls,
        calls_switch,
        following: Cell::new(false),
    });
    let weak = Rc::downgrade(&s);
    s.broken_switch.connect_active_notify(move |sw| {
        if let Some(s) = weak.upgrade().filter(|s| !s.following.get()) {
            let on = sw.is_active();
            glib::idle_add_local_once(move || {
                broken::switch(&s.ctx, on);
                s.show();
            });
        }
    });
    let weak = Rc::downgrade(&s);
    s.stays_switch.connect_active_notify(move |sw| {
        if let Some(s) = weak.upgrade().filter(|s| !s.following.get()) {
            // Not in here: a switch that is set back while it still tells of its change ends up wrong.
            let on = sw.is_active();
            glib::idle_add_local_once(move || s.keep_allowed(on));
        }
    });
    let weak = Rc::downgrade(&s);
    s.calls_switch.connect_active_notify(move |sw| {
        if let Some(s) = weak.upgrade().filter(|s| !s.following.get()) {
            let on = sw.is_active();
            glib::idle_add_local_once(move || s.hand_over_calls(on));
        }
    });
    let weak = Rc::downgrade(&s);
    s.every.button.connect_clicked(move |_| {
        if let Some(s) = weak.upgrade() {
            let all = s.facts.borrow().all;
            s.facts.borrow_mut().all = !all;
            s.show();
        }
    });
    let weak = Rc::downgrade(&s);
    s.set_up.connect_clicked(move |_| {
        if let Some(s) = weak.upgrade() {
            s.set_up_everything();
        }
    });
    let weak = Rc::downgrade(&s);
    s.again.connect_clicked(move |_| {
        if let Some(s) = weak.upgrade() {
            s.refresh();
        }
    });
    if crate::design::demo::enabled() {
        let to_do = [Grant::BatteryUnrestricted, Grant::ScreenCaptureNoPrompt, Grant::ConduitInput];
        let here = Grant::ALL.into_iter().filter(|g| !matches!(g, Grant::Autostart | Grant::Storage));
        let granted = here.map(|g| (g, !to_do.contains(&g)));
        s.facts.replace(Facts { granted: granted.collect(), reachable: true, stays_allowed: Some(false), hands_over_calls: Some(false), ..Facts::default() });
    }
    s.show();
    // While the page shows, another phone is asked at once.
    let (weak, shown) = (Rc::downgrade(&s), root.downgrade());
    crate::scrcpy_ui::get(ctx).changed.add(move || {
        if let Some(s) = weak.upgrade().filter(|_| shown.upgrade().is_some_and(|r| r.is_mapped())) {
            if *s.checked.borrow() != s.target() {
                let s = Rc::clone(&s);
                glib::idle_add_local_once(move || s.refresh());
            }
        }
    });
    root.connect_map(move |_| s.refresh());
    root.upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_left_to_do_is_listed() {
        let granted = Granted::from([(Grant::BatteryUnrestricted, true), (Grant::ConduitInput, false)]);
        let mut f = Facts { granted, reachable: true, ..Facts::default() };
        let lists = |f: &Facts| [Grant::BatteryUnrestricted, Grant::ConduitInput, Grant::Autostart].map(|g| f.lists(g));
        assert_eq!(lists(&f), [false, true, false]);
        f.all = true;
        assert_eq!(lists(&f), [true, true, false], "one this phone does not have stays away");
    }

    #[test]
    fn the_words_follow_the_phone() {
        let mut f = Facts { busy: true, ..Facts::default() };
        assert_eq!(f.chip().0, "Checking…");
        f.busy = false;
        assert_eq!(f.chip().0, "Not checked");
        assert!(f.detail().starts_with("Connect the phone"));
        f.reachable = true;
        f.granted = Granted::from([(Grant::NotificationAccess, true), (Grant::ScreenWake, false), (Grant::ConduitInput, false)]);
        assert_eq!(f.chip().0, "2 to do");
        assert!(f.detail().starts_with("No digging"));
        f.granted.values_mut().for_each(|on| *on = true);
        assert_eq!(f.chip().0, "All set");
        assert!(f.detail().starts_with("Everything Conduit needs"));
    }

    #[test]
    fn a_run_says_what_it_came_to() {
        assert_eq!(outcome(&Granted::new()), "The phone went away. Connect it and try again.");
        assert_eq!(outcome(&Granted::from([(Grant::ScreenWake, true)])), "Your phone is set up. Nothing else to do on the phone.");
        let some = Granted::from([(Grant::ConduitInput, false), (Grant::AllFilesAccess, false), (Grant::ScreenWake, true)]);
        assert_eq!(
            outcome(&some),
            "Android refused: All Files Access, Control and type from this computer. Open Conduit on the phone to allow it there."
        );
    }
}

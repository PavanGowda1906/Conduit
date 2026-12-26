//! Game mode: the desktop's pointer is locked and hidden, and mouse and keyboard act on the phone as a
//! real USB mouse and keyboard. Games then turn the camera with the mouse and hide their touch buttons;
//! ordinary clicks reach Android as a finger, which is what makes a game show them.
//!
//! ```text
//! mouse     pointer_lock.rs, on its own thread ─┐
//! keys      the window's first controller ──────┼─> MirrorControl (UHID devices) ─> the mirrored display
//! gamepad   gamepad.rs, on the tokio runtime ───┘      also without game mode
//! ```
//!
//! While it is on, nothing else of [`Input`] sends a pointer event. It ends with the shortcut, with Super, and
//! whenever [`Input::release`] runs: focus lost, view hidden, another window, the stream over. After
//! everything but the shortcut the next click into the picture goes on with it.

use super::gamepad::Gamepads;
use super::host::Host;
use super::input::Input;
use super::pointer_lock::{self, End, Event, PointerLock};
use super::session::Session;
use crate::scrcpy_ui::Listeners;
use crate::shortcuts::{self, KeyCombo, ShortcutAction};
use conduit_mirror::{keys, MirrorControl, VideoSource};
use gtk::prelude::*;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

/// How often the main loop tells the pointer's thread that it is alive.
const BEAT: Duration = Duration::from_millis(500);
/// No app at the front for this long: the last one was closed.
const GONE: Duration = Duration::from_secs(1);
const HINT: Duration = Duration::from_secs(4);
const SUGGESTION: Duration = Duration::from_secs(15);
/// Android ties virtual input devices to a virtual display from this version on.
const SDK_OWN_DISPLAY: u32 = 35;

/// The app at the front of the phone's display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontApp {
    pub package: String,
    pub label: String,
    pub is_game: bool,
}

/// The keys that give the pointer back: the user's (Settings, Keyboard shortcuts). Without any, the
/// shipped ones still do, or nothing but Super would.
fn way_out() -> Option<KeyCombo> {
    shortcuts::combo(ShortcutAction::MirrorGameMode).or(ShortcutAction::MirrorGameMode.default_combo())
}

/// The same as text: `Ctrl+Alt+G`.
pub fn shortcut_text() -> String {
    way_out().map(KeyCombo::display).unwrap_or_default()
}

/// Whether a key press starts game mode.
pub(super) fn is_shortcut(key: gdk::Key, hardware: u32, mods: gdk::ModifierType) -> bool {
    shortcuts::combo(ShortcutAction::MirrorGameMode).is_some_and(|c| is_press(c, key, hardware, mods))
}

/// Whether a key press is `want`. The lock keys never matter, Shift only when it is part of `want`. On a
/// layout without the letter, its place on the keyboard counts.
fn is_press(want: KeyCombo, key: gdk::Key, hardware: u32, mods: gdk::ModifierType) -> bool {
    use gdk::ModifierType as M;
    let Some((k, m)) = shortcuts::chord(want) else { return false };
    let counts = M::CONTROL_MASK | M::ALT_MASK | M::SUPER_MASK | (m & M::SHIFT_MASK);
    mods & counts == m && crate::pcmode::shortcut_key(key, hardware, mods).to_lower() == k
}

/// What a new app at the front means.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    Nothing,
    Enter,
    Leave,
    Suggest,
}

/// `choice`: the user's answer for this app. `entered_for`: game mode is on (or waits for a click)
/// because of this app.
fn next_step(front: Option<&FrontApp>, choice: Option<bool>, entered_for: Option<&str>, asked: bool) -> Step {
    let Some(f) = front else { return if entered_for.is_some() { Step::Leave } else { Step::Nothing } };
    if entered_for == Some(f.package.as_str()) {
        return Step::Nothing;
    }
    match choice {
        Some(true) => Step::Enter,
        _ if entered_for.is_some() => Step::Leave,
        None if f.is_game && !asked => Step::Suggest,
        _ => Step::Nothing,
    }
}

/// A button's name and what it does.
type Choice = (&'static str, Box<dyn Fn()>);

/// The line over the picture.
struct Hint {
    root: gtk::Box,
    label: gtk::Label,
    buttons: gtk::Box,
    timer: Cell<Option<glib::SourceId>>,
}

pub struct Game {
    me: Weak<Game>,
    input: RefCell<Weak<Input>>,
    widget: glib::WeakRef<gtk::Widget>,
    session: Weak<Session>,
    on: Cell<bool>,
    /// A click into the picture goes on with this.
    waiting: Cell<bool>,
    /// It stays switched on from one mirror to the next, until the user ends it or closes the app.
    wish: Cell<bool>,
    /// The mirror's view: the user's own switching on is such a wish. Not in PC Mode.
    keeps: Cell<bool>,
    lock: RefCell<Option<PointerLock>>,
    /// Counts locks: news of an earlier one means nothing.
    round: Cell<u64>,
    /// The window whose events are taken, the controller and the window's own cursor.
    taken: RefCell<Option<(gtk::Window, gtk::EventController, Option<gdk::Cursor>)>>,
    pub(super) pads: RefCell<Option<Gamepads>>,
    changed: Listeners,
    front: RefCell<Option<FrontApp>>,
    /// No app is at the front since then.
    gone: Cell<Option<Instant>>,
    entered_for: RefCell<Option<String>>,
    asked: RefCell<HashSet<String>>,
    hint: RefCell<Option<Hint>>,
}

impl Game {
    pub(super) fn new(widget: &gtk::Widget, session: &Rc<Session>) -> Rc<Game> {
        Rc::new_cyclic(|me| Game {
            me: me.clone(),
            input: RefCell::default(),
            widget: widget.downgrade(),
            session: Rc::downgrade(session),
            on: Cell::new(false),
            waiting: Cell::new(false),
            wish: Cell::new(false),
            keeps: Cell::new(false),
            lock: RefCell::new(None),
            round: Cell::new(0),
            taken: RefCell::new(None),
            pads: RefCell::new(None),
            changed: Listeners::default(),
            front: RefCell::new(None),
            gone: Cell::new(None),
            entered_for: RefCell::new(None),
            asked: RefCell::default(),
            hint: RefCell::new(None),
        })
    }

    pub(super) fn belongs_to(&self, input: Weak<Input>) {
        *self.input.borrow_mut() = input;
    }

    fn input(&self) -> Option<Rc<Input>> {
        self.input.borrow().upgrade()
    }

    fn host(&self) -> Option<Rc<dyn Host>> {
        self.session.upgrade().map(|s| Rc::clone(s.host()))
    }

    fn control(&self) -> Option<MirrorControl> {
        self.session.upgrade()?.control()
    }

    pub fn is_on(&self) -> bool {
        self.on.get()
    }

    fn is_desktop(&self) -> bool {
        let o = self.session.upgrade().and_then(|s| s.options());
        o.is_some_and(|o| matches!(o.source, VideoSource::NewDisplay(_)))
    }

    /// `f` runs when game mode went on or off, or became available or not.
    pub fn connect_changed(&self, f: impl Fn() + 'static) -> u64 {
        self.changed.add(f)
    }

    pub fn disconnect_changed(&self, id: u64) {
        self.changed.remove(id);
    }

    pub(super) fn emit(&self) {
        self.changed.emit();
    }

    /// Virtual input devices would act on the phone's own screen instead of the display shown here.
    fn wrong_display(&self) -> bool {
        self.is_desktop() && self.host().and_then(|h| h.phone_sdk()).is_some_and(|v| v < SDK_OWN_DISPLAY)
    }

    /// Whether [`Game::set`] can work now; if not, why, ready to show.
    pub fn available(&self) -> Result<(), String> {
        let Some(w) = self.widget.upgrade() else { return Err("Nothing is shown.".into()) };
        if let Some(why) = pointer_lock::missing(&w.display()) {
            return Err(why.into());
        }
        if self.wrong_display() {
            return Err("Game mode on a separate desktop needs Android 15 or newer.".into());
        }
        match self.control().and_then(|c| c.video_size()) {
            Some(_) => Ok(()),
            None => Err("Game mode is available once the phone's picture is here.".into()),
        }
    }

    /// On: keyboard and mouse belong to the phone until its shortcut. Says why when it can't.
    pub fn set(&self, on: bool) {
        self.entered_for.take();
        self.waiting.set(false);
        if !on {
            self.wish.set(false);
            return self.leave();
        }
        match self.enter() {
            Ok(()) => self.wish.set(self.keeps.get()),
            Err(why) => self.say(&why),
        }
    }

    /// Like on the Mac, a mirror that starts later has game mode too while it is switched on.
    pub fn keep_for_next(&self) {
        self.keeps.set(true);
    }

    /// The switch on the Mirror card. Without a picture it counts from the next start.
    pub fn switch(&self, on: bool) {
        if on {
            self.wish.set(true);
            self.picture_here();
        } else {
            self.set(false);
        }
        self.emit();
    }

    /// Switched on, also while the pointer is free or no picture is there.
    pub fn is_wished(&self) -> bool {
        self.wish.get() || self.waiting.get() || self.is_on()
    }

    /// Why this desktop can't lock the pointer.
    pub fn missing(&self) -> Option<String> {
        self.widget.upgrade().and_then(|w| pointer_lock::missing(&w.display())).map(str::to_owned)
    }

    pub fn phone_sdk(&self) -> Option<u32> {
        self.host().and_then(|h| h.phone_sdk())
    }

    /// A picture came, or the switch was turned on.
    pub(super) fn picture_here(&self) {
        if !self.wish.get() || self.is_on() || self.waiting.get() || self.available().is_err() {
            return;
        }
        if self.enter().is_err() {
            // The picture has not got the keyboard.
            self.wait_for_click();
        }
    }

    fn wait_for_click(&self) {
        self.waiting.set(true);
        self.say("Click the picture to lock the mouse");
    }

    /// What the shortcut does: gives the pointer back, or starts game mode.
    pub fn toggle(&self) {
        self.set(!self.is_on());
    }

    fn enter(&self) -> Result<(), String> {
        if self.is_on() {
            return Ok(());
        }
        self.available()?;
        let (Some(input), Some(w), Some(control)) = (self.input(), self.widget.upgrade(), self.control()) else {
            return Err("Nothing is shown.".into());
        };
        // Lifts what is held, fingers too: from here on there are none.
        input.release();
        w.grab_focus();
        let window = w.root().and_downcast::<gtk::Window>();
        let surface = window.as_ref().and_then(|w| w.surface());
        let (Some(window), Some(surface)) = (window, surface) else { return Err("The window is not open.".into()) };
        if !w.has_focus() || !window.is_active() {
            return Err("Click into the picture first.".into());
        }
        control.attach_mouse();
        let raw = self.host().is_none_or(|h| h.game_raw());
        let (tell, news) = async_channel::unbounded();
        let lock = PointerLock::start(&surface, control, raw, move |e| {
            let _ = tell.try_send(e);
        })?;
        lock.beat(input.turn());
        *self.lock.borrow_mut() = Some(lock);
        self.on.set(true);
        self.take_window(&window);
        input.sync_keyboard();
        let round = self.round.get() + 1;
        self.round.set(round);
        let me = self.me.clone();
        glib::spawn_future_local(async move {
            while let Ok(e) = news.recv().await {
                let Some(g) = me.upgrade().filter(|g| g.round.get() == round) else { return };
                g.news(e);
            }
        });
        let me = self.me.clone();
        glib::timeout_add_local(BEAT, move || {
            let Some(g) = me.upgrade().filter(|g| g.round.get() == round && g.is_on()) else {
                return glib::ControlFlow::Break;
            };
            if let (Some(l), Some(i)) = (&*g.lock.borrow(), g.input()) {
                l.beat(i.turn());
            }
            glib::ControlFlow::Continue
        });
        self.emit();
        Ok(())
    }

    fn news(&self, e: Event) {
        let why = match e {
            Event::Ended(End::Refused) if self.wish.get() => {
                self.leave();
                return self.wait_for_click();
            }
            Event::Locked => {
                return self.show(&format!("Press {} to release the mouse", shortcut_text()), Vec::new(), HINT);
            }
            Event::Ended(End::Refused) => "The mouse could not be captured. Move it over the picture and try again.",
            Event::Ended(End::Broken) => "The mouse could not be captured.",
            Event::Ended(End::Desktop | End::Stalled) => {
                // The next click takes it back.
                self.pause();
                return;
            }
            Event::Ended(End::PhoneGone) => return self.leave(),
        };
        self.leave();
        self.say(why);
    }

    /// Gives the pointer back at once. The next click into the picture captures it again.
    pub(super) fn pause(&self) {
        if self.is_on() {
            self.leave();
            self.waiting.set(true);
        }
    }

    /// Everything back as it was. The pointer is free when this returns.
    fn leave(&self) {
        if !self.on.replace(false) {
            return;
        }
        self.round.set(self.round.get() + 1);
        drop(self.lock.take());
        if let Some((window, controller, cursor)) = self.taken.take() {
            window.remove_controller(&controller);
            window.set_cursor(cursor.as_ref());
        }
        if let Some(w) = self.widget.upgrade() {
            w.set_cursor(None);
        }
        if let Some(c) = self.control() {
            c.release_all();
            c.detach_mouse();
        }
        if let Some(i) = self.input() {
            i.sync_keyboard();
        }
        self.hide_hint();
        self.emit();
    }

    /// Keys, clicks and touches of the whole window belong to the phone: no input method, shortcut or
    /// key repeat of this app sees them.
    fn take_window(&self, window: &gtk::Window) {
        let c = gtk::EventControllerLegacy::new();
        c.set_propagation_phase(gtk::PropagationPhase::Capture);
        let me = self.me.clone();
        c.connect_event(move |_, e| match me.upgrade() {
            Some(g) => g.on_event(e),
            None => glib::Propagation::Proceed,
        });
        let own = window.cursor();
        // GTK shows the cursor of whatever the pointer rests on, and widgets without one inherit it.
        let none = gdk::Cursor::from_name("none", None);
        window.set_cursor(none.as_ref());
        if let Some(w) = self.widget.upgrade() {
            w.set_cursor(none.as_ref());
        }
        // The newest controller is asked first.
        window.add_controller(c.clone());
        *self.taken.borrow_mut() = Some((window.clone(), c.upcast(), own));
    }

    fn on_event(&self, e: &gdk::Event) -> glib::Propagation {
        use gdk::EventType as T;
        const GO: glib::Propagation = glib::Propagation::Proceed;
        const STOP: glib::Propagation = glib::Propagation::Stop;
        if !self.is_on() {
            return GO;
        }
        match e.event_type() {
            T::KeyPress | T::KeyRelease => {
                let Some(k) = e.downcast_ref::<gdk::KeyEvent>() else { return GO };
                let (key, hardware) = (k.keyval(), k.keycode());
                let down = e.event_type() == T::KeyPress;
                let out = way_out().is_some_and(|c| {
                    // GTK's own comparison knows what Shift makes of a digit.
                    let same = shortcuts::chord(c).is_some_and(|(key, mods)| k.matches(key, mods) == gdk::KeyMatch::Exact);
                    same || is_press(c, key, hardware, e.modifier_state())
                });
                if down && out {
                    self.set(false);
                    return STOP;
                }
                if matches!(key, gdk::Key::Super_L | gdk::Key::Super_R) {
                    // The desktop's key, and PC Mode's launcher.
                    if down {
                        self.pause();
                    }
                    return GO;
                }
                if let (Some(usage), Some(c)) = (keys::hid_usage(hardware), self.control()) {
                    // Repeats of a held key change nothing: Android repeats by itself.
                    c.hid_key(usage, down);
                }
                // Others saw the presses before game mode; their releases must reach them.
                if down {
                    STOP
                } else {
                    GO
                }
            }
            // The pointer's own thread sends these.
            T::ButtonPress | T::MotionNotify | T::Scroll => STOP,
            T::TouchBegin | T::TouchUpdate | T::TouchpadPinch | T::TouchpadSwipe | T::TouchpadHold => STOP,
            _ => GO,
        }
    }

    // ---- From `Input` ----------------------------------------------------------------------------

    /// A click into the picture. True: it captured the mouse and is not for the phone.
    pub(super) fn click(&self) -> bool {
        if !self.waiting.replace(false) {
            return false;
        }
        let entered = self.enter();
        if let Err(why) = &entered {
            self.say(why);
        }
        entered.is_ok()
    }

    /// The connection came or went, or the focus did.
    pub(super) fn sync_gamepads(&self, focused: bool) {
        let mut pads = self.pads.borrow_mut();
        let Some(c) = self.control().filter(|_| !self.wrong_display()) else {
            *pads = None;
            return;
        };
        if self.host().is_some_and(|h| !h.passes_gamepads()) {
            *pads = None;
            return;
        }
        if pads.is_none() && focused {
            *pads = self.host().map(|h| Gamepads::start(&h.runtime(), c));
        }
        if let Some(p) = &*pads {
            p.set_active(focused);
        }
    }

    /// The connection ended: nothing is remembered of it.
    pub(super) fn forget(&self) {
        self.pads.take();
        self.leave();
        self.waiting.set(false);
        self.entered_for.take();
        self.front.take();
        self.hide_hint();
        self.emit();
    }

    /// Controllers passed on to the phone now.
    pub fn gamepads(&self) -> usize {
        self.pads.borrow().as_ref().map_or(0, Gamepads::count)
    }

    // ---- Per app ---------------------------------------------------------------------------------

    /// The app at the front of the phone's display changed. Starts game mode for an app that the user
    /// chose it for, and offers it once for other games.
    pub fn set_front_app(&self, app: Option<FrontApp>) {
        if app.is_some() {
            self.gone.set(None);
            return self.front_changed(app);
        }
        // The list of windows is empty for a moment while a new one opens.
        if self.front.borrow().is_none() || self.gone.get().is_some() {
            return;
        }
        let since = Instant::now();
        self.gone.set(Some(since));
        let me = self.me.clone();
        glib::timeout_add_local_once(GONE, move || {
            if let Some(g) = me.upgrade().filter(|g| g.gone.get() == Some(since)) {
                g.gone.set(None);
                g.front_changed(None);
            }
        });
    }

    fn front_changed(&self, app: Option<FrontApp>) {
        if *self.front.borrow() == app || self.available().is_err() {
            return;
        }
        *self.front.borrow_mut() = app.clone();
        let choice = app.as_ref().and_then(|a| self.auto(&a.package));
        let asked = self.is_on() || app.as_ref().is_some_and(|a| self.asked.borrow().contains(&a.package));
        let step = next_step(app.as_ref(), choice, self.entered_for.borrow().as_deref(), asked);
        // An offer for the app before.
        if self.hint.borrow().as_ref().is_some_and(|h| h.buttons.is_visible()) {
            self.hide_hint();
        }
        match (step, app) {
            (Step::Enter, Some(a)) => {
                if self.enter().is_err() {
                    // The keyboard is somewhere else: the first click into the game captures the mouse.
                    self.waiting.set(true);
                }
                *self.entered_for.borrow_mut() = Some(a.package);
            }
            // The app only had what the user wants anyway.
            (Step::Leave, _) if self.wish.get() => drop(self.entered_for.take()),
            (Step::Leave, _) => self.set(false),
            (Step::Suggest, Some(a)) => {
                self.asked.borrow_mut().insert(a.package.clone());
                self.suggest(a);
            }
            _ => {}
        }
    }

    pub fn front_app(&self) -> Option<FrontApp> {
        self.front.borrow().clone()
    }

    /// The user's choice for an app: always, never, or none made yet.
    pub fn auto(&self, package: &str) -> Option<bool> {
        self.host()?.game_choice(package)
    }

    pub fn set_auto(&self, package: &str, choice: Option<bool>) {
        if let Some(h) = self.host() {
            h.set_game_choice(package, choice);
        }
        self.emit();
    }

    fn suggest(&self, a: FrontApp) {
        let action = |f: fn(&Game, &str)| -> Box<dyn Fn()> {
            let (me, package) = (self.me.clone(), a.package.clone());
            Box::new(move || {
                if let Some(g) = me.upgrade() {
                    g.hide_hint();
                    f(&g, &package);
                }
            })
        };
        let buttons = vec![
            ("Turn on", action(|g, _| g.set(true))),
            (
                "Always for this app",
                action(|g, p| {
                    g.set_auto(p, Some(true));
                    g.set(true);
                    if g.is_on() {
                        *g.entered_for.borrow_mut() = Some(p.to_owned());
                    }
                }),
            ),
            ("Not for this app", action(|g, p| g.set_auto(p, Some(false)))),
        ];
        let text = format!("Game mode gives {} a real mouse and keyboard", a.label);
        self.show(&text, buttons, SUGGESTION);
    }

    // ---- The line over the picture ---------------------------------------------------------------

    fn say(&self, text: &str) {
        self.show(text, Vec::new(), HINT);
    }

    fn show(&self, text: &str, buttons: Vec<Choice>, long: Duration) {
        if self.hint.borrow().is_none() {
            *self.hint.borrow_mut() = self.build_hint();
        }
        let hint = self.hint.borrow();
        let Some(h) = &*hint else {
            // No room over this picture.
            if let Some(host) = self.host() {
                host.notice(text);
            }
            return;
        };
        while let Some(old) = h.buttons.first_child() {
            h.buttons.remove(&old);
        }
        // Only a question takes clicks; a hint lets them through to the picture.
        h.root.set_can_target(!buttons.is_empty());
        h.buttons.set_visible(!buttons.is_empty());
        for (name, f) in buttons {
            let b = gtk::Button::with_label(name);
            b.set_focus_on_click(false);
            b.connect_clicked(move |_| f());
            h.buttons.append(&b);
        }
        h.label.set_label(text);
        h.root.set_visible(true);
        h.root.announce(text, gtk::AccessibleAnnouncementPriority::Medium);
        let me = self.me.clone();
        let timer = glib::timeout_add_local_once(long, move || {
            if let Some(g) = me.upgrade() {
                if let Some(h) = &*g.hint.borrow() {
                    h.timer.take();
                    h.root.set_visible(false);
                }
            }
        });
        if let Some(old) = h.timer.replace(Some(timer)) {
            old.remove();
        }
    }

    fn hide_hint(&self) {
        if let Some(h) = &*self.hint.borrow() {
            if let Some(t) = h.timer.take() {
                t.remove();
            }
            h.root.set_visible(false);
            h.buttons.set_visible(false);
        }
    }

    #[cfg(test)]
    pub(super) fn shown_hint(&self) -> Option<String> {
        self.hint.borrow().as_ref().filter(|h| h.root.is_visible()).map(|h| h.label.label().into())
    }

    fn build_hint(&self) -> Option<Hint> {
        let over = self.widget.upgrade()?.ancestor(gtk::Overlay::static_type()).and_downcast::<gtk::Overlay>()?;
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        for c in ["osd", "toolbar", "game-hint"] {
            root.add_css_class(c);
        }
        root.set_halign(gtk::Align::Center);
        root.set_valign(gtk::Align::Start);
        root.set_margin_top(20);
        let label = gtk::Label::new(None);
        label.set_wrap(true);
        label.set_margin_start(8);
        label.set_margin_end(8);
        root.append(&label);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        root.append(&buttons);
        over.add_overlay(&root);
        Some(Hint { root, label, buttons, timer: Cell::new(None) })
    }
}

impl Drop for Game {
    fn drop(&mut self) {
        self.leave();
        if let Some(h) = self.hint.take() {
            if let Some(t) = h.timer.take() {
                t.remove();
            }
            if let Some(o) = h.root.parent().and_downcast::<gtk::Overlay>() {
                o.remove_overlay(&h.root);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shortcut() {
        use gdk::{Key, ModifierType as M};
        // `G` by position (evdev 34, plus 8 as in X11).
        const HARDWARE_G: u32 = 42;
        let both = M::CONTROL_MASK | M::ALT_MASK;
        assert_eq!(shortcut_text(), "Ctrl+Alt+G");
        assert!(is_shortcut(Key::g, HARDWARE_G, both));
        assert!(is_shortcut(Key::G, HARDWARE_G, both | M::SHIFT_MASK));
        assert!(is_shortcut(Key::G, HARDWARE_G, both | M::LOCK_MASK));
        assert!(is_shortcut(Key::Cyrillic_pe, HARDWARE_G, both), "no G on this layout");
        assert!(is_shortcut(Key::g, 30, both), "Dvorak: where the letter is");
        assert!(!is_shortcut(Key::i, HARDWARE_G, both), "Dvorak: not where it isn't");
        assert!(!is_shortcut(Key::g, HARDWARE_G, M::CONTROL_MASK));
        assert!(!is_shortcut(Key::g, HARDWARE_G, both | M::SUPER_MASK));
        // The user's own keys, and then not the shipped ones.
        let own = KeyCombo::parse("<Control><Shift>F9").expect("keys");
        assert!(is_press(own, Key::F9, 75, M::CONTROL_MASK | M::SHIFT_MASK));
        assert!(!is_press(own, Key::F9, 75, M::CONTROL_MASK));
        assert!(!is_press(own, Key::g, HARDWARE_G, both));
    }

    #[test]
    fn apps_coming_to_the_front() {
        let app = |p: &str, is_game| FrontApp { package: p.into(), label: String::new(), is_game };
        let (game, notes) = (app("a.game", true), app("a.notes", false));
        assert_eq!(next_step(Some(&game), None, None, false), Step::Suggest);
        assert_eq!(next_step(Some(&game), None, None, true), Step::Nothing, "asked once");
        assert_eq!(next_step(Some(&game), Some(false), None, false), Step::Nothing);
        assert_eq!(next_step(Some(&game), Some(true), None, false), Step::Enter);
        assert_eq!(next_step(Some(&notes), Some(true), None, false), Step::Enter, "chosen for any app");
        assert_eq!(next_step(Some(&notes), None, None, false), Step::Nothing);
        assert_eq!(next_step(Some(&notes), None, Some("a.game"), false), Step::Leave);
        assert_eq!(next_step(Some(&game), Some(true), Some("a.game"), true), Step::Nothing);
        assert_eq!(next_step(None, None, Some("a.game"), false), Step::Leave);
    }
}

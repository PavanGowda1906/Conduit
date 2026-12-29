//! Desktop input to Android input. [`Pointers`] and [`Keys`] hold the rules and no GTK; [`Input`]
//! connects them to a widget's events and sends the result. An event reaches the engine's queue
//! inside its own GTK callback: nothing waits for another turn of the main loop.

use super::double_click::DoubleClick;
use super::game::{self, Game};
use super::host::{ClipboardRules, Handed};
use super::locks::Locks;
use super::session::Session;
use super::surface::Placement;
use super::touchpad::{self, Direction, EdgeStep, EdgeSwipe, Owner, Steps, Swipe, Swiped};
use conduit_mirror::control::{button, CLIPBOARD_MAX_BYTES};
use conduit_mirror::keys::{self, keycode, KeyOutcome, Lights};
use conduit_mirror::{ControlMessage, KeyAction, MirrorControl, PointerId, TouchAction, VideoSource};
use conduit_platform::clipboard::CONCEALED_TYPE;
use conduit_scrcpy::front::PhoneFront;
use conduit_scrcpy::pcmode::PcModeRightClick;
use conduit_scrcpy::shell::hand_over;
use gtk::glib::translate::ToGlibPtr;
use gtk::prelude::*;
use gtk::{gdk, gio, glib, graphene};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::time::Duration;
use zeroize::Zeroizing;

/// What a mouse button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonAction {
    /// The button itself, as on a mouse plugged into the phone.
    Click,
    /// Back, or wake the phone when its screen is off.
    Back,
    Home,
    Recents,
    /// Forward, as in a browser.
    Forward,
    Nothing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeyboardMode {
    /// Text follows the desktop's layout, dead keys and input method.
    #[default]
    Text,
    /// A hardware keyboard attached to the phone: every key by position, held as long as it is held
    /// here, with the layout chosen on the phone. For games and PC Mode.
    Hardware,
}

/// Sees every key first; true keeps it from the phone.
pub type KeyFilter = Rc<dyn Fn(gdk::Key, gdk::ModifierType) -> bool>;

#[derive(Clone)]
pub struct InputOptions {
    pub right: ButtonAction,
    pub middle: ButtonAction,
    /// The side buttons: click through, or Back and [`InputOptions::forward`].
    pub side_buttons_click: bool,
    pub forward: ButtonAction,
    /// Ctrl + drag makes a second finger mirrored at the centre (pinch, rotate).
    pub ctrl_drag_pinch: bool,
    pub hover: bool,
    /// Ctrl + click is the middle button: the engine's mouse events carry no Ctrl, but browsers open a new
    /// tab for that button.
    pub ctrl_click_middle: bool,
    /// Two fingers to the side at the picture's left edge: Back.
    pub edge_back: bool,
    /// Three fingers: up recent apps, down Home, to a side Back. PC Mode's window has its own.
    pub swipes: bool,
    pub keyboard: KeyboardMode,
    /// For shortcuts of the page itself (full screen, leaving capture).
    pub key_filter: Option<KeyFilter>,
}

impl InputOptions {
    pub fn phone() -> InputOptions {
        InputOptions {
            right: ButtonAction::Back,
            middle: ButtonAction::Home,
            side_buttons_click: false,
            forward: ButtonAction::Recents,
            ctrl_drag_pinch: true,
            hover: true,
            ctrl_click_middle: false,
            edge_back: true,
            swipes: true,
            keyboard: KeyboardMode::Text,
            key_filter: None,
        }
    }

    pub fn desktop(right_click: PcModeRightClick) -> InputOptions {
        InputOptions {
            right: match right_click {
                PcModeRightClick::ContextMenu => ButtonAction::Click,
                PcModeRightClick::Back => ButtonAction::Back,
            },
            middle: ButtonAction::Click,
            // Android only makes Back of them for a mouse of its own; an app does nothing with the click.
            side_buttons_click: false,
            forward: ButtonAction::Forward,
            // Ctrl + click selects several things on a desktop.
            ctrl_drag_pinch: false,
            hover: true,
            ctrl_click_middle: true,
            edge_back: true,
            swipes: false,
            keyboard: KeyboardMode::Hardware,
            key_filter: None,
        }
    }

    fn action(&self, bit: u32) -> ButtonAction {
        match bit {
            button::SECONDARY => self.right,
            button::TERTIARY => self.middle,
            button::BACK if !self.side_buttons_click => ButtonAction::Back,
            button::FORWARD if !self.side_buttons_click => self.forward,
            _ => ButtonAction::Click,
        }
    }
}

/// A point as fractions of the picture.
type At = (f64, f64);

/// Something for the phone.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Out {
    Button { down: bool, at: At, button: u32, held: u32 },
    Move { at: At, held: u32 },
    Touch { action: TouchAction, id: PointerId, at: At, pressure: f32 },
    Scroll { at: At, h: f64, v: f64, held: u32 },
    Tap(u32),
    BackOrWake,
}

fn deliver(c: &MirrorControl, o: Out) {
    let to = |at: At| c.position(at.0, at.1);
    match o {
        Out::Button { down, at, button, held } => {
            if let Some(p) = to(at) {
                c.mouse_button(down, p, button, held);
            }
        }
        Out::Move { at, held } => {
            if let Some(p) = to(at) {
                c.mouse_move(p, held);
            }
        }
        Out::Touch { action, id, at, pressure } => {
            if let Some(p) = to(at) {
                c.touch(action, id, p, pressure);
            }
        }
        Out::Scroll { at, h, v, held } => {
            if let Some(p) = to(at) {
                c.scroll(p, h as f32, v as f32, held);
            }
        }
        Out::Tap(k) => {
            c.tap_key(k, 0);
        }
        Out::BackOrWake => {
            c.send(ControlMessage::BackOrScreenOn(KeyAction::Down));
            c.send(ControlMessage::BackOrScreenOn(KeyAction::Up));
        }
    }
}

/// Fingers Android accepts at once.
const MAX_FINGERS: u32 = 10;
/// Distance of the two fingers of a touchpad pinch from its centre at scale 1, as a fraction of the
/// picture's shorter side.
const PINCH_RADIUS: f64 = 0.12;

/// Mouse, fingers and pinches.
#[derive(Default)]
struct Pointers {
    /// Buttons down on the phone.
    held: u32,
    /// The left button went out as the middle one.
    as_middle: bool,
    /// Ctrl + drag: both fingers are down, the first one here.
    mirrored: Option<At>,
    fingers: HashMap<usize, (u32, At)>,
    /// Touchpad pinch: where its two fingers are.
    pinch: Option<(At, At)>,
}

impl Pointers {
    fn two(action: TouchAction, a: At, b: At, out: &mut impl FnMut(Out)) {
        let pressure = if action == TouchAction::Up { 0.0 } else { 1.0 };
        out(Out::Touch { action, id: PointerId::GENERIC_FINGER, at: a, pressure });
        out(Out::Touch { action, id: PointerId::VIRTUAL_FINGER, at: b, pressure });
    }

    /// `at` is `None` beside the picture: such a press is not for the phone.
    fn press(&mut self, bit: u32, at: Option<At>, ctrl: bool, o: &InputOptions, out: &mut impl FnMut(Out)) {
        let Some(at) = at else { return };
        match o.action(bit) {
            ButtonAction::Click => {
                if self.mirrored.is_some() {
                    return;
                }
                if bit == button::PRIMARY && ctrl && o.ctrl_drag_pinch && self.held == 0 {
                    self.mirrored = Some(at);
                    return Self::two(TouchAction::Down, at, opposite(at), out);
                }
                let mut bit = bit;
                if bit == button::PRIMARY && ctrl && o.ctrl_click_middle && self.held == 0 {
                    self.as_middle = true;
                    bit = button::TERTIARY;
                }
                self.held |= bit;
                out(Out::Button { down: true, at, button: bit, held: self.held });
            }
            ButtonAction::Back => out(Out::BackOrWake),
            ButtonAction::Home => out(Out::Tap(keycode::HOME)),
            ButtonAction::Recents => out(Out::Tap(keycode::APP_SWITCH)),
            ButtonAction::Forward => out(Out::Tap(keycode::FORWARD)),
            ButtonAction::Nothing => {}
        }
    }

    /// `at` is the nearest point of the picture, `inside` whether the pointer is over it.
    fn motion(&mut self, at: At, inside: bool, o: &InputOptions, out: &mut impl FnMut(Out)) {
        if self.mirrored.is_some() {
            self.mirrored = Some(at);
            Self::two(TouchAction::Move, at, opposite(at), out);
        } else if self.held != 0 {
            out(Out::Move { at, held: self.held });
        } else if inside && o.hover {
            out(Out::Move { at, held: 0 });
        }
    }

    fn release(&mut self, bit: u32, at: At, out: &mut impl FnMut(Out)) {
        if bit == button::PRIMARY && self.mirrored.take().is_some() {
            return Self::two(TouchAction::Up, at, opposite(at), out);
        }
        let bit = if bit == button::PRIMARY && std::mem::take(&mut self.as_middle) { button::TERTIARY } else { bit };
        // Only what the phone knows is down.
        if self.held & bit != 0 {
            self.held &= !bit;
            out(Out::Button { down: false, at, button: bit, held: self.held });
        }
    }

    fn touch(&mut self, action: TouchAction, key: usize, inside: Option<At>, near: At, out: &mut impl FnMut(Out)) {
        match action {
            TouchAction::Down => {
                let Some(at) = inside else { return };
                let free = (0..MAX_FINGERS).find(|n| !self.fingers.values().any(|(used, _)| used == n));
                let Some(n) = free else { return };
                self.fingers.insert(key, (n, at));
                out(Out::Touch { action, id: PointerId::finger(n), at, pressure: 1.0 });
            }
            TouchAction::Move => {
                if let Some((n, at)) = self.fingers.get_mut(&key) {
                    *at = near;
                    out(Out::Touch { action, id: PointerId::finger(*n), at: near, pressure: 1.0 });
                }
            }
            // The compositor took the touch over: Android's Cancel would end every finger.
            _ => {
                if let Some((n, _)) = self.fingers.remove(&key) {
                    out(Out::Touch { action: TouchAction::Up, id: PointerId::finger(n), at: near, pressure: 0.0 });
                }
            }
        }
    }

    /// A touchpad pinch around `centre`; `scale` is relative to its start and `None` at its end.
    /// `aspect` is the picture's width divided by its height.
    fn pinch(&mut self, centre: At, scale: Option<f64>, aspect: f64, out: &mut impl FnMut(Out)) {
        let Some(scale) = scale else {
            if let Some((a, b)) = self.pinch.take() {
                Self::two(TouchAction::Up, a, b, out);
            }
            return;
        };
        if self.held != 0 || self.mirrored.is_some() {
            return;
        }
        let r = PINCH_RADIUS * if scale.is_finite() { scale.clamp(0.1, 8.0) } else { 1.0 };
        // Horizontal fingers, the same distance on the glass for any aspect.
        let dx = if aspect >= 1.0 { r / aspect } else { r };
        let near = |v: f64| v.clamp(0.0, 1.0);
        let (a, b) = ((near(centre.0 - dx), centre.1), (near(centre.0 + dx), centre.1));
        let action = if self.pinch.is_some() { TouchAction::Move } else { TouchAction::Down };
        self.pinch = Some((a, b));
        Self::two(action, a, b, out);
    }

    /// Everything was lifted elsewhere (`MirrorControl::release_all`, or the session is gone).
    fn reset(&mut self) {
        *self = Pointers::default();
    }
}

fn opposite(at: At) -> At {
    (1.0 - at.0, 1.0 - at.1)
}

/// Android scrolls about this many dp per wheel notch.
const DP_PER_NOTCH: f64 = 64.0;
/// Width of a phone's screen in dp, near enough for "the content follows the fingers".
const PHONE_DP: f64 = 400.0;

/// Wheel notches for a touchpad movement in view pixels. `side` is the picture's shorter side in view
/// pixels, `side_dp` the same in Android's units.
fn notches(delta: f64, side: f64, side_dp: f64) -> f64 {
    delta * side_dp / side.max(1.0) / DP_PER_NOTCH
}

/// Scrolling that goes on after the fingers left the touchpad (Wayland leaves that to applications).
#[derive(Debug, Clone, Copy)]
struct Kinetic {
    vx: f64,
    vy: f64,
}

impl Kinetic {
    /// Per second, as in GTK's own scrolled windows.
    const FRICTION: f64 = 4.0;
    /// View pixels per second.
    const SLOWEST: f64 = 25.0;

    fn new(vx: f64, vy: f64) -> Option<Kinetic> {
        let k = Kinetic { vx, vy };
        (vx.is_finite() && vy.is_finite() && k.speed() > Self::SLOWEST).then_some(k)
    }

    fn speed(&self) -> f64 {
        self.vx.hypot(self.vy)
    }

    /// Distance of the next `dt` seconds, `None` when it has come to rest.
    fn step(&mut self, dt: f64) -> Option<(f64, f64)> {
        if self.speed() <= Self::SLOWEST {
            return None;
        }
        let left = (-Self::FRICTION * dt.clamp(0.0, 0.1)).exp();
        let way = (1.0 - left) / Self::FRICTION;
        let d = (self.vx * way, self.vy * way);
        self.vx *= left;
        self.vy *= left;
        Some(d)
    }
}

// ---- Keyboard ------------------------------------------------------------------------------------

/// What the input method did with a key press.
#[derive(Clone, PartialEq, Eq)]
enum Im {
    /// Not asked, or not interested.
    Passed,
    /// Part of a composition or a dead key: nothing to send yet.
    Composing,
    Text(Zeroizing<String>),
}

/// A desktop key press.
#[derive(Clone, Copy)]
struct Press {
    keyval: u32,
    hardware: u32,
    modifiers: u32,
    /// What the key prints.
    unicode: Option<char>,
}

#[derive(Clone, PartialEq, Eq)]
enum KeyOut {
    Key { down: bool, keycode: u32, repeat: u32, meta: u32 },
    Hid { usage: u8, down: bool },
    /// Characters Android's virtual keyboard has.
    Type(Zeroizing<String>),
    /// Any other text, by way of the clipboard.
    Paste(Zeroizing<String>),
    /// Ctrl+V: put the desktop's clipboard on the phone, then press Paste, or these keys instead.
    DesktopPaste { then: Vec<KeyOut> },
}

impl std::fmt::Debug for KeyOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("KeyOut")
    }
}

enum Held {
    Key { keycode: u32, repeats: u32 },
    Hid(u8),
    /// The release means nothing to the phone.
    Quiet,
}

/// Which keys are down and as what they were sent: a release always matches its press, even when
/// the modifiers changed in between.
#[derive(Default)]
struct Keys {
    mode: KeyboardMode,
    down: HashMap<u32, Held>,
    /// Modifiers held here whose press went elsewhere (another window, a panel), pressed on the phone
    /// for the user.
    lent: Vec<u8>,
}

/// The modifiers whose state every key event carries, and their HID usages. Right Alt is not among
/// them: as AltGr it is no modifier GDK reports.
const MODIFIERS: [(u32, [u8; 2]); 3] = [(SHIFT, [0xe1, 0xe5]), (CONTROL, [0xe0, 0xe4]), (ALT, [0xe2, 0xe2])];
const RIGHT_ALT: u8 = 0xe6;

const SHIFT: u32 = 1;
const CONTROL: u32 = 1 << 2;
const ALT: u32 = 1 << 3;
const SUPER: u32 = (1 << 26) | (1 << 28);
const KEYCODE_V: u32 = keycode::A + 21;
const KEYCODE_INSERT: u32 = 124;

/// Ctrl+V, Ctrl+Shift+V, Shift+Insert or a Paste key. The second value: it is plain "paste".
fn is_paste(p: &Press) -> Option<bool> {
    let m = p.modifiers & (SHIFT | CONTROL | ALT | SUPER);
    let key = keys::android_keycode(p.keyval).or_else(|| keys::android_keycode_by_position(p.hardware))?;
    match (key, m) {
        (KEYCODE_V, CONTROL) | (KEYCODE_INSERT, SHIFT) | (keycode::PASTE, 0) => Some(true),
        (KEYCODE_V, m) if m == CONTROL | SHIFT => Some(false),
        _ => None,
    }
}

fn text(s: Zeroizing<String>) -> Option<KeyOut> {
    if s.is_empty() {
        None
    } else if s.chars().all(keys::typeable) {
        Some(KeyOut::Type(s))
    } else {
        Some(KeyOut::Paste(s))
    }
}

impl Keys {
    fn press(&mut self, p: Press, im: Im) -> Option<KeyOut> {
        let repeats = match self.down.get(&p.hardware) {
            Some(Held::Key { repeats, .. }) => repeats + 1,
            // The phone repeats a hardware key by itself.
            Some(Held::Hid(_)) => return None,
            _ => 0,
        };
        let pasting = is_paste(&p);
        match im {
            Im::Composing => {
                self.down.insert(p.hardware, Held::Quiet);
                return None;
            }
            // The input method only confirmed what the key prints: send it as a key, so that games
            // and shortcuts on the phone see one.
            Im::Text(t) if p.unicode.is_none_or(|c| !t.chars().eq([c])) => {
                self.down.insert(p.hardware, Held::Quiet);
                return text(t);
            }
            _ => {}
        }
        if self.mode == KeyboardMode::Hardware {
            let Some(usage) = keys::hid_usage_of(p.keyval, p.hardware) else {
                // Media and other keys without a place on a keyboard.
                let keycode = keys::android_keycode(p.keyval).filter(|_| keys::hid_usage(p.hardware).is_none())?;
                self.down.insert(p.hardware, Held::Key { keycode, repeats });
                return Some(KeyOut::Key { down: true, keycode, repeat: repeats, meta: keys::meta_state(p.modifiers) });
            };
            self.down.insert(p.hardware, Held::Hid(usage));
            let key = KeyOut::Hid { usage, down: true };
            return Some(match pasting {
                Some(_) => KeyOut::DesktopPaste { then: vec![key] },
                None => key,
            });
        }
        let mut outcome = keys::translate(p.keyval, p.hardware, p.modifiers);
        if outcome == KeyOutcome::Ignore {
            // Keysyms of other scripts, which only GTK can read.
            if let Some(c) = p.unicode.filter(|c| *c as u32 >= 0x100) {
                outcome = keys::translate(0x0100_0000 | c as u32, p.hardware, p.modifiers);
            }
        }
        match outcome {
            KeyOutcome::Key { keycode, meta } => {
                let key = KeyOut::Key { down: true, keycode, repeat: repeats, meta };
                match pasting {
                    Some(plain) => {
                        self.down.insert(p.hardware, Held::Quiet);
                        let up = KeyOut::Key { down: false, keycode, repeat: 0, meta };
                        Some(KeyOut::DesktopPaste { then: if plain { Vec::new() } else { vec![key, up] } })
                    }
                    None => {
                        self.down.insert(p.hardware, Held::Key { keycode, repeats });
                        Some(key)
                    }
                }
            }
            KeyOutcome::Text(c) | KeyOutcome::NeedsPaste(c) => {
                self.down.insert(p.hardware, Held::Quiet);
                text(Zeroizing::new(c.to_string()))
            }
            KeyOutcome::Ignore => None,
        }
    }

    /// What brings the phone's modifiers in line with those of a key event (`modifiers`, the state just
    /// before it), so that none is missing after a change of focus and none stays down.
    /// `own` is the event's key.
    fn align(&mut self, own: Option<u8>, modifiers: u32) -> Vec<KeyOut> {
        let mut out = Vec::new();
        if self.mode != KeyboardMode::Hardware {
            return out;
        }
        for (bit, group) in MODIFIERS {
            if own.is_some_and(|u| group.contains(&u)) {
                continue;
            }
            let is = |u: &u8| group.contains(u);
            let down = self.down.values().any(|h| matches!(h, Held::Hid(u) if is(u))) || self.lent.iter().any(is);
            let right_alt = bit == ALT
                && (own == Some(RIGHT_ALT) || self.down.values().any(|h| matches!(h, Held::Hid(RIGHT_ALT))));
            if modifiers & bit != 0 && !down && !right_alt {
                self.lent.push(group[0]);
                out.push(KeyOut::Hid { usage: group[0], down: true });
            } else if modifiers & bit == 0 && down {
                for u in group {
                    let had = self.lent.contains(&u) || self.down.values().any(|h| matches!(h, Held::Hid(v) if *v == u));
                    self.lent.retain(|l| *l != u);
                    self.down.retain(|_, h| !matches!(h, Held::Hid(v) if *v == u));
                    if had {
                        out.push(KeyOut::Hid { usage: u, down: false });
                    }
                }
            }
        }
        out
    }

    /// The key itself goes up, or the modifier that was pressed in its place.
    fn lift(&mut self, usage: Option<u8>, hardware: u32, modifiers: u32) -> Option<KeyOut> {
        if let Some(o) = self.release(hardware, modifiers) {
            return Some(o);
        }
        let (_, group) = MODIFIERS.iter().find(|(_, g)| usage.is_some_and(|u| g.contains(&u)))?;
        let at = self.lent.iter().position(|l| group.contains(l))?;
        Some(KeyOut::Hid { usage: self.lent.remove(at), down: false })
    }

    fn clear(&mut self) {
        self.down.clear();
        self.lent.clear();
    }

    fn release(&mut self, hardware: u32, modifiers: u32) -> Option<KeyOut> {
        match self.down.remove(&hardware)? {
            Held::Key { keycode, .. } => {
                Some(KeyOut::Key { down: false, keycode, repeat: 0, meta: keys::meta_state(modifiers) })
            }
            Held::Hid(usage) => Some(KeyOut::Hid { usage, down: false }),
            Held::Quiet => None,
        }
    }
}

/// What Ctrl+V does with the desktop's clipboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PasteChoice {
    /// Send its text, then paste.
    Send,
    /// Paste what the phone has: Auto-Sync is off, or there is no text here.
    PhoneOwn,
    /// A password manager marked it: neither read nor replaced by something else.
    Refuse,
    /// Files, or a picture without a text beside it: for the app that is open on the phone.
    HandOver,
}

fn paste_choice(rules: ClipboardRules, asked: bool, concealed: bool, has_text: bool, files: bool, picture: bool) -> PasteChoice {
    if !rules.autosync && !asked {
        PasteChoice::PhoneOwn
    } else if concealed {
        PasteChoice::Refuse
    } else if files || (picture && !has_text) {
        PasteChoice::HandOver
    } else if has_text {
        PasteChoice::Send
    } else {
        PasteChoice::PhoneOwn
    }
}

/// A text that is nothing but the path of a picture on this computer, as screenshot tools copy it.
async fn picture_path(t: &str) -> Option<PathBuf> {
    let path = Path::new(t);
    if t.len() > 1024 || !path.is_absolute() || !hand_over::is_picture(path) {
        return None;
    }
    let path = path.to_owned();
    // A folder of another computer may take long to answer.
    gio::spawn_blocking(move || path.is_file().then_some(path)).await.ok()?
}

enum Copied {
    HandOver(Handed),
    Text(Zeroizing<String>),
}

async fn copied(clipboard: &gdk::Clipboard, choice: PasteChoice) -> Option<Copied> {
    if choice == PasteChoice::HandOver {
        if let Ok(v) = clipboard.read_value_future(gdk::FileList::static_type(), glib::Priority::DEFAULT).await {
            let files: Vec<PathBuf> = v.get::<gdk::FileList>().ok()?.files().iter().filter_map(|f| f.path()).collect();
            if !files.is_empty() {
                return Some(Copied::HandOver(Handed::Files(files)));
            }
        }
        if let Some(bytes) = copied_picture(clipboard).await {
            return Some(Copied::HandOver(Handed::Picture(bytes)));
        }
    }
    // Some programs offer a copied link the way files are offered: then its text is meant.
    let t = Zeroizing::new(clipboard.read_text_future().await.ok()??.to_string());
    Some(match picture_path(&t).await {
        Some(path) => Copied::HandOver(Handed::Files(vec![path])),
        None => Copied::Text(t),
    })
}

/// The picture as the other program wrote it, so nothing is converted here on the main thread.
async fn copied_picture(clipboard: &gdk::Clipboard) -> Option<Vec<u8>> {
    let kinds = ["image/png", "image/jpeg", "image/webp", "image/tiff", "image/bmp"];
    let (from, _) = clipboard.read_future(&kinds, glib::Priority::DEFAULT).await.ok()?;
    let to = gio::MemoryOutputStream::new_resizable();
    let end = gio::OutputStreamSpliceFlags::CLOSE_SOURCE | gio::OutputStreamSpliceFlags::CLOSE_TARGET;
    to.splice_future(&from, end, glib::Priority::DEFAULT).await.ok()?;
    Some(to.steal_as_bytes().to_vec()).filter(|b| !b.is_empty())
}

/// An app reads the clipboard only when it handles Paste: the next text must not replace it earlier.
const PASTE_PAUSE: Duration = Duration::from_millis(40);
/// Lock keys pressed quickly one after the other settle before they are compared.
const LOCKS_SETTLE: Duration = Duration::from_millis(250);
/// Shift + right click: longer than Android waits before a touch is a long press (400 to 500 ms).
const LONG_PRESS: Duration = Duration::from_millis(650);
/// Another program may be slow to hand its clipboard over.
const CLIPBOARD_WAIT: Duration = Duration::from_millis(1500);
/// A whole picture, which that program may have to write first.
const PICTURE_WAIT: Duration = Duration::from_secs(10);

/// The input side of a [`Surface`](super::Surface), or of any other widget that shows a session's
/// picture. Lifts everything and lets go of the widget's events when dropped.
pub struct Input {
    me: Weak<Input>,
    widget: glib::WeakRef<gtk::Widget>,
    /// Where the widget draws the picture right now.
    place: Box<dyn Fn() -> Placement>,
    session: Weak<Session>,
    session_handler: Cell<u64>,
    options: RefCell<InputOptions>,
    pointers: RefCell<Pointers>,
    keys: RefCell<Keys>,
    im: gtk::IMMulticontext,
    /// Collects what the input method commits while it looks at a key.
    committed: RefCell<Option<Zeroizing<String>>>,
    /// Where the pointer was last seen over the picture.
    hover: Cell<Option<At>>,
    kinetic: Cell<Option<Kinetic>>,
    ticking: Cell<bool>,
    edge: Cell<EdgeSwipe>,
    coasting: Cell<bool>,
    steps: Cell<Steps>,
    swipe: RefCell<Swipe>,
    /// The finger of a long press made with the right button, and whether the button is still down.
    long_press: Cell<Option<(At, bool)>>,
    locks: RefCell<Locks>,
    locks_timer: RefCell<Option<glib::SourceId>>,
    /// The phone's last report.
    lights: Cell<Option<Lights>>,
    /// The desktop's keyboard, for its Caps Lock and Num Lock.
    keyboard: RefCell<Option<(gdk::Device, [glib::SignalHandlerId; 2])>>,
    /// Compose sequences (`Multi_key`) are the desktop's also with a hardware keyboard.
    compose: gtk::IMContextSimple,
    composing: Cell<bool>,
    /// The layout number of the last key, of several the desktop switches between.
    group: Cell<u32>,
    /// Keys and text in order; `busy` while a paste needs the ones after it to wait.
    queue: RefCell<VecDeque<KeyOut>>,
    busy: Cell<bool>,
    /// Counts [`Input::release`]; a clipboard answer of an earlier count is dropped.
    round: Cell<u64>,
    /// The hardware keyboard is attached to this connection.
    attached: Cell<bool>,
    /// Keys go to the phone ([`Input::set_typing`]).
    typing: Cell<bool>,
    connected: Cell<bool>,
    game: Rc<Game>,
    double_click: RefCell<DoubleClick>,
    on_double_click: RefCell<Option<Rc<dyn Fn()>>>,
    front: RefCell<Option<Front>>,
}

/// What the phone's own screen shows, and what to do once a click has woken it.
type Front = (Rc<dyn Fn() -> Option<PhoneFront>>, Rc<dyn Fn()>);

impl Input {
    /// Sends the input of `widget` (focusable, for the keyboard) to the phone. `place` says where it
    /// draws the picture, asked again for every event. Keep the result as long as the widget.
    #[must_use]
    pub fn attach(
        widget: &impl IsA<gtk::Widget>,
        session: &Rc<Session>,
        options: InputOptions,
        place: impl Fn() -> Placement + 'static,
    ) -> Rc<Input> {
        let widget: &gtk::Widget = widget.upcast_ref();
        let im = gtk::IMMulticontext::new();
        // The input method draws its own preview next to its candidates.
        im.set_use_preedit(false);
        let mode = options.keyboard;
        let this = Rc::new_cyclic(|me: &Weak<Input>| Input {
            me: me.clone(),
            widget: widget.downgrade(),
            place: Box::new(place),
            session: Rc::downgrade(session),
            session_handler: Cell::new(0),
            options: RefCell::new(options),
            pointers: RefCell::default(),
            keys: RefCell::new(Keys { mode, ..Keys::default() }),
            im,
            committed: RefCell::new(None),
            hover: Cell::new(None),
            kinetic: Cell::new(None),
            ticking: Cell::new(false),
            edge: Cell::default(),
            coasting: Cell::new(true),
            steps: Cell::default(),
            swipe: RefCell::default(),
            long_press: Cell::new(None),
            locks: RefCell::default(),
            locks_timer: RefCell::new(None),
            lights: Cell::new(None),
            keyboard: RefCell::new(None),
            compose: gtk::IMContextSimple::new(),
            composing: Cell::new(false),
            group: Cell::new(0),
            queue: RefCell::default(),
            busy: Cell::new(false),
            round: Cell::new(0),
            attached: Cell::new(false),
            typing: Cell::new(true),
            connected: Cell::new(false),
            game: Game::new(widget, session),
            double_click: RefCell::default(),
            on_double_click: RefCell::default(),
            front: RefCell::default(),
        });
        this.game.belongs_to(Rc::downgrade(&this));
        this.wire(widget);
        let weak = Rc::downgrade(&this);
        this.session_handler.set(session.connect_changed(move || {
            if let Some(i) = weak.upgrade() {
                i.session_changed();
            }
        }));
        this.session_changed();
        this
    }

    fn control(&self) -> Option<MirrorControl> {
        self.session.upgrade().and_then(|s| s.control())
    }

    /// Game mode for this view: a locked mouse and a real keyboard, and controllers.
    pub fn game(&self) -> &Rc<Game> {
        &self.game
    }

    /// `f` runs after a plain double click on the picture.
    pub fn set_on_double_click(&self, f: impl Fn() + 'static) {
        *self.on_double_click.borrow_mut() = Some(Rc::new(f));
    }

    /// `front` says what the phone's own screen shows. Its home screen does not get the second of two quick
    /// clicks, and a click wakes a phone that sleeps; `woke` runs then.
    pub fn set_front(&self, front: impl Fn() -> Option<PhoneFront> + 'static, woke: impl Fn() + 'static) {
        *self.front.borrow_mut() = Some((Rc::new(front), Rc::new(woke)));
    }

    /// Degrees the view turned the picture by.
    pub(super) fn turn(&self) -> u16 {
        (self.place)().turn
    }

    pub fn options(&self) -> InputOptions {
        self.options.borrow().clone()
    }

    /// Other bindings from now on. Lifts what is down first.
    pub fn set_options(&self, o: InputOptions) {
        self.release();
        let mode = o.keyboard;
        *self.options.borrow_mut() = o;
        self.set_mode(mode);
    }

    pub fn set_keyboard(&self, mode: KeyboardMode) {
        self.release();
        self.options.borrow_mut().keyboard = mode;
        self.set_mode(mode);
    }

    fn set_mode(&self, mode: KeyboardMode) {
        self.keys.borrow_mut().mode = mode;
        self.sync_keyboard();
        let focused = self.widget.upgrade().is_some_and(|s| s.has_focus());
        if focused && mode == KeyboardMode::Text {
            self.im.focus_in();
        } else {
            self.im.focus_out();
        }
    }

    /// Off: keys stay with this computer (moving the focus with Tab, the app's own shortcuts).
    pub fn set_typing(&self, on: bool) {
        if self.typing.replace(on) != on {
            self.release();
            self.sync_gamepads();
        }
    }

    /// The phone has a hardware keyboard exactly while one is wanted.
    pub(super) fn sync_keyboard(&self) {
        let Some(c) = self.control() else { return self.attached.set(false) };
        let wanted = self.keys.borrow().mode == KeyboardMode::Hardware || self.game.is_on();
        if wanted != self.attached.get() {
            if wanted {
                c.attach_keyboard();
                self.locks.borrow_mut().attached();
                self.check_locks_soon();
            } else {
                c.detach_keyboard();
            }
            self.attached.set(wanted);
        }
    }

    fn session_changed(&self) {
        let connected = self.control().is_some();
        if self.connected.replace(connected) != connected {
            // A new connection knows nothing of what was held before.
            self.attached.set(false);
            self.game.forget();
            self.release();
        }
        self.sync_keyboard();
        if let Some(l) = self.session.upgrade().and_then(|s| s.lights()) {
            if self.lights.replace(Some(l)) != Some(l) {
                self.locks.borrow_mut().reported(l);
                self.check_locks_soon();
            }
        } else {
            self.lights.set(None);
        }
        self.sync_gamepads();
        self.game.picture_here();
    }

    /// Controllers act on the phone while the view has the keyboard.
    fn sync_gamepads(&self) {
        let focused = self.widget.upgrade().is_some_and(|w| {
            let active = w.root().and_downcast::<gtk::Window>().is_some_and(|r| r.is_active());
            active && w.has_focus() && w.is_mapped()
        });
        self.game.sync_gamepads(focused && self.typing.get());
    }

    /// Lifts everything on the phone: focus lost, view hidden, session over.
    pub fn release(&self) {
        self.game.pause();
        self.round.set(self.round.get() + 1);
        self.kinetic.set(None);
        self.pointers.borrow_mut().reset();
        self.keys.borrow_mut().clear();
        self.long_press.set(None);
        self.edge.set(EdgeSwipe::default());
        self.composing.set(false);
        self.compose.reset();
        self.queue.borrow_mut().clear();
        self.busy.set(false);
        self.im.reset();
        if let Some(c) = self.control() {
            c.release_all();
        }
    }

    // ---- Events ----------------------------------------------------------------------------------

    fn wire(self: &Rc<Self>, surface: &gtk::Widget) {
        let on = |f: fn(&Rc<Input>, &gdk::Event) -> glib::Propagation| {
            let weak = Rc::downgrade(self);
            move |e: &gdk::Event| weak.upgrade().map_or(glib::Propagation::Proceed, |i| f(&i, e))
        };
        // One raw controller: GTK gives it every event of an implicit grab, so a drag goes on
        // outside the view and always ends.
        let raw = gtk::EventControllerLegacy::new();
        let f = on(Input::on_event);
        raw.connect_event(move |_, e| f(e));
        surface.add_controller(raw);

        let motion = gtk::EventControllerMotion::new();
        let weak = Rc::downgrade(self);
        motion.connect_leave(move |_| {
            if let Some(i) = weak.upgrade() {
                i.hover.set(None);
                if let Some(c) = i.control() {
                    c.mouse_leave();
                }
            }
        });
        surface.add_controller(motion);

        let scroll = gtk::EventControllerScroll::new(
            gtk::EventControllerScrollFlags::BOTH_AXES | gtk::EventControllerScrollFlags::KINETIC,
        );
        let weak = Rc::downgrade(self);
        scroll.connect_scroll_begin(move |_| {
            if let Some(i) = weak.upgrade() {
                i.kinetic.set(None);
                i.scroll_begins();
            }
        });
        let weak = Rc::downgrade(self);
        scroll.connect_scroll_end(move |_| {
            if let Some(i) = weak.upgrade() {
                i.scroll_ends();
            }
        });
        let weak = Rc::downgrade(self);
        scroll.connect_scroll(move |c, dx, dy| {
            let Some(i) = weak.upgrade() else { return glib::Propagation::Proceed };
            i.kinetic.set(None);
            if i.game.is_on() {
                return glib::Propagation::Stop;
            }
            if let Some(control) = i.control() {
                control.set_mouse_meta(keys::meta_state(c.current_event_state().bits()));
            }
            if c.unit() == gdk::ScrollUnit::Wheel {
                let shift = c.current_event_state().contains(gdk::ModifierType::SHIFT_MASK);
                let (dx, dy) = if shift && dx == 0.0 { (dy, 0.0) } else { (dx, dy) };
                i.scroll(dx, dy)
            } else {
                i.scroll_fingers(dx, dy)
            }
        });
        let weak = Rc::downgrade(self);
        scroll.connect_decelerate(move |c, vx, vy| {
            if let Some(i) = weak.upgrade().filter(|i| c.unit() == gdk::ScrollUnit::Surface && i.may_coast()) {
                i.coast(vx, vy);
            }
        });
        surface.add_controller(scroll);

        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |c, key, hardware, mods| match weak.upgrade() {
            Some(i) if i.on_key(c.current_event().as_ref(), key, hardware, mods) => glib::Propagation::Stop,
            _ => glib::Propagation::Proceed,
        });
        let weak = Rc::downgrade(self);
        keys.connect_key_released(move |c, key, hardware, mods| {
            let Some(i) = weak.upgrade() else { return };
            if i.keys.borrow().mode == KeyboardMode::Text {
                if let Some(e) = c.current_event() {
                    // The answer doesn't matter: a release follows what its press was sent as.
                    let _ = i.im.filter_keypress(&e);
                }
            }
            i.on_key_up(key, hardware, mods);
        });
        surface.add_controller(keys);

        let focus = gtk::EventControllerFocus::new();
        let weak = Rc::downgrade(self);
        focus.connect_enter(move |_| {
            let Some(i) = weak.upgrade() else { return };
            i.sync_gamepads();
            if i.keys.borrow().mode == KeyboardMode::Text {
                i.im.focus_in();
            }
            i.check_locks_soon();
        });
        let weak = Rc::downgrade(self);
        focus.connect_leave(move |_| {
            if let Some(i) = weak.upgrade() {
                i.im.focus_out();
                i.release();
                i.sync_gamepads();
            }
        });
        surface.add_controller(focus);

        let weak = Rc::downgrade(self);
        surface.connect_unmap(move |_| {
            if let Some(i) = weak.upgrade() {
                i.release();
                i.sync_gamepads();
            }
        });

        // Another window came to the front: keys released there never arrive here.
        let weak = Rc::downgrade(self);
        let watched: RefCell<Option<(gtk::Window, glib::SignalHandlerId)>> = RefCell::new(None);
        let watch = move |s: &gtk::Widget| {
            if let Some((w, id)) = watched.take() {
                w.disconnect(id);
            }
            let Some(w) = s.root().and_downcast::<gtk::Window>() else { return };
            let weak = weak.clone();
            let id = w.connect_is_active_notify(move |w| {
                let Some(i) = weak.upgrade() else { return };
                if !w.is_active() {
                    i.release();
                }
                i.sync_gamepads();
            });
            *watched.borrow_mut() = Some((w, id));
        };
        // The view may already be in its window.
        watch(surface);
        surface.connect_root_notify(watch);

        self.compose.set_client_widget(Some(surface));
        let weak = Rc::downgrade(self);
        self.compose.connect_commit(move |_, t| {
            let Some(i) = weak.upgrade() else { return };
            let mut committed = i.committed.borrow_mut();
            if let Some(c) = &mut *committed {
                c.push_str(t);
            }
        });
        self.im.set_client_widget(Some(surface));
        let weak = Rc::downgrade(self);
        self.im.connect_commit(move |_, t| {
            let Some(i) = weak.upgrade() else { return };
            if let Some(c) = &mut *i.committed.borrow_mut() {
                return c.push_str(t);
            }
            // An input method with its own window answers whenever it likes.
            let out = text(Zeroizing::new(t.to_owned()));
            i.send(out);
        });
    }

    fn point(&self, e: &gdk::Event) -> Option<(f64, f64)> {
        let surface = self.widget.upgrade()?;
        let (x, y) = e.position()?;
        let native = surface.native()?;
        let (dx, dy) = native.surface_transform();
        let p = native.compute_point(&surface, &graphene::Point::new((x - dx) as f32, (y - dy) as f32))?;
        Some((f64::from(p.x()), f64::from(p.y())))
    }

    /// (over the picture, nearest point of it)
    fn at(&self, e: &gdk::Event) -> Option<(Option<At>, At)> {
        let (x, y) = self.point(e)?;
        let p = (self.place)();
        Some((p.fraction(x, y), p.clamped(x, y)?))
    }

    fn on_event(self: &Rc<Self>, e: &gdk::Event) -> glib::Propagation {
        use gdk::EventType as T;
        const GO: glib::Propagation = glib::Propagation::Proceed;
        let kind = e.event_type();
        if !matches!(
            kind,
            T::ButtonPress
                | T::ButtonRelease
                | T::MotionNotify
                | T::TouchBegin
                | T::TouchUpdate
                | T::TouchEnd
                | T::TouchCancel
                | T::TouchpadPinch
                | T::TouchpadSwipe
        ) {
            return GO;
        }
        // Nothing here is for the phone while a real mouse is attached to it.
        if self.game.is_on() {
            return GO;
        }
        if kind == T::TouchpadSwipe {
            return self.on_swipe(e);
        }
        let Some(control) = self.control() else { return GO };
        // A cancelled touch may come without a position.
        let (inside, near) = match self.at(e) {
            Some(v) => v,
            None if kind == T::TouchCancel => (None, (0.5, 0.5)),
            None => return GO,
        };
        if kind == T::ButtonPress && inside.is_some() && self.game.click() {
            return glib::Propagation::Stop;
        }
        control.set_mouse_meta(keys::meta_state(e.modifier_state().bits()));
        let mut out = |o: Out| deliver(&control, o);
        let options = self.options.borrow();
        let mut p = self.pointers.borrow_mut();
        match kind {
            T::ButtonPress | T::ButtonRelease => {
                let bit = e.downcast_ref::<gdk::ButtonEvent>().and_then(|b| keys::mouse_button(b.button()));
                let Some(bit) = bit else { return GO };
                if bit == button::SECONDARY {
                    let shift = e.modifier_state().contains(gdk::ModifierType::SHIFT_MASK);
                    if self.long_press(&control, kind == T::ButtonPress, inside.filter(|_| shift)) {
                        drop((p, options));
                        self.focus();
                        return glib::Propagation::Stop;
                    }
                }
                if kind == T::ButtonRelease {
                    p.release(bit, near, &mut out);
                    drop((p, options));
                    self.click_ends(bit, e);
                    return GO;
                }
                self.kinetic.set(None);
                // A true mouse has a Ctrl key, and apps know themselves what Ctrl+click means.
                let real = options.ctrl_click_middle && control.is_true_mouse();
                let ctrl = e.modifier_state().contains(gdk::ModifierType::CONTROL_MASK) && !real;
                let shift = e.modifier_state().contains(gdk::ModifierType::SHIFT_MASK);
                let plain = bit == button::PRIMARY && inside.is_some() && !ctrl;
                let second = self.click_begins(plain, e);
                let front = self.front.borrow().clone().filter(|_| plain && !shift);
                let shows = front.as_ref().and_then(|(shows, _)| shows());
                let asleep = shows.is_some_and(PhoneFront::is_asleep);
                if !asleep && !(second && shows == Some(PhoneFront::Home)) {
                    p.press(bit, inside, ctrl, &options, &mut out);
                }
                // `grab_focus` and `woke` run handlers that use the same cells.
                drop((p, options));
                if let Some((_, woke)) = front.filter(|_| asleep) {
                    control.tap_key(keycode::WAKEUP, 0);
                    woke();
                }
                self.focus();
                if inside.is_some() {
                    return glib::Propagation::Stop;
                }
            }
            T::MotionNotify => {
                self.hover.set(inside);
                if inside.is_none() {
                    control.mouse_leave();
                }
                p.motion(near, inside.is_some(), &options, &mut out);
            }
            T::TouchBegin | T::TouchUpdate | T::TouchEnd | T::TouchCancel => {
                let seq = e.event_sequence();
                let ptr: *mut gdk::ffi::GdkEventSequence = seq.to_glib_none().0;
                let action = match kind {
                    T::TouchBegin => TouchAction::Down,
                    T::TouchUpdate => TouchAction::Move,
                    _ => TouchAction::Up,
                };
                p.touch(action, ptr as usize, inside, near, &mut out);
                if kind == T::TouchBegin {
                    self.kinetic.set(None);
                    drop((p, options));
                    self.focus();
                }
                return glib::Propagation::Stop;
            }
            T::TouchpadPinch => {
                let Some(t) = e.downcast_ref::<gdk::TouchpadEvent>() else { return GO };
                let phase = t.gesture_phase();
                let scale = match phase {
                    gdk::TouchpadGesturePhase::Begin => Some(1.0),
                    gdk::TouchpadGesturePhase::Update => Some(t.pinch_scale()),
                    _ => None,
                };
                if phase == gdk::TouchpadGesturePhase::Begin && inside.is_none() {
                    return GO;
                }
                let aspect = control.video_size().map_or(1.0, |s| f64::from(s.width) / f64::from(s.height.max(1)));
                p.pinch(near, scale, aspect, &mut out);
                return glib::Propagation::Stop;
            }
            _ => {}
        }
        GO
    }

    /// `plain`: the left button on the picture, not a pinch. True for the second of two quick taps.
    fn click_begins(&self, plain: bool, e: &gdk::Event) -> bool {
        let mut d = self.double_click.borrow_mut();
        let Some((x, y)) = self.point(e).filter(|_| plain) else {
            d.reset();
            return false;
        };
        d.press(e.time(), x, y)
    }

    fn click_ends(&self, bit: u32, e: &gdk::Event) {
        let Some((x, y)) = self.point(e).filter(|_| bit == button::PRIMARY) else { return };
        let hook = self.on_double_click.borrow().clone();
        let ends = self.double_click.borrow_mut().release(e.time(), x, y);
        if let Some(f) = hook.filter(|_| ends) {
            f();
        }
    }

    fn focus(&self) {
        if let Some(s) = self.widget.upgrade().filter(|s| !s.has_focus()) {
            s.grab_focus();
        }
    }

    /// Shift + right click is a long press, for apps that know no other way to their menu. `true`: it is
    /// (or was) one, and the button is not for anything else.
    fn long_press(&self, c: &MirrorControl, down: bool, at: Option<At>) -> bool {
        let finger = |action, at, pressure| deliver(c, Out::Touch { action, id: PointerId::GENERIC_FINGER, at, pressure });
        if !down {
            // Let go early: the finger stays until the time is over.
            return self.long_press.take().is_some_and(|(at, waiting)| {
                if waiting {
                    self.long_press.set(Some((at, false)));
                } else {
                    finger(TouchAction::Up, at, 0.0);
                }
                true
            });
        }
        let Some(at) = at.filter(|_| self.long_press.get().is_none()) else { return self.long_press.get().is_some() };
        finger(TouchAction::Down, at, 1.0);
        self.long_press.set(Some((at, true)));
        let (weak, round) = (self.me.clone(), self.round.get());
        glib::timeout_add_local_once(LONG_PRESS, move || {
            let Some(i) = weak.upgrade().filter(|i| i.round.get() == round) else { return };
            match (i.long_press.take(), i.control()) {
                (Some((at, false)), Some(c)) => {
                    deliver(&c, Out::Touch { action: TouchAction::Up, id: PointerId::GENERIC_FINGER, at, pressure: 0.0 });
                }
                // Still held: the finger follows the button.
                (Some((at, true)), _) => i.long_press.set(Some((at, false))),
                _ => {}
            }
        });
        true
    }

    // ---- Swipes ----------------------------------------------------------------------------------

    fn on_swipe(&self, e: &gdk::Event) -> glib::Propagation {
        let next = self.swipe.borrow_mut().event(e);
        let wanted = self.options.borrow().swipes && self.hover.get().is_some();
        let (Some(Swiped::Go { to, .. }), Some(c)) = (next.filter(|_| wanted), self.control()) else {
            return glib::Propagation::Proceed;
        };
        touchpad::note_swipe();
        if self.widget.upgrade().is_none_or(|w| touchpad::owner_for(&w) == Owner::Desktop) {
            return glib::Propagation::Proceed;
        }
        deliver(&c, match to {
            Direction::Up => Out::Tap(keycode::APP_SWITCH),
            Direction::Down => Out::Tap(keycode::HOME),
            Direction::Left | Direction::Right => Out::BackOrWake,
        });
        glib::Propagation::Stop
    }

    // ---- Scrolling -------------------------------------------------------------------------------

    fn scroll_begins(&self) {
        self.steps.set(Steps::default());
        let mut edge = EdgeSwipe::default();
        let at = self.hover.get().filter(|_| self.options.borrow().edge_back);
        edge.begin(at.map(|at| {
            let p = (self.place)();
            // The edge of the picture as it is seen, however it is turned.
            let along = match p.turn {
                90 => 1.0 - at.1,
                180 => 1.0 - at.0,
                270 => at.1,
                _ => at.0,
            };
            along * p.width
        }));
        self.edge.set(edge);
    }

    fn scroll_fingers(&self, dx: f64, dy: f64) -> glib::Propagation {
        let mut edge = self.edge.get();
        let step = edge.moved(dx, dy);
        self.edge.set(edge);
        match (step, self.control()) {
            (EdgeStep::Scroll(dx, dy), _) => return self.scroll_pixels(dx, dy),
            (EdgeStep::Back, Some(c)) => deliver(&c, Out::BackOrWake),
            _ => {}
        }
        glib::Propagation::Stop
    }

    fn scroll_ends(&self) {
        let mut edge = self.edge.get();
        let (rest, coast) = edge.end();
        self.edge.set(edge);
        self.coasting.set(coast);
        if let Some((dx, dy)) = rest {
            let _ = self.scroll_pixels(dx, dy);
        }
    }

    /// Not after Back from the edge.
    fn may_coast(&self) -> bool {
        self.coasting.get()
    }

    /// Notches in GTK's sense: positive is down and right.
    fn scroll(&self, dx: f64, dy: f64) -> glib::Propagation {
        let (Some(at), Some(c)) = (self.hover.get(), self.control()) else { return glib::Propagation::Proceed };
        let held = self.pointers.borrow().held;
        let (dx, dy) = (self.place)().unturned_delta(dx, dy);
        // Android: positive is up and right.
        deliver(&c, Out::Scroll { at, h: dx, v: -dy, held });
        glib::Propagation::Stop
    }

    fn scroll_pixels(&self, dx: f64, dy: f64) -> glib::Propagation {
        let p = (self.place)();
        let side = p.width.min(p.height);
        let side_dp = self.side_dp().unwrap_or(PHONE_DP);
        let (h, v) = (notches(dx, side, side_dp), notches(dy, side, side_dp));
        let mut steps = self.steps.get();
        let step = steps.take(h, v, self.notch_px(side_dp));
        self.steps.set(steps);
        match step {
            Some((h, v)) => self.scroll(h, v),
            None => glib::Propagation::Stop,
        }
    }

    /// Pixels of the phone one notch scrolls.
    fn notch_px(&self, side_dp: f64) -> f64 {
        let size = self.control().and_then(|c| c.video_size());
        size.map_or(0.0, |s| f64::from(s.width.min(s.height)) / side_dp.max(1.0) * DP_PER_NOTCH)
    }

    /// The shorter side of a virtual display in dp; the phone's own density is not known here.
    fn side_dp(&self) -> Option<f64> {
        let session = self.session.upgrade()?;
        let VideoSource::NewDisplay(d) = session.options()?.source else { return None };
        let size = session.control()?.video_size()?;
        let dpi = f64::from(d.dpi.unwrap_or(160).max(1));
        Some(f64::from(size.width.min(size.height)) * 160.0 / dpi)
    }

    /// The fingers left the touchpad at this speed (view pixels per second).
    fn coast(&self, vx: f64, vy: f64) {
        self.kinetic.set(Kinetic::new(vx, vy));
        let Some(surface) = self.widget.upgrade() else { return };
        if self.kinetic.get().is_none() || self.ticking.replace(true) {
            return;
        }
        let weak = self.me.clone();
        let last = Cell::new(None::<i64>);
        surface.add_tick_callback(move |_, clock| {
            let Some(i) = weak.upgrade() else { return glib::ControlFlow::Break };
            let now = clock.frame_time();
            let dt = last.replace(Some(now)).map_or(0.0, |t| (now - t) as f64 / 1e6);
            let mut k = i.kinetic.get();
            match k.as_mut().and_then(|k| k.step(dt)) {
                Some((dx, dy)) if i.hover.get().is_some() => {
                    i.kinetic.set(k);
                    if dt > 0.0 {
                        let _ = i.scroll_pixels(dx, dy);
                    }
                    glib::ControlFlow::Continue
                }
                _ => {
                    i.kinetic.set(None);
                    i.ticking.set(false);
                    glib::ControlFlow::Break
                }
            }
        });
    }

    // ---- Keyboard --------------------------------------------------------------------------------

    fn on_key(&self, event: Option<&gdk::Event>, key: gdk::Key, hardware: u32, mods: gdk::ModifierType) -> bool {
        let filter = self.options.borrow().key_filter.clone();
        if filter.is_some_and(|f| f(key, mods)) {
            return true;
        }
        if self.control().is_none() || !self.typing.get() {
            return false;
        }
        if game::is_shortcut(key, hardware, mods) {
            self.game.toggle();
            return true;
        }
        let p = Press { keyval: key.into_glib_u32(), hardware, modifiers: mods.bits(), unicode: key.to_unicode() };
        if let Some(e) = event.and_then(|e| e.downcast_ref::<gdk::KeyEvent>()) {
            self.group.set(e.layout());
        }
        let shortcut = p.modifiers & (CONTROL | ALT | SUPER) != 0;
        let text_mode = self.keys.borrow().mode == KeyboardMode::Text;
        if !text_mode {
            let fix = self.keys.borrow_mut().align(keys::hid_usage_of(p.keyval, hardware), p.modifiers);
            fix.into_iter().for_each(|o| self.send(Some(o)));
        }
        // A modifier in the middle of a compose sequence is still itself.
        let compose = !text_mode
            && (key == gdk::Key::Multi_key || self.composing.get())
            && !event.and_then(|e| e.downcast_ref::<gdk::KeyEvent>()).is_some_and(|e| e.is_modifier() && key != gdk::Key::Multi_key);
        let method: &gtk::IMContext = if compose { self.compose.upcast_ref() } else { self.im.upcast_ref() };
        let im = match event.filter(|_| compose || (text_mode && !shortcut)) {
            Some(e) => {
                *self.committed.borrow_mut() = Some(Zeroizing::default());
                let taken = method.filter_keypress(e);
                let t = self.committed.take().unwrap_or_default();
                match (taken, t.is_empty()) {
                    (_, false) => Im::Text(t),
                    (true, true) => Im::Composing,
                    (false, true) => Im::Passed,
                }
            }
            None => Im::Passed,
        };
        if compose {
            self.composing.set(im == Im::Composing);
        }
        let out = self.keys.borrow_mut().press(p, im);
        self.send(out);
        true
    }

    fn on_key_up(&self, key: gdk::Key, hardware: u32, mods: gdk::ModifierType) {
        let out = {
            let mut k = self.keys.borrow_mut();
            if k.mode == KeyboardMode::Hardware {
                let usage = keys::hid_usage_of(key.into_glib_u32(), hardware);
                let mut out: Vec<KeyOut> = k.lift(usage, hardware, mods.bits()).into_iter().collect();
                out.extend(k.align(usage, mods.bits()));
                out
            } else {
                k.release(hardware, mods.bits()).into_iter().collect()
            }
        };
        out.into_iter().for_each(|o| self.send(Some(o)));
    }

    /// What this computer's keys print, for a comparison with the phone.
    pub fn layout(&self) -> Option<super::layout::Layout> {
        super::layout::here(&self.widget.upgrade()?.display(), self.group.get())
    }

    // ---- Caps Lock and Num Lock ------------------------------------------------------------------

    fn check_locks_soon(&self) {
        if let Some(id) = self.locks_timer.take() {
            id.remove();
        }
        if !self.attached.get() {
            return;
        }
        let weak = self.me.clone();
        let id = glib::timeout_add_local_once(LOCKS_SETTLE, move || {
            if let Some(i) = weak.upgrade() {
                i.locks_timer.take();
                i.check_locks();
            }
        });
        *self.locks_timer.borrow_mut() = Some(id);
    }

    /// The desktop's keyboard, watched from the first question on.
    fn lock_state(&self) -> Option<Lights> {
        let device = self.widget.upgrade()?.display().default_seat()?.keyboard()?;
        let known = self.keyboard.borrow().as_ref().is_some_and(|(d, _)| *d == device);
        if !known {
            self.forget_keyboard();
            let (a, b) = (self.me.clone(), self.me.clone());
            let soon = |w: &Weak<Input>| {
                if let Some(i) = w.upgrade() {
                    i.check_locks_soon();
                }
            };
            let ids = [
                device.connect_caps_lock_state_notify(move |_| soon(&a)),
                device.connect_num_lock_state_notify(move |_| soon(&b)),
            ];
            *self.keyboard.borrow_mut() = Some((device.clone(), ids));
        }
        Some(Lights { caps: device.is_caps_locked(), num: device.is_num_locked() })
    }

    fn forget_keyboard(&self) {
        if let Some((d, ids)) = self.keyboard.take() {
            ids.into_iter().for_each(|id| d.disconnect(id));
        }
    }

    fn check_locks(&self) {
        // Only while keys go there: another window's Caps Lock is compared when this one is back.
        let focused = self.widget.upgrade().is_some_and(|w| {
            w.has_focus() && w.root().and_downcast::<gtk::Window>().is_none_or(|w| w.is_active())
        });
        let Some(here) = self.lock_state().filter(|_| focused && self.attached.get() && self.typing.get()) else { return };
        self.match_locks(here);
    }

    fn match_locks(&self, here: Lights) {
        let Some(c) = self.control() else { return };
        for usage in self.locks.borrow_mut().taps(here) {
            c.hid_key(usage, true);
            c.hid_key(usage, false);
        }
    }

    fn send(&self, out: Option<KeyOut>) {
        let Some(o) = out else { return };
        if !self.busy.get() {
            return self.deliver_key(o);
        }
        let mut q = self.queue.borrow_mut();
        // Text typed during a pause leaves in one piece.
        match (q.back_mut(), o) {
            (Some(KeyOut::Paste(a)), KeyOut::Paste(b) | KeyOut::Type(b)) => a.push_str(&b),
            (_, o) => q.push_back(o),
        }
    }

    fn deliver_key(&self, o: KeyOut) {
        let Some(c) = self.control() else { return };
        match o {
            KeyOut::Key { down, keycode, repeat, meta } => {
                c.key(if down { KeyAction::Down } else { KeyAction::Up }, keycode, repeat, meta);
            }
            KeyOut::Hid { usage, down } => {
                if c.hid_key(usage, down) && down {
                    self.locks.borrow_mut().sent(usage);
                }
            }
            KeyOut::Type(t) => {
                c.type_text(&t);
            }
            KeyOut::Paste(t) => {
                self.put(&c, t, true);
                self.pause();
            }
            KeyOut::DesktopPaste { then } => self.desktop_paste(false, then),
        }
    }

    fn put(&self, c: &MirrorControl, t: Zeroizing<String>, paste: bool) {
        if let Some(s) = self.session.upgrade() {
            s.host().sent_to_phone(&t);
        }
        c.set_clipboard(t, paste);
    }

    fn pause(&self) {
        self.busy.set(true);
        let (weak, round) = (self.me.clone(), self.round.get());
        glib::timeout_add_local_once(PASTE_PAUSE, move || {
            if let Some(i) = weak.upgrade().filter(|i| i.round.get() == round) {
                i.go_on();
            }
        });
    }

    fn go_on(&self) {
        self.busy.set(false);
        while !self.busy.get() {
            let next = self.queue.borrow_mut().pop_front();
            match next {
                Some(o) => self.deliver_key(o),
                None => break,
            }
        }
    }

    /// Pastes the desktop's clipboard into the phone, whatever Auto-Sync says (for a menu or button).
    pub fn paste(&self) {
        self.send_paste(true);
    }

    fn send_paste(&self, asked: bool) {
        if self.control().is_some() && !self.busy.get() {
            self.desktop_paste(asked, Vec::new());
        }
    }

    /// Files dropped on the widget go to the app under the pointer. The Mirror page takes its drops itself.
    pub fn take_drops(&self) {
        let Some(widget) = self.widget.upgrade() else { return };
        let target = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        let me = self.me.clone();
        target.connect_accept(move |t, drop| {
            drop.formats().contain_mime_type("text/uri-list") || t.formats().is_some_and(|f| f.match_(&drop.formats()))
        });
        target.connect_drop(move |_, value, x, y| {
            let Some((i, list)) = me.upgrade().zip(value.get::<gdk::FileList>().ok()) else { return false };
            let Some(session) = i.session.upgrade().filter(|s| s.control().is_some()) else { return false };
            let files = list.files().iter().filter_map(|f| f.path()).collect();
            session.host().hand_over(Handed::Files(files), &session, (i.place)().fraction(x, y));
            true
        });
        widget.add_controller(target);
    }

    /// Types `text` on the phone, by way of its clipboard when a keyboard couldn't.
    pub fn insert_text(&self, t: &str) {
        let out = text(Zeroizing::new(t.to_owned()));
        self.send(out);
    }

    /// Reads the clipboard, sends it, then presses `then`, or Paste when that is empty.
    fn desktop_paste(&self, asked: bool, then: Vec<KeyOut>) {
        let (Some(surface), Some(session)) = (self.widget.upgrade(), self.session.upgrade()) else { return };
        let clipboard = surface.clipboard();
        let formats = clipboard.formats();
        let choice = paste_choice(
            session.host().clipboard(),
            asked,
            formats.contain_mime_type(CONCEALED_TYPE),
            formats.contains_type(glib::Type::STRING) || formats.mime_types().iter().any(|m| m.starts_with("text/plain")),
            formats.contains_type(gdk::FileList::static_type()) || formats.contain_mime_type("text/uri-list"),
            formats.contains_type(gdk::Texture::static_type()) || formats.mime_types().iter().any(|m| m.starts_with("image/")),
        );
        match choice {
            PasteChoice::PhoneOwn => self.finish_paste(None, then),
            PasteChoice::Refuse => {
                session.host().notice("Not pasted: the clipboard holds a password. Type it on the phone.");
                self.finish_quietly(then);
            }
            PasteChoice::HandOver | PasteChoice::Send => {
                self.busy.set(true);
                let (weak, round) = (self.me.clone(), self.round.get());
                glib::spawn_future_local(async move {
                    let read = std::pin::pin!(copied(&clipboard, choice));
                    let limit = std::pin::pin!(glib::timeout_future(if choice == PasteChoice::HandOver { PICTURE_WAIT } else { CLIPBOARD_WAIT }));
                    let got = match futures_util::future::select(read, limit).await {
                        futures_util::future::Either::Left((c, _)) => c,
                        _ => None,
                    };
                    // Focus went elsewhere meanwhile: this paste is off.
                    let Some(i) = weak.upgrade().filter(|i| i.round.get() == round) else { return };
                    i.busy.set(false);
                    match got {
                        Some(Copied::HandOver(what)) => {
                            session.host().hand_over(what, &session, None);
                            i.finish_quietly(then);
                        }
                        Some(Copied::Text(t)) if (1..=CLIPBOARD_MAX_BYTES).contains(&t.len()) => i.finish_paste(Some(t), then),
                        Some(Copied::Text(t)) if !t.is_empty() => {
                            session.host().notice("Not pasted: the text is too long for the phone's clipboard.");
                            i.finish_quietly(then);
                        }
                        _ => {
                            session.host().notice("The clipboard could not be read.");
                            i.finish_quietly(then);
                        }
                    }
                });
            }
        }
    }

    fn finish_paste(&self, t: Option<Zeroizing<String>>, then: Vec<KeyOut>) {
        let Some(c) = self.control() else { return };
        let with_keys = !then.is_empty();
        match t {
            Some(t) => self.put(&c, t, !with_keys),
            None if !with_keys => {
                c.tap_key(keycode::PASTE, 0);
            }
            None => {}
        }
        for o in then {
            self.deliver_key(o);
        }
        self.pause();
    }

    /// Nothing is pasted; a hardware key must not stay marked as down.
    fn finish_quietly(&self, then: Vec<KeyOut>) {
        for o in then {
            if let KeyOut::Hid { usage, .. } = o {
                self.keys.borrow_mut().down.retain(|_, h| !matches!(h, Held::Hid(u) if *u == usage));
            }
        }
        self.go_on();
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        if let Some(id) = self.locks_timer.take() {
            id.remove();
        }
        self.forget_keyboard();
        self.compose.set_client_widget(None::<&gtk::Widget>);
        if let Some(s) = self.session.upgrade() {
            s.disconnect_changed(self.session_handler.get());
            if let Some(c) = s.control() {
                c.release_all();
            }
        }
        self.im.set_client_widget(None::<&gtk::Widget>);
    }
}

trait KeyvalBits {
    fn into_glib_u32(self) -> u32;
}

impl KeyvalBits for gdk::Key {
    fn into_glib_u32(self) -> u32 {
        glib::translate::IntoGlib::into_glib(self)
    }
}

#[cfg(test)]
#[path = "app_keys.rs"]
mod app_keys;

#[cfg(test)]
mod tests {
    use super::*;

    fn run(f: impl FnOnce(&mut dyn FnMut(Out))) -> Vec<Out> {
        let mut v = Vec::new();
        f(&mut |o| v.push(o));
        v
    }

    #[test]
    fn a_drag_goes_on_along_the_edge_and_ends() {
        let (o, mut p) = (InputOptions::phone(), Pointers::default());
        let v = run(|mut out| {
            p.press(button::PRIMARY, Some((0.5, 0.5)), false, &o, &mut out);
            p.motion((1.0, 0.7), false, &o, &mut out);
            p.release(button::PRIMARY, (1.0, 0.7), &mut out);
            // Beside the picture nothing is pressed, hovered or released.
            p.press(button::PRIMARY, None, false, &o, &mut out);
            p.motion((0.0, 0.1), false, &o, &mut out);
            p.release(button::PRIMARY, (0.0, 0.1), &mut out);
            p.motion((0.2, 0.1), true, &o, &mut out);
        });
        assert_eq!(
            v,
            [
                Out::Button { down: true, at: (0.5, 0.5), button: 1, held: 1 },
                Out::Move { at: (1.0, 0.7), held: 1 },
                Out::Button { down: false, at: (1.0, 0.7), button: 1, held: 0 },
                Out::Move { at: (0.2, 0.1), held: 0 },
            ]
        );
    }

    #[test]
    fn right_click_follows_the_caller() {
        let at = Some((0.1, 0.2));
        let press = |o: &InputOptions, bit| {
            let mut p = Pointers::default();
            run(|mut out| {
                p.press(bit, at, false, o, &mut out);
                p.release(bit, (0.1, 0.2), &mut out);
            })
        };
        let mirror = InputOptions::phone();
        assert_eq!(press(&mirror, button::SECONDARY), [Out::BackOrWake]);
        assert_eq!(press(&mirror, button::TERTIARY), [Out::Tap(keycode::HOME)]);
        assert_eq!(press(&mirror, button::BACK), [Out::BackOrWake]);
        assert_eq!(press(&mirror, button::FORWARD), [Out::Tap(keycode::APP_SWITCH)]);
        let pc = InputOptions::desktop(PcModeRightClick::ContextMenu);
        assert_eq!(press(&pc, button::BACK), [Out::BackOrWake]);
        assert_eq!(press(&pc, button::FORWARD), [Out::Tap(keycode::FORWARD)]);
        for bit in [button::SECONDARY, button::TERTIARY] {
            assert_eq!(
                press(&pc, bit),
                [
                    Out::Button { down: true, at: (0.1, 0.2), button: bit, held: bit },
                    Out::Button { down: false, at: (0.1, 0.2), button: bit, held: 0 },
                ]
            );
        }
        assert_eq!(press(&InputOptions::desktop(PcModeRightClick::Back), button::SECONDARY), [Out::BackOrWake]);
    }

    #[test]
    fn ctrl_drag_is_a_pinch_until_the_button_goes_up() {
        let (o, mut p) = (InputOptions::phone(), Pointers::default());
        let v = run(|mut out| {
            p.press(button::PRIMARY, Some((0.25, 0.5)), true, &o, &mut out);
            p.motion((0.125, 0.5), true, &o, &mut out);
            p.release(button::PRIMARY, (0.125, 0.5), &mut out);
        });
        let at = |n: usize| match v[n] {
            Out::Touch { action, id, at, .. } => (action, id, at),
            _ => panic!("not a finger"),
        };
        assert_eq!(v.len(), 6);
        assert_eq!(at(0), (TouchAction::Down, PointerId::GENERIC_FINGER, (0.25, 0.5)));
        assert_eq!(at(1), (TouchAction::Down, PointerId::VIRTUAL_FINGER, (0.75, 0.5)));
        assert_eq!(at(3), (TouchAction::Move, PointerId::VIRTUAL_FINGER, (0.875, 0.5)));
        assert_eq!(at(5), (TouchAction::Up, PointerId::VIRTUAL_FINGER, (0.875, 0.5)));
        // On a desktop Ctrl + click stays a click.
        let pc = InputOptions::desktop(PcModeRightClick::ContextMenu);
        let v = run(|mut out| p.press(button::PRIMARY, Some((0.1, 0.1)), true, &pc, &mut out));
        assert!(matches!(v[..], [Out::Button { down: true, .. }]));
    }

    #[test]
    fn fingers_keep_their_numbers() {
        let mut p = Pointers::default();
        let v = run(|mut out| {
            p.touch(TouchAction::Down, 100, Some((0.1, 0.1)), (0.1, 0.1), &mut out);
            p.touch(TouchAction::Down, 200, Some((0.9, 0.9)), (0.9, 0.9), &mut out);
            p.touch(TouchAction::Up, 100, None, (0.0, 0.1), &mut out);
            p.touch(TouchAction::Move, 200, None, (0.8, 1.0), &mut out);
            p.touch(TouchAction::Down, 300, Some((0.2, 0.2)), (0.2, 0.2), &mut out);
            // Never seen going down.
            p.touch(TouchAction::Move, 400, Some((0.3, 0.3)), (0.3, 0.3), &mut out);
        });
        let ids: Vec<_> = v.iter().map(|o| if let Out::Touch { action, id, .. } = o { (*action, id.0) } else { panic!() }).collect();
        use TouchAction::{Down, Move, Up};
        assert_eq!(ids, [(Down, 0), (Down, 1), (Up, 0), (Move, 1), (Down, 0)]);
    }

    #[test]
    fn a_touchpad_pinch_moves_two_fingers_apart() {
        let mut p = Pointers::default();
        let v = run(|mut out| {
            p.pinch((0.5, 0.5), Some(1.0), 0.45, &mut out);
            p.pinch((0.5, 0.5), Some(2.0), 0.45, &mut out);
            p.pinch((0.5, 0.5), None, 0.45, &mut out);
            p.pinch((0.5, 0.5), None, 0.45, &mut out);
        });
        let x: Vec<f64> = v.iter().map(|o| if let Out::Touch { at, .. } = o { at.0 } else { panic!() }).collect();
        assert_eq!(x.len(), 6);
        assert!((x[3] - x[2]) > 1.9 * (x[1] - x[0]) && (x[1] - x[0] - 0.24).abs() < 1e-9);
        assert_eq!(x[4..], x[2..4], "lifted where they were");
    }

    #[test]
    fn touchpad_scrolling_follows_the_fingers_and_comes_to_rest() {
        // A phone 400 dp wide drawn 400 pixels wide: 64 pixels are one notch, and twice as large half.
        assert!((notches(64.0, 400.0, 400.0) - 1.0).abs() < 1e-9);
        assert!((notches(64.0, 800.0, 400.0) - 0.5).abs() < 1e-9);
        assert!(Kinetic::new(3.0, 4.0).is_none() && Kinetic::new(f64::NAN, 900.0).is_none());
        let mut k = Kinetic::new(0.0, 1000.0).expect("moving");
        let (mut way, mut steps) = (0.0, 0);
        while let Some((_, dy)) = k.step(1.0 / 60.0) {
            way += dy;
            steps += 1;
        }
        // v / friction, less the slow end.
        assert!((way - (1000.0 - Kinetic::SLOWEST) / 4.0).abs() < 2.0, "{way}");
        assert!((50..80).contains(&steps), "{steps}");
    }

    // hardware keycodes are evdev + 8
    fn press(keyval: u32, hardware: u32, modifiers: u32, c: Option<char>) -> Press {
        Press { keyval, hardware, modifiers, unicode: c }
    }

    fn typed(s: &str) -> Im {
        Im::Text(Zeroizing::new(s.into()))
    }

    #[test]
    fn letters_are_keys_and_release_what_was_pressed() {
        let mut k = Keys::default();
        // The simple input method confirms "a": still a key, so games see it held.
        let a = press(0x61, 38, 0, Some('a'));
        assert!(matches!(k.press(a, typed("a")), Some(KeyOut::Key { down: true, keycode: 29, repeat: 0, .. })));
        assert!(matches!(k.press(a, typed("a")), Some(KeyOut::Key { repeat: 1, .. })));
        // Shift went down in between.
        assert!(matches!(k.release(38, SHIFT), Some(KeyOut::Key { down: false, keycode: 29, .. })));
        assert_eq!(k.release(38, 0), None);
    }

    #[test]
    fn dead_keys_and_input_methods_send_text() {
        let mut k = Keys::default();
        // Dead acute, then e: one é, and no stray releases.
        assert_eq!(k.press(press(0xfe51, 34, 0, None), Im::Composing), None);
        assert_eq!(k.release(34, 0), None);
        assert_eq!(k.press(press(0x65, 26, 0, Some('e')), typed("é")), Some(KeyOut::Type(Zeroizing::new("é".into()))));
        assert_eq!(k.release(26, 0), None);
        // A Chinese input method; emoji and Cyrillic: only the clipboard carries them.
        assert_eq!(k.press(press(0x20, 65, 0, Some(' ')), typed("你好")), Some(KeyOut::Paste(Zeroizing::new("你好".into()))));
        let ya = press(0x6d1, 52, 0, Some('я'));
        assert_eq!(k.press(ya, Im::Passed), Some(KeyOut::Paste(Zeroizing::new("я".into()))));
        // Ctrl with a Cyrillic layout goes by position: Ctrl+Z.
        assert!(matches!(k.press(press(0x6d1, 52, CONTROL, Some('я')), Im::Passed), Some(KeyOut::Key { keycode: 54, .. })));
    }

    #[test]
    fn hardware_mode_sends_positions_without_repeats() {
        let mut k = Keys { mode: KeyboardMode::Hardware, ..Keys::default() };
        let w = press(0x77, 25, 0, Some('w'));
        assert_eq!(k.press(w, Im::Passed), Some(KeyOut::Hid { usage: 0x1a, down: true }));
        assert_eq!(k.press(w, Im::Passed), None, "the phone repeats by itself");
        assert_eq!(k.release(25, 0), Some(KeyOut::Hid { usage: 0x1a, down: false }));
        // Ctrl+V keeps the real key, after the clipboard.
        let v = press(0x76, 55, CONTROL, Some('v'));
        assert_eq!(k.press(v, Im::Passed), Some(KeyOut::DesktopPaste { then: vec![KeyOut::Hid { usage: 0x19, down: true }] }));
    }

    fn hid(usage: u8, down: bool) -> KeyOut {
        KeyOut::Hid { usage, down }
    }

    #[test]
    fn hardware_mode_sends_keys_without_a_place_by_meaning() {
        let mut k = Keys { mode: KeyboardMode::Hardware, ..Keys::default() };
        // XF86AudioPlay, held.
        let play = press(0x1008_ff14, 172, 0, None);
        assert!(matches!(k.press(play, Im::Passed), Some(KeyOut::Key { down: true, keycode: 85, repeat: 0, .. })));
        assert!(matches!(k.press(play, Im::Passed), Some(KeyOut::Key { repeat: 1, .. })));
        assert!(matches!(k.release(172, 0), Some(KeyOut::Key { down: false, keycode: 85, .. })));
        // The power key stays here; Caps Lock that switches the desktop's layout too.
        assert_eq!(k.press(press(0x1008_ff2a, 124, 0, None), Im::Passed), None);
        assert_eq!(k.press(press(0xfe08, 66, 0, None), Im::Passed), None);
        // Caps Lock as Ctrl: Ctrl, also on the way up.
        assert_eq!(k.press(press(0xffe3, 66, 0, None), Im::Passed), Some(hid(0xe0, true)));
        assert_eq!(k.release(66, CONTROL), Some(hid(0xe0, false)));
        // A compose sequence gives text, the keys in it nothing.
        assert_eq!(k.press(press(0xff20, 135, 0, None), Im::Composing), None);
        assert_eq!(k.press(press(0x65, 26, 0, Some('e')), typed("é")), Some(KeyOut::Type(Zeroizing::new("é".into()))));
        assert!(k.release(135, 0).is_none() && k.release(26, 0).is_none());
    }

    #[test]
    fn modifiers_follow_the_desktop() {
        let mut k = Keys { mode: KeyboardMode::Hardware, ..Keys::default() };
        // Ctrl went down in another window; Ctrl+C here is one on the phone too.
        assert_eq!(k.align(Some(0x06), CONTROL), [hid(0xe0, true)]);
        assert!(k.align(Some(0x06), CONTROL).is_empty(), "once");
        // Its release arrives here, on whichever side it was.
        assert_eq!(k.lift(Some(0xe4), 105, CONTROL), Some(hid(0xe0, false)));
        assert_eq!(k.lift(Some(0xe4), 105, CONTROL), None);
        // Shift is down here, and its release got lost: the next key without Shift ends it.
        k.press(press(0xffe2, 62, 0, None), Im::Passed);
        assert!(k.align(Some(0x04), SHIFT).is_empty());
        assert_eq!(k.align(Some(0x04), 0), [hid(0xe5, false)]);
        assert!(k.align(Some(0x04), 0).is_empty() && k.down.is_empty());
        // A modifier's own events carry the state before them.
        k.press(press(0xffe3, 37, 0, None), Im::Passed);
        assert!(k.align(Some(0xe0), 0).is_empty());
        k.press(press(0xffea, 108, 0, None), Im::Passed);
        assert!(k.align(Some(0x04), CONTROL | ALT).is_empty(), "the right Alt is one");
        k.clear();
        assert!(k.align(None, 0).is_empty());
        let mut k = Keys::default();
        assert!(k.align(Some(0x04), CONTROL).is_empty(), "text mode sends the state with each key");
    }

    #[test]
    fn paste_shortcuts() {
        let mut k = Keys::default();
        let v = |m| press(0x76, 55, m, Some('v'));
        assert_eq!(k.press(v(CONTROL), Im::Passed), Some(KeyOut::DesktopPaste { then: Vec::new() }));
        assert_eq!(k.release(55, CONTROL), None, "no V release without its press");
        assert!(matches!(k.press(v(CONTROL | SHIFT), Im::Passed), Some(KeyOut::DesktopPaste { then }) if then.len() == 2));
        assert_eq!(is_paste(&press(0xff63, 118, SHIFT, None)), Some(true));
        assert_eq!(is_paste(&v(CONTROL | ALT)), None);
        assert_eq!(is_paste(&v(0)), None);
        // Russian layout: the V key prints м.
        assert_eq!(is_paste(&press(0x6cd, 55, CONTROL, Some('м'))), Some(true));
    }

    #[test]
    fn the_clipboard_is_sent_only_when_allowed() {
        let on = ClipboardRules { autosync: true, linked: true };
        let off = ClipboardRules { autosync: false, linked: true };
        assert_eq!(paste_choice(on, false, false, true, false, false), PasteChoice::Send);
        assert_eq!(paste_choice(on, false, true, true, true, true), PasteChoice::Refuse);
        assert_eq!(paste_choice(on, false, false, false, false, false), PasteChoice::PhoneOwn);
        assert_eq!(paste_choice(off, false, false, true, false, true), PasteChoice::PhoneOwn);
        // Paste chosen from a menu says so explicitly, but a password stays here.
        assert_eq!(paste_choice(off, true, false, true, false, true), PasteChoice::Send);
        assert_eq!(paste_choice(off, true, true, true, false, false), PasteChoice::Refuse);
        // A file manager copies the names beside the files; a program's text may come with a picture of itself.
        assert_eq!(paste_choice(on, false, false, true, true, true), PasteChoice::HandOver);
        assert_eq!(paste_choice(on, false, false, false, false, true), PasteChoice::HandOver);
        assert_eq!(paste_choice(on, false, false, true, false, true), PasteChoice::Send);
        assert_eq!(paste_choice(off, false, false, false, true, true), PasteChoice::PhoneOwn);
        // The engine reports the phone's clipboard only while Conduit's own link can't.
        assert!(!on.engine_sync() && !off.engine_sync());
        assert!(ClipboardRules { autosync: true, linked: false }.engine_sync());
        assert!(!ClipboardRules { autosync: false, linked: false }.engine_sync());
    }

    #[test]
    fn debug_output_hides_text() {
        assert_eq!(format!("{:?}", KeyOut::Type(Zeroizing::new("hunter2".into()))), "KeyOut");
    }
}

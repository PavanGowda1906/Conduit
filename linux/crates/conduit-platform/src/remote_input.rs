//! Input injection, media keys, screen lock and screen capture for Remote PC (the phone
//! controls this computer). Every backend is reported honestly; nothing is assumed to work.
//!
//! Input backends, in the order [`open_injector`] tries them:
//!
//! 1. **Wayland virtual input** ([`WaylandVirtual`]): a tiny built-in Wayland client that speaks
//!    `zwlr_virtual_pointer_manager_v1` and `zwp_virtual_keyboard_manager_v1` (Hyprland, Sway,
//!    river, Wayfire, labwc...). No root, no daemon, no extra package. The keyboard carries its
//!    own US keymap plus up to [`UNICODE_SLOTS`] spare keys remapped on the fly, so any Unicode
//!    text can be typed regardless of the desktop layout.
//! 2. **uinput** ([`Uinput`]): a kernel virtual mouse + keyboard when `/dev/uinput` is writable by
//!    this user (a udev rule; Conduit never changes permissions). Text is limited to what the
//!    desktop's layout types for US key positions; no absolute pointer.
//! 3. **ydotool** ([`Ydotool`]): when `ydotool` and a running `ydotoold` are present. Slowest.
//!
//! Where none of these is there already, the desktop's own remote control ([`remote_desktop`]) does
//! it: GNOME and KDE, without a change to any system file. It comes last because it asks the user.
//!
//! The screen: `grim` where the compositor serves it ([`grim_served`]), else the desktop's own
//! screen sharing ([`screencast`]).
//!
//! Privacy: typed text and key codes are keystrokes. They are never logged or written anywhere;
//! errors name the backend and the failing step only. Text sent to ydotool goes over stdin,
//! never argv (argv is visible to other processes).

use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::caps::find_in_path;

pub mod remote_desktop;
pub mod screencast;

mod portal;
#[cfg(test)]
mod pretend;

pub use portal::PortalError;

/// Modifier bits (same values as the wire format).
pub mod mods {
    pub const CTRL: u8 = 1;
    pub const SHIFT: u8 = 2;
    pub const ALT: u8 = 4;
    pub const SUPER: u8 = 8;
}

/// Linux evdev key codes used here.
pub mod keys {
    pub const BACKSPACE: u16 = 14;
    pub const TAB: u16 = 15;
    pub const ENTER: u16 = 28;
    pub const LEFTCTRL: u16 = 29;
    pub const LEFTSHIFT: u16 = 42;
    pub const LEFTALT: u16 = 56;
    pub const SPACE: u16 = 57;
    pub const RIGHTCTRL: u16 = 97;
    pub const RIGHTALT: u16 = 100;
    pub const LEFTMETA: u16 = 125;
    pub const RIGHTMETA: u16 = 126;
    pub const RIGHTSHIFT: u16 = 54;
    pub const MUTE: u16 = 113;
    pub const VOLUMEDOWN: u16 = 114;
    pub const VOLUMEUP: u16 = 115;
    pub const NEXTSONG: u16 = 163;
    pub const PLAYPAUSE: u16 = 164;
    pub const PREVIOUSSONG: u16 = 165;
    pub const STOPCD: u16 = 166;
    pub const F13: u16 = 183;
    /// Highest key code a backend accepts from the phone (`KEY_MAX` is 0x2ff; this stays in the
    /// range every desktop keymap knows).
    pub const MAX_ACCEPTED: u16 = 255;
}

const BTN_LEFT: u16 = 0x110;
const BTN_RIGHT: u16 = 0x111;
const BTN_MIDDLE: u16 = 0x112;

/// Spare keys (`F13`..`F24`) the Wayland keyboard remaps to arbitrary Unicode characters.
pub const UNICODE_SLOTS: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

impl Button {
    fn code(self) -> u16 {
        match self {
            Self::Left => BTN_LEFT,
            Self::Right => BTN_RIGHT,
            Self::Middle => BTN_MIDDLE,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Up,
    Down,
    Tap,
}

/// One thing to inject. Coordinates and amounts are already scaled by the caller.
#[derive(Clone, PartialEq)]
pub enum InputAction {
    /// Relative motion in desktop pixels.
    Move { dx: f64, dy: f64 },
    /// Absolute position as fractions (0..=1) of the whole desktop layout.
    MoveTo { x: f64, y: f64 },
    Button { button: Button, press: Press },
    /// In wheel notches; positive `dy` scrolls down, positive `dx` right.
    Scroll { dx: f64, dy: f64 },
    /// `code` is a Linux evdev key code; `mods` ([`mods`]) are held around it.
    Key { code: u16, press: Press, mods: u8 },
    Text(String),
    /// Release everything that is held down. Only for the desktop's own remote control: whoever uses an
    /// [`Injector`] keeps the [`Held`] itself.
    LetGo,
}

impl std::fmt::Debug for InputAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Move { .. } => f.write_str("Move"),
            Self::MoveTo { .. } => f.write_str("MoveTo"),
            Self::Button { button, press } => write!(f, "Button({button:?}, {press:?})"),
            Self::Scroll { .. } => f.write_str("Scroll"),
            Self::Key { press, .. } => write!(f, "Key(<redacted>, {press:?})"),
            Self::Text(t) => write!(f, "Text(<{} bytes>)", t.len()),
            Self::LetGo => f.write_str("LetGo"),
        }
    }
}

/// What the open backend can do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InputCaps {
    pub pointer: bool,
    pub keyboard: bool,
    /// Any Unicode character, not only US key positions.
    pub unicode_text: bool,
    pub absolute: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum InjectError {
    #[error("{backend}: {step} failed: {source}")]
    Io { backend: &'static str, step: &'static str, source: io::Error },
    #[error("{0}")]
    Protocol(String),
    #[error("{0} is not supported by this input method")]
    Unsupported(&'static str),
}

/// A live input backend. Runs on one thread (the caller's injector thread).
pub trait Injector: Send {
    fn name(&self) -> &'static str;
    fn caps(&self) -> InputCaps;
    fn apply(&mut self, action: &InputAction) -> Result<(), InjectError>;
}

/// Something that stays down until it is let go. No `Debug`: it names keys.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pressed {
    Button(Button),
    Key(u16),
    /// A character by its X11 number.
    Symbol(i32),
}

/// What is held down on this computer for the phone. When control ends it has to come up again: the
/// phone can't say so any more.
#[derive(Default)]
pub struct Held(Vec<Pressed>);

impl Held {
    fn set(&mut self, what: Pressed, down: bool) {
        self.0.retain(|p| *p != what);
        if down {
            self.0.push(what);
        }
    }

    fn has(&self, what: Pressed) -> bool {
        self.0.contains(&what)
    }

    /// Everything, the last one first; from now on nothing counts as held.
    fn take(&mut self) -> Vec<Pressed> {
        let mut all = std::mem::take(&mut self.0);
        all.reverse();
        all
    }

    /// The modifiers among it ([`mods`]).
    fn mods(&self) -> u8 {
        self.0.iter().fold(0, |m, p| if let Pressed::Key(k) = p { m | mod_bit_of_key(*k) } else { m })
    }

    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Notes what `action` leaves down or lets go.
    pub fn note(&mut self, action: &InputAction) {
        let (what, press) = match action {
            InputAction::Button { button, press } => (Pressed::Button(*button), *press),
            InputAction::Key { code, press, .. } => (Pressed::Key(*code), *press),
            _ => return,
        };
        self.set(what, press == Press::Down);
    }

    /// Lets go of everything through `injector`.
    pub fn let_go(&mut self, injector: &mut dyn Injector) {
        for what in self.take() {
            let up = match what {
                Pressed::Button(button) => InputAction::Button { button, press: Press::Up },
                Pressed::Key(code) => InputAction::Key { code, press: Press::Up, mods: 0 },
                Pressed::Symbol(_) => continue,
            };
            let _ = injector.apply(&up);
        }
    }
}

/// Outcome of [`open_injector`], for the Settings row and the phone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InputReport {
    pub backend: Option<&'static str>,
    pub caps: InputCaps,
    /// One honest line: what is missing and how to fix it. Empty when everything works.
    pub detail: String,
}

/// Opens the first working input backend that asks nobody (see the module docs for the order).
pub fn open_injector() -> (Option<Box<dyn Injector>>, InputReport) {
    let mut notes: Vec<String> = Vec::new();
    if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()) {
        match WaylandVirtual::open() {
            Ok(w) => {
                let caps = w.caps();
                let detail = if caps.pointer && caps.keyboard {
                    String::new()
                } else if caps.pointer {
                    "This compositor offers no virtual keyboard, so typing does not work.".to_owned()
                } else {
                    "This compositor offers no virtual pointer, so the touchpad does not work.".to_owned()
                };
                if caps.pointer || caps.keyboard {
                    let report = InputReport { backend: Some(w.name()), caps, detail };
                    return (Some(Box::new(w)), report);
                }
            }
            Err(e) => {
                log::info!("remote input: Wayland virtual input unavailable: {e}");
                notes.push("the compositor offers no Wayland virtual-input protocols".to_owned());
            }
        }
    } else {
        notes.push("this is not a Wayland session".to_owned());
    }
    match Uinput::open() {
        Ok(u) => {
            let report = InputReport {
                backend: Some(u.name()),
                caps: u.caps(),
                detail: "Typing follows US key positions; tap-to-click on the shared screen is not available with uinput."
                    .to_owned(),
            };
            return (Some(Box::new(u)), report);
        }
        Err(e) => {
            log::info!("remote input: uinput unavailable: {e}");
            notes.push("/dev/uinput is not writable by you".to_owned());
        }
    }
    match Ydotool::open() {
        Ok(y) => {
            let report = InputReport {
                backend: Some(y.name()),
                caps: y.caps(),
                detail: "Using ydotool: input works but is slower; no tap-to-click on the shared screen.".to_owned(),
            };
            return (Some(Box::new(y)), report);
        }
        Err(e) => notes.push(e),
    }
    let detail = format!("No way to control this computer: {}.", notes.join(", "));
    (None, InputReport { backend: None, caps: InputCaps::default(), detail })
}

// ---------------------------------------------------------------------------------------------
// US keyboard positions

/// The US-layout key (and Shift) that types `c`, for the ASCII characters a keyboard has.
pub fn us_key_for(c: char) -> Option<(u16, bool)> {
    const LETTERS: [u16; 26] = [
        30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22, 47, 17, 45, 21, 44,
    ];
    Some(match c {
        'a'..='z' => (LETTERS[(c as u8 - b'a') as usize], false),
        'A'..='Z' => (LETTERS[(c as u8 - b'A') as usize], true),
        '1'..='9' => (2 + u16::from(c as u8 - b'1'), false),
        '0' => (11, false),
        '!' => (2, true),
        '@' => (3, true),
        '#' => (4, true),
        '$' => (5, true),
        '%' => (6, true),
        '^' => (7, true),
        '&' => (8, true),
        '*' => (9, true),
        '(' => (10, true),
        ')' => (11, true),
        '-' => (12, false),
        '_' => (12, true),
        '=' => (13, false),
        '+' => (13, true),
        '[' => (26, false),
        '{' => (26, true),
        ']' => (27, false),
        '}' => (27, true),
        ';' => (39, false),
        ':' => (39, true),
        '\'' => (40, false),
        '"' => (40, true),
        '`' => (41, false),
        '~' => (41, true),
        '\\' => (43, false),
        '|' => (43, true),
        ',' => (51, false),
        '<' => (51, true),
        '.' => (52, false),
        '>' => (52, true),
        '/' => (53, false),
        '?' => (53, true),
        ' ' => (keys::SPACE, false),
        '\n' => (keys::ENTER, false),
        '\t' => (keys::TAB, false),
        _ => return None,
    })
}

/// Modifier key codes for a [`mods`] mask, in press order.
fn mod_keys(mask: u8) -> Vec<u16> {
    let mut v = Vec::new();
    if mask & mods::CTRL != 0 {
        v.push(keys::LEFTCTRL);
    }
    if mask & mods::SHIFT != 0 {
        v.push(keys::LEFTSHIFT);
    }
    if mask & mods::ALT != 0 {
        v.push(keys::LEFTALT);
    }
    if mask & mods::SUPER != 0 {
        v.push(keys::LEFTMETA);
    }
    v
}

/// The [`mods`] bit a modifier key sets, if it is one.
fn mod_bit_of_key(code: u16) -> u8 {
    match code {
        keys::LEFTCTRL | keys::RIGHTCTRL => mods::CTRL,
        keys::LEFTSHIFT | keys::RIGHTSHIFT => mods::SHIFT,
        keys::LEFTALT | keys::RIGHTALT => mods::ALT,
        keys::LEFTMETA | keys::RIGHTMETA => mods::SUPER,
        _ => 0,
    }
}

/// XKB modifier mask (Shift 1, Control 4, Mod1 8, Mod4 64) for a [`mods`] mask.
fn xkb_mask(mask: u8) -> u32 {
    let mut m = 0;
    if mask & mods::SHIFT != 0 {
        m |= 1;
    }
    if mask & mods::CTRL != 0 {
        m |= 4;
    }
    if mask & mods::ALT != 0 {
        m |= 8;
    }
    if mask & mods::SUPER != 0 {
        m |= 64;
    }
    m
}

/// Splits `text` into runs whose non-US characters fit into [`UNICODE_SLOTS`] spare keys.
/// Each run comes with the extra characters its keymap needs (in first-seen order).
pub fn plan_unicode_runs(text: &str) -> Vec<(String, Vec<char>)> {
    let mut runs: Vec<(String, Vec<char>)> = Vec::new();
    let mut cur = String::new();
    let mut extra: Vec<char> = Vec::new();
    for c in text.chars() {
        if us_key_for(c).is_none() && !extra.contains(&c) {
            if extra.len() == UNICODE_SLOTS {
                runs.push((std::mem::take(&mut cur), std::mem::take(&mut extra)));
            }
            extra.push(c);
        }
        cur.push(c);
    }
    if !cur.is_empty() {
        runs.push((cur, extra));
    }
    runs
}

/// The XKB keymap for the virtual keyboard: the standard US layout from the compositor's own
/// XKB data, plus `extra` characters on the spare keys `F13`..`F24`.
pub fn keymap_text(extra: &[char]) -> String {
    let mut s = String::from(
        "xkb_keymap {\n\
         xkb_keycodes \"conduit\" { include \"evdev+aliases(qwerty)\" };\n\
         xkb_types \"conduit\" { include \"complete\" };\n\
         xkb_compatibility \"conduit\" { include \"complete\" };\n\
         xkb_symbols \"conduit\" {\n\
         include \"pc+us+inet(evdev)\"\n",
    );
    for (i, c) in extra.iter().take(UNICODE_SLOTS).enumerate() {
        s.push_str(&format!("override key <FK{}> {{ [ U{:04X} ] }};\n", 13 + i, u32::from(*c)));
    }
    s.push_str("};\n};\n");
    s
}

// ---------------------------------------------------------------------------------------------
// Wayland virtual pointer + keyboard

/// Wayland wire argument.
enum Arg<'a> {
    U(u32),
    /// `wl_fixed_t` (24.8).
    F(f64),
    S(&'a str),
}

/// Encodes one Wayland request (`object | size << 16 | opcode | args`).
fn wl_message(object: u32, opcode: u16, args: &[Arg<'_>]) -> Vec<u8> {
    let mut body = Vec::with_capacity(32);
    for a in args {
        match a {
            Arg::U(v) => body.extend_from_slice(&v.to_ne_bytes()),
            Arg::F(v) => {
                let fixed = (v * 256.0).round().clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32;
                body.extend_from_slice(&fixed.to_ne_bytes());
            }
            Arg::S(s) => {
                let len = s.len() as u32 + 1;
                body.extend_from_slice(&len.to_ne_bytes());
                body.extend_from_slice(s.as_bytes());
                body.push(0);
                while body.len() % 4 != 0 {
                    body.push(0);
                }
            }
        }
    }
    let size = (8 + body.len()) as u32;
    let mut out = Vec::with_capacity(size as usize);
    out.extend_from_slice(&object.to_ne_bytes());
    out.extend_from_slice(&((size << 16) | u32::from(opcode)).to_ne_bytes());
    out.extend_from_slice(&body);
    out
}

/// Reads a Wayland `string` argument at `off`; returns it and the offset after it.
fn wl_read_string(body: &[u8], off: usize) -> Option<(String, usize)> {
    let len = u32::from_ne_bytes(body.get(off..off + 4)?.try_into().ok()?) as usize;
    let start = off + 4;
    let raw = body.get(start..start + len)?;
    let text = raw.strip_suffix(&[0]).unwrap_or(raw);
    let padded = (len + 3) & !3;
    Some((String::from_utf8_lossy(text).into_owned(), start + padded))
}

fn wl_u32(body: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_ne_bytes(body.get(off..off + 4)?.try_into().ok()?))
}

fn wayland_socket_path() -> Option<PathBuf> {
    let display = std::env::var_os("WAYLAND_DISPLAY").filter(|d| !d.is_empty())?;
    let p = Path::new(&display);
    if p.is_absolute() {
        return Some(p.to_path_buf());
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty())?;
    Some(Path::new(&runtime).join(display))
}

const WL_DISPLAY: u32 = 1;
const VIRTUAL_POINTER_MANAGER: &str = "zwlr_virtual_pointer_manager_v1";
const VIRTUAL_KEYBOARD_MANAGER: &str = "zwp_virtual_keyboard_manager_v1";

/// What a compositor offers: name, interface, version.
type Globals = Vec<(u32, String, u32)>;

/// A minimal Wayland client holding one virtual pointer and one virtual keyboard.
pub struct WaylandVirtual {
    sock: UnixStream,
    rbuf: Vec<u8>,
    next_id: u32,
    pointer: Option<u32>,
    keyboard: Option<u32>,
    /// Extra characters on the spare keys of the current keymap.
    slots: Vec<char>,
    /// Modifiers the phone holds down (sticky keys), as a [`mods`] mask.
    held: u8,
    start: Instant,
}

impl WaylandVirtual {
    /// A connection, its registry, and what the compositor offers.
    fn connect() -> Result<(Self, u32, Globals), InjectError> {
        let path = wayland_socket_path().ok_or_else(|| InjectError::Protocol("WAYLAND_DISPLAY is not set".into()))?;
        let sock = UnixStream::connect(&path).map_err(|source| InjectError::Io {
            backend: "Wayland",
            step: "connect",
            source,
        })?;
        let io = |step: &'static str| move |source| InjectError::Io { backend: "Wayland", step, source };
        sock.set_read_timeout(Some(Duration::from_secs(2))).map_err(io("timeout"))?;
        let mut w = WaylandVirtual {
            sock,
            rbuf: Vec::new(),
            next_id: 2,
            pointer: None,
            keyboard: None,
            slots: Vec::new(),
            held: 0,
            start: Instant::now(),
        };
        let registry = w.new_id();
        w.send(&wl_message(WL_DISPLAY, 1, &[Arg::U(registry)]))?;
        let mut globals = Globals::new();
        w.roundtrip(|obj, op, body| {
            if obj == registry && op == 0 {
                if let (Some(name), Some((iface, off))) = (wl_u32(body, 0), wl_read_string(body, 4)) {
                    let version = wl_u32(body, off).unwrap_or(1);
                    globals.push((name, iface, version));
                }
            }
        })?;
        Ok((w, registry, globals))
    }

    pub fn open() -> Result<Self, InjectError> {
        let (mut w, registry, globals) = Self::connect()?;
        let find = |iface: &str| globals.iter().find(|g| g.1 == iface).map(|g| (g.0, g.2));
        let seat = match find("wl_seat") {
            Some((name, _)) => Some(w.bind(registry, name, "wl_seat", 1)?),
            None => None,
        };
        if let Some((name, version)) = find(VIRTUAL_POINTER_MANAGER) {
            let mgr = w.bind(registry, name, VIRTUAL_POINTER_MANAGER, version.min(2))?;
            let ptr = w.new_id();
            w.send(&wl_message(mgr, 0, &[Arg::U(seat.unwrap_or(0)), Arg::U(ptr)]))?;
            w.pointer = Some(ptr);
        }
        if let (Some((name, _)), Some(seat)) = (find(VIRTUAL_KEYBOARD_MANAGER), seat) {
            let mgr = w.bind(registry, name, VIRTUAL_KEYBOARD_MANAGER, 1)?;
            let kb = w.new_id();
            w.send(&wl_message(mgr, 0, &[Arg::U(seat), Arg::U(kb)]))?;
            w.keyboard = Some(kb);
            w.upload_keymap(&[])?;
        }
        // Surfaces a refusal (a compositor permission rule, an unauthorized client) now.
        w.roundtrip(|_, _, _| {})?;
        if w.pointer.is_none() && w.keyboard.is_none() {
            return Err(InjectError::Protocol("no virtual pointer or keyboard protocol".into()));
        }
        Ok(w)
    }

    fn new_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn time(&self) -> u32 {
        self.start.elapsed().as_millis() as u32
    }

    fn bind(&mut self, registry: u32, name: u32, iface: &str, version: u32) -> Result<u32, InjectError> {
        let id = self.new_id();
        self.send(&wl_message(registry, 0, &[Arg::U(name), Arg::S(iface), Arg::U(version), Arg::U(id)]))?;
        Ok(id)
    }

    fn send(&mut self, msg: &[u8]) -> Result<(), InjectError> {
        self.sock.write_all(msg).map_err(|source| InjectError::Io { backend: "Wayland", step: "write", source })
    }

    /// Sends `msg` with one file descriptor attached (`SCM_RIGHTS`).
    fn send_with_fd(&mut self, msg: &[u8], fd: RawFd) -> Result<(), InjectError> {
        let err = |source| InjectError::Io { backend: "Wayland", step: "send keymap", source };
        let mut iov = libc::iovec { iov_base: msg.as_ptr() as *mut libc::c_void, iov_len: msg.len() };
        let fd_len = std::mem::size_of::<RawFd>() as u32;
        // SAFETY: CMSG_SPACE / CMSG_LEN are pure size computations.
        let (space, len) = unsafe { (libc::CMSG_SPACE(fd_len) as usize, libc::CMSG_LEN(fd_len)) };
        // u64 storage keeps the control buffer aligned for `cmsghdr`.
        let mut cbuf = vec![0u64; space.div_ceil(8)];
        // SAFETY: an all-zero msghdr is a valid empty header; every pointer set below outlives
        // the sendmsg call, and the control buffer is large enough for one fd (CMSG_SPACE).
        unsafe {
            let mut hdr: libc::msghdr = std::mem::zeroed();
            hdr.msg_iov = &mut iov;
            hdr.msg_iovlen = 1;
            hdr.msg_control = cbuf.as_mut_ptr().cast();
            hdr.msg_controllen = space as _;
            let cmsg = libc::CMSG_FIRSTHDR(&hdr);
            if cmsg.is_null() {
                return Err(err(io::Error::other("no control header")));
            }
            (*cmsg).cmsg_level = libc::SOL_SOCKET;
            (*cmsg).cmsg_type = libc::SCM_RIGHTS;
            (*cmsg).cmsg_len = len as _;
            std::ptr::copy_nonoverlapping(
                (&fd as *const RawFd).cast::<u8>(),
                libc::CMSG_DATA(cmsg),
                std::mem::size_of::<RawFd>(),
            );
            let n = libc::sendmsg(self.sock.as_raw_fd(), &hdr, libc::MSG_NOSIGNAL);
            if n < 0 {
                return Err(err(io::Error::last_os_error()));
            }
            let n = n as usize;
            if n < msg.len() {
                self.sock.write_all(&msg[n..]).map_err(err)?;
            }
        }
        Ok(())
    }

    /// `wl_display.sync`, then reads events until its callback fires. A `wl_display.error`
    /// becomes an error.
    fn roundtrip(&mut self, mut on_event: impl FnMut(u32, u16, &[u8])) -> Result<(), InjectError> {
        let cb = self.new_id();
        self.send(&wl_message(WL_DISPLAY, 0, &[Arg::U(cb)]))?;
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            while let Some((obj, op, body)) = self.next_event() {
                if obj == WL_DISPLAY && op == 0 {
                    return Err(display_error(&body));
                }
                if obj == cb && op == 0 {
                    return Ok(());
                }
                on_event(obj, op, &body);
            }
            if Instant::now() > deadline {
                return Err(InjectError::Protocol("the compositor did not answer".into()));
            }
            self.fill(true)?;
        }
    }

    /// Reads what is available (blocking for at most the socket timeout when `block`).
    fn fill(&mut self, block: bool) -> Result<(), InjectError> {
        let err = |source| InjectError::Io { backend: "Wayland", step: "read", source };
        self.sock.set_nonblocking(!block).map_err(err)?;
        let mut buf = [0u8; 4096];
        let res = self.sock.read(&mut buf);
        let _ = self.sock.set_nonblocking(false);
        match res {
            Ok(0) => Err(InjectError::Protocol("the compositor closed the connection".into())),
            Ok(n) => {
                self.rbuf.extend_from_slice(&buf[..n]);
                Ok(())
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut => Ok(()),
            Err(e) => Err(err(e)),
        }
    }

    fn next_event(&mut self) -> Option<(u32, u16, Vec<u8>)> {
        let obj = wl_u32(&self.rbuf, 0)?;
        let word = wl_u32(&self.rbuf, 4)?;
        let size = (word >> 16) as usize;
        if size < 8 {
            // Corrupt stream: drop it all rather than spin.
            self.rbuf.clear();
            return None;
        }
        if self.rbuf.len() < size {
            return None;
        }
        let body = self.rbuf[8..size].to_vec();
        self.rbuf.drain(..size);
        Some((obj, (word & 0xFFFF) as u16, body))
    }

    /// Reads pending events without blocking (seat updates; a protocol error ends the backend).
    fn drain(&mut self) -> Result<(), InjectError> {
        self.fill(false)?;
        while let Some((obj, op, body)) = self.next_event() {
            if obj == WL_DISPLAY && op == 0 {
                return Err(display_error(&body));
            }
        }
        Ok(())
    }

    fn upload_keymap(&mut self, extra: &[char]) -> Result<(), InjectError> {
        let Some(kb) = self.keyboard else { return Ok(()) };
        let mut text = keymap_text(extra).into_bytes();
        text.push(0);
        let err = |step| move |source| InjectError::Io { backend: "Wayland", step, source };
        // SAFETY: memfd_create takes a NUL-terminated name and returns a new fd or -1.
        let fd = unsafe { libc::memfd_create(c"conduit-keymap".as_ptr(), libc::MFD_CLOEXEC) };
        if fd < 0 {
            return Err(err("memfd")(io::Error::last_os_error()));
        }
        // SAFETY: `fd` is a fresh descriptor this function owns; File closes it on drop.
        let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
        file.write_all(&text).map_err(err("write keymap"))?;
        let msg = wl_message(kb, 0, &[Arg::U(1), Arg::U(text.len() as u32)]);
        self.send_with_fd(&msg, file.as_raw_fd())?;
        drop(file);
        self.slots = extra.to_vec();
        Ok(())
    }

    fn pointer_id(&self) -> Result<u32, InjectError> {
        self.pointer.ok_or(InjectError::Unsupported("the touchpad"))
    }

    fn keyboard_id(&self) -> Result<u32, InjectError> {
        self.keyboard.ok_or(InjectError::Unsupported("the keyboard"))
    }

    fn frame(&mut self, ptr: u32) -> Result<(), InjectError> {
        self.send(&wl_message(ptr, 4, &[]))
    }

    fn button(&mut self, code: u16, down: bool) -> Result<(), InjectError> {
        let ptr = self.pointer_id()?;
        let t = self.time();
        self.send(&wl_message(ptr, 2, &[Arg::U(t), Arg::U(u32::from(code)), Arg::U(u32::from(down))]))?;
        self.frame(ptr)
    }

    fn key_raw(&mut self, code: u16, down: bool) -> Result<(), InjectError> {
        let kb = self.keyboard_id()?;
        let t = self.time();
        self.send(&wl_message(kb, 1, &[Arg::U(t), Arg::U(u32::from(code)), Arg::U(u32::from(down))]))
    }

    fn modifiers(&mut self, mask: u8) -> Result<(), InjectError> {
        let kb = self.keyboard_id()?;
        self.send(&wl_message(kb, 2, &[Arg::U(xkb_mask(mask)), Arg::U(0), Arg::U(0), Arg::U(0)]))
    }

    /// Taps `code` with `extra` modifiers held on top of the sticky ones.
    fn tap_with(&mut self, code: u16, extra: u8) -> Result<(), InjectError> {
        let add = extra & !self.held;
        for k in mod_keys(add) {
            self.key_raw(k, true)?;
        }
        if add != 0 {
            self.modifiers(self.held | add)?;
        }
        self.key_raw(code, true)?;
        self.key_raw(code, false)?;
        for k in mod_keys(add).into_iter().rev() {
            self.key_raw(k, false)?;
        }
        if add != 0 {
            self.modifiers(self.held)?;
        }
        Ok(())
    }

    fn type_text(&mut self, text: &str) -> Result<(), InjectError> {
        self.keyboard_id()?;
        for (run, extra) in plan_unicode_runs(text) {
            if !extra.is_empty() && !extra.iter().all(|c| self.slots.contains(c)) {
                self.upload_keymap(&extra)?;
            }
            for c in run.chars() {
                if let Some((code, shift)) = us_key_for(c) {
                    self.tap_with(code, if shift { mods::SHIFT } else { 0 })?;
                } else if let Some(i) = self.slots.iter().position(|s| *s == c) {
                    self.tap_with(keys::F13 + i as u16, 0)?;
                }
            }
        }
        Ok(())
    }
}

fn display_error(body: &[u8]) -> InjectError {
    let code = wl_u32(body, 4).unwrap_or(0);
    let msg = wl_read_string(body, 8).map(|(s, _)| s).unwrap_or_default();
    InjectError::Protocol(format!("the compositor refused virtual input (code {code}: {msg})"))
}

impl Injector for WaylandVirtual {
    fn name(&self) -> &'static str {
        "Wayland virtual input"
    }

    fn caps(&self) -> InputCaps {
        InputCaps {
            pointer: self.pointer.is_some(),
            keyboard: self.keyboard.is_some(),
            unicode_text: self.keyboard.is_some(),
            absolute: self.pointer.is_some(),
        }
    }

    fn apply(&mut self, action: &InputAction) -> Result<(), InjectError> {
        self.drain()?;
        match action {
            InputAction::Move { dx, dy } => {
                let ptr = self.pointer_id()?;
                let t = self.time();
                self.send(&wl_message(ptr, 0, &[Arg::U(t), Arg::F(*dx), Arg::F(*dy)]))?;
                self.frame(ptr)
            }
            InputAction::MoveTo { x, y } => {
                let ptr = self.pointer_id()?;
                let t = self.time();
                let ext = 65_535u32;
                let fx = (x.clamp(0.0, 1.0) * f64::from(ext)).round() as u32;
                let fy = (y.clamp(0.0, 1.0) * f64::from(ext)).round() as u32;
                self.send(&wl_message(ptr, 1, &[Arg::U(t), Arg::U(fx), Arg::U(fy), Arg::U(ext), Arg::U(ext)]))?;
                self.frame(ptr)
            }
            InputAction::Button { button, press } => {
                let code = button.code();
                match press {
                    Press::Down => self.button(code, true),
                    Press::Up => self.button(code, false),
                    Press::Tap => {
                        self.button(code, true)?;
                        self.button(code, false)
                    }
                }
            }
            InputAction::Scroll { dx, dy } => {
                let ptr = self.pointer_id()?;
                let t = self.time();
                // Finger source: smooth, pixel-precise scrolling (15 px per notch, as libinput).
                self.send(&wl_message(ptr, 5, &[Arg::U(1)]))?;
                if *dy != 0.0 {
                    self.send(&wl_message(ptr, 3, &[Arg::U(t), Arg::U(0), Arg::F(dy * 15.0)]))?;
                }
                if *dx != 0.0 {
                    self.send(&wl_message(ptr, 3, &[Arg::U(t), Arg::U(1), Arg::F(dx * 15.0)]))?;
                }
                self.frame(ptr)
            }
            InputAction::Key { code, press, mods } => {
                let bit = mod_bit_of_key(*code);
                match press {
                    Press::Tap => self.tap_with(*code, *mods),
                    Press::Down => {
                        self.key_raw(*code, true)?;
                        if bit != 0 {
                            self.held |= bit;
                            self.modifiers(self.held)?;
                        }
                        Ok(())
                    }
                    Press::Up => {
                        self.key_raw(*code, false)?;
                        if bit != 0 {
                            self.held &= !bit;
                            self.modifiers(self.held)?;
                        }
                        Ok(())
                    }
                }
            }
            InputAction::Text(t) => self.type_text(t),
            InputAction::LetGo => Ok(()),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// uinput

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_REL: u16 = 2;
const REL_X: u16 = 0;
const REL_Y: u16 = 1;
const REL_HWHEEL: u16 = 6;
const REL_WHEEL: u16 = 8;
const REL_WHEEL_HI_RES: u16 = 11;
const REL_HWHEEL_HI_RES: u16 = 12;

// _IOW('U', 100..102, int), _IO('U', 1..2), _IOW('U', 3, struct uinput_setup /* 92 bytes */).
const UI_SET_EVBIT: u64 = 0x4004_5564;
const UI_SET_KEYBIT: u64 = 0x4004_5565;
const UI_SET_RELBIT: u64 = 0x4004_5566;
const UI_DEV_CREATE: u64 = 0x5501;
const UI_DEV_DESTROY: u64 = 0x5502;
const UI_DEV_SETUP: u64 = 0x405C_5503;

#[repr(C)]
struct UinputSetup {
    bustype: u16,
    vendor: u16,
    product: u16,
    version: u16,
    name: [u8; 80],
    ff_effects_max: u32,
}

/// A kernel virtual keyboard + relative mouse (`/dev/uinput`).
pub struct Uinput {
    file: std::fs::File,
    held: u8,
    /// Sub-notch scroll remainder (the low-resolution wheel needs whole notches).
    wheel_rest: (f64, f64),
}

/// Whether this user may write `/dev/uinput` (no root, no udev change is ever attempted).
pub fn uinput_writable() -> bool {
    // SAFETY: access() reads a NUL-terminated path and returns 0 or -1.
    unsafe { libc::access(c"/dev/uinput".as_ptr(), libc::W_OK) == 0 }
}

impl Uinput {
    pub fn open() -> Result<Self, InjectError> {
        let err = |step| move |source| InjectError::Io { backend: "uinput", step, source };
        let file = std::fs::OpenOptions::new()
            .write(true)
            .custom_flags_nonblock()
            .open("/dev/uinput")
            .map_err(err("open /dev/uinput"))?;
        let fd = file.as_raw_fd();
        let ioctl = |req: u64, arg: libc::c_ulong| -> io::Result<()> {
            // SAFETY: integer-argument uinput ioctls on a uinput fd.
            let r = unsafe { libc::ioctl(fd, req as _, arg) };
            if r < 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        };
        ioctl(UI_SET_EVBIT, EV_KEY.into()).map_err(err("set key events"))?;
        ioctl(UI_SET_EVBIT, EV_REL.into()).map_err(err("set relative events"))?;
        ioctl(UI_SET_EVBIT, EV_SYN.into()).map_err(err("set sync events"))?;
        for k in 1..=keys::MAX_ACCEPTED {
            ioctl(UI_SET_KEYBIT, k.into()).map_err(err("set keys"))?;
        }
        for b in [BTN_LEFT, BTN_RIGHT, BTN_MIDDLE] {
            ioctl(UI_SET_KEYBIT, b.into()).map_err(err("set buttons"))?;
        }
        for r in [REL_X, REL_Y, REL_WHEEL, REL_HWHEEL, REL_WHEEL_HI_RES, REL_HWHEEL_HI_RES] {
            ioctl(UI_SET_RELBIT, r.into()).map_err(err("set axes"))?;
        }
        let mut setup = UinputSetup { bustype: 0x06, vendor: 0x1d6b, product: 0x0104, version: 1, name: [0; 80], ff_effects_max: 0 };
        let name = b"Conduit Remote PC";
        setup.name[..name.len()].copy_from_slice(name);
        // SAFETY: UI_DEV_SETUP reads one `struct uinput_setup` (same layout as UinputSetup).
        let r = unsafe { libc::ioctl(fd, UI_DEV_SETUP as _, &setup as *const UinputSetup) };
        if r < 0 {
            return Err(err("device setup")(io::Error::last_os_error()));
        }
        ioctl(UI_DEV_CREATE, 0).map_err(err("create device"))?;
        // Give the compositor a moment to pick the new device up before the first event.
        std::thread::sleep(Duration::from_millis(200));
        Ok(Uinput { file, held: 0, wheel_rest: (0.0, 0.0) })
    }

    fn emit(&mut self, kind: u16, code: u16, value: i32) -> Result<(), InjectError> {
        // SAFETY: input_event is plain data; zeroed is a valid value (time 0 = kernel stamps it).
        let mut ev: libc::input_event = unsafe { std::mem::zeroed() };
        ev.type_ = kind;
        ev.code = code;
        ev.value = value;
        // SAFETY: viewing a plain-data struct as its bytes for the write.
        let bytes = unsafe {
            std::slice::from_raw_parts((&ev as *const libc::input_event).cast::<u8>(), std::mem::size_of::<libc::input_event>())
        };
        self.file.write_all(bytes).map_err(|source| InjectError::Io { backend: "uinput", step: "write", source })
    }

    fn syn(&mut self) -> Result<(), InjectError> {
        self.emit(EV_SYN, 0, 0)
    }

    fn key(&mut self, code: u16, down: bool) -> Result<(), InjectError> {
        self.emit(EV_KEY, code, i32::from(down))?;
        self.syn()
    }

    fn tap_with(&mut self, code: u16, extra: u8) -> Result<(), InjectError> {
        let add = mod_keys(extra & !self.held);
        for k in &add {
            self.key(*k, true)?;
        }
        self.key(code, true)?;
        self.key(code, false)?;
        for k in add.iter().rev() {
            self.key(*k, false)?;
        }
        Ok(())
    }
}

/// `O_NONBLOCK` on open without pulling in `OpenOptionsExt` at every call site.
trait NonBlockOpen {
    fn custom_flags_nonblock(&mut self) -> &mut Self;
}

impl NonBlockOpen for std::fs::OpenOptions {
    fn custom_flags_nonblock(&mut self) -> &mut Self {
        use std::os::unix::fs::OpenOptionsExt;
        self.custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
    }
}

impl Drop for Uinput {
    fn drop(&mut self) {
        // SAFETY: UI_DEV_DESTROY takes no argument; failure is harmless (close destroys it too).
        unsafe {
            libc::ioctl(self.file.as_raw_fd(), UI_DEV_DESTROY as _, 0);
        }
    }
}

impl Injector for Uinput {
    fn name(&self) -> &'static str {
        "uinput virtual device"
    }

    fn caps(&self) -> InputCaps {
        InputCaps { pointer: true, keyboard: true, unicode_text: false, absolute: false }
    }

    fn apply(&mut self, action: &InputAction) -> Result<(), InjectError> {
        match action {
            InputAction::Move { dx, dy } => {
                self.emit(EV_REL, REL_X, dx.round() as i32)?;
                self.emit(EV_REL, REL_Y, dy.round() as i32)?;
                self.syn()
            }
            InputAction::MoveTo { .. } => Err(InjectError::Unsupported("tap-to-click on the shared screen")),
            InputAction::Button { button, press } => match press {
                Press::Down => self.key(button.code(), true),
                Press::Up => self.key(button.code(), false),
                Press::Tap => {
                    self.key(button.code(), true)?;
                    self.key(button.code(), false)
                }
            },
            InputAction::Scroll { dx, dy } => {
                // Wheel down is a negative REL_WHEEL; hi-res is 120 per notch.
                let (rx, ry) = (self.wheel_rest.0 + dx, self.wheel_rest.1 + dy);
                let (nx, ny) = (rx.trunc(), ry.trunc());
                self.wheel_rest = (rx - nx, ry - ny);
                if *dy != 0.0 {
                    self.emit(EV_REL, REL_WHEEL_HI_RES, (-dy * 120.0).round() as i32)?;
                    if ny != 0.0 {
                        self.emit(EV_REL, REL_WHEEL, -(ny as i32))?;
                    }
                }
                if *dx != 0.0 {
                    self.emit(EV_REL, REL_HWHEEL_HI_RES, (dx * 120.0).round() as i32)?;
                    if nx != 0.0 {
                        self.emit(EV_REL, REL_HWHEEL, nx as i32)?;
                    }
                }
                self.syn()
            }
            InputAction::Key { code, press, mods } => {
                let bit = mod_bit_of_key(*code);
                match press {
                    Press::Tap => self.tap_with(*code, *mods),
                    Press::Down => {
                        self.held |= bit;
                        self.key(*code, true)
                    }
                    Press::Up => {
                        self.held &= !bit;
                        self.key(*code, false)
                    }
                }
            }
            InputAction::LetGo => Ok(()),
            InputAction::Text(t) => {
                for c in t.chars() {
                    if let Some((code, shift)) = us_key_for(c) {
                        self.tap_with(code, if shift { mods::SHIFT } else { 0 })?;
                    }
                }
                Ok(())
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// ydotool

/// `ydotool` with a running `ydotoold` (it owns `/dev/uinput`).
pub struct Ydotool {
    bin: PathBuf,
}

fn ydotool_socket_present() -> bool {
    if let Some(p) = std::env::var_os("YDOTOOL_SOCKET").filter(|p| !p.is_empty()) {
        return Path::new(&p).exists();
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(|r| Path::new(&r).join(".ydotool_socket"));
    runtime.is_some_and(|p| p.exists()) || Path::new("/tmp/.ydotool_socket").exists()
}

impl Ydotool {
    pub fn open() -> Result<Self, String> {
        let bin = find_in_path("ydotool").ok_or_else(|| "ydotool is not installed".to_owned())?;
        if !ydotool_socket_present() {
            return Err("ydotool is installed but ydotoold is not running".to_owned());
        }
        Ok(Ydotool { bin })
    }

    fn run<I, S>(&self, args: I, stdin: Option<&[u8]>) -> Result<(), InjectError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let err = |step| move |source| InjectError::Io { backend: "ydotool", step, source };
        let mut cmd = Command::new(&self.bin);
        cmd.args(args).stdout(Stdio::null()).stderr(Stdio::null());
        cmd.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() });
        let mut child = cmd.spawn().map_err(err("spawn"))?;
        if let (Some(data), Some(mut pipe)) = (stdin, child.stdin.take()) {
            pipe.write_all(data).map_err(err("stdin"))?;
        }
        let status = child.wait().map_err(err("wait"))?;
        if status.success() {
            Ok(())
        } else {
            Err(InjectError::Protocol("ydotool failed".into()))
        }
    }

    fn key_sequence(&self, seq: &[(u16, bool)]) -> Result<(), InjectError> {
        let args: Vec<String> = std::iter::once("key".to_owned())
            .chain(seq.iter().map(|(k, d)| format!("{k}:{}", u8::from(*d))))
            .collect();
        self.run(args, None)
    }
}

impl Injector for Ydotool {
    fn name(&self) -> &'static str {
        "ydotool"
    }

    fn caps(&self) -> InputCaps {
        InputCaps { pointer: true, keyboard: true, unicode_text: false, absolute: false }
    }

    fn apply(&mut self, action: &InputAction) -> Result<(), InjectError> {
        match action {
            InputAction::Move { dx, dy } => {
                let (x, y) = (dx.round() as i32, dy.round() as i32);
                self.run(["mousemove".to_owned(), "-x".into(), x.to_string(), "-y".into(), y.to_string()], None)
            }
            InputAction::MoveTo { .. } => Err(InjectError::Unsupported("tap-to-click on the shared screen")),
            InputAction::Button { button, press } => {
                let base = match button {
                    Button::Left => 0x00,
                    Button::Right => 0x01,
                    Button::Middle => 0x02,
                };
                let flags = match press {
                    Press::Down => 0x40,
                    Press::Up => 0x80,
                    Press::Tap => 0xC0,
                };
                self.run(["click".to_owned(), format!("0x{:02X}", base | flags)], None)
            }
            InputAction::Scroll { dx, dy } => {
                let (x, y) = (dx.round() as i32, -(dy.round() as i32));
                if x == 0 && y == 0 {
                    return Ok(());
                }
                self.run(["mousemove".to_owned(), "-w".into(), "-x".into(), x.to_string(), "-y".into(), y.to_string()], None)
            }
            InputAction::Key { code, press, mods } => {
                let mut seq = Vec::new();
                match press {
                    Press::Tap => {
                        let m = mod_keys(*mods);
                        seq.extend(m.iter().map(|k| (*k, true)));
                        seq.push((*code, true));
                        seq.push((*code, false));
                        seq.extend(m.iter().rev().map(|k| (*k, false)));
                    }
                    Press::Down => seq.push((*code, true)),
                    Press::Up => seq.push((*code, false)),
                }
                self.key_sequence(&seq)
            }
            // `--file -` reads the text from stdin, so it never shows up in a process list.
            InputAction::Text(t) => self.run(["type", "--file", "-"], Some(t.as_bytes())),
            InputAction::LetGo => Ok(()),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Media, volume, lock

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKey {
    PlayPause,
    Next,
    Previous,
    Stop,
    VolumeUp,
    VolumeDown,
    Mute,
}

impl MediaKey {
    /// The evdev key, for the fallback through the input backend.
    pub fn key_code(self) -> u16 {
        match self {
            Self::PlayPause => keys::PLAYPAUSE,
            Self::Next => keys::NEXTSONG,
            Self::Previous => keys::PREVIOUSSONG,
            Self::Stop => keys::STOPCD,
            Self::VolumeUp => keys::VOLUMEUP,
            Self::VolumeDown => keys::VOLUMEDOWN,
            Self::Mute => keys::MUTE,
        }
    }
}

/// How a media key was handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaOutcome {
    /// Done through MPRIS (players) or PipeWire / PulseAudio (volume).
    Handled,
    /// Nothing here can do it; the caller may send the media key through the input backend.
    SendKey,
}

const MPRIS_PREFIX: &str = "org.mpris.MediaPlayer2.";

/// Picks the player to control: a playing one first, then a paused one, then any.
pub fn pick_player(players: &[(String, String)]) -> Option<&str> {
    let rank = |status: &str| match status {
        "Playing" => 0,
        "Paused" => 1,
        _ => 2,
    };
    players.iter().min_by_key(|(_, s)| rank(s)).map(|(n, _)| n.as_str())
}

async fn mpris(method: &str) -> Result<bool, zbus::Error> {
    let conn = zbus::Connection::session().await?;
    let dbus = zbus::fdo::DBusProxy::new(&conn).await?;
    let names = dbus.list_names().await?;
    let mut players: Vec<(String, String)> = Vec::new();
    for n in names.iter().map(|n| n.as_str()).filter(|n| n.starts_with(MPRIS_PREFIX)) {
        // `mpris-proxy` (BlueZ) relays remote devices; skip nothing, rank by status.
        let status = match crate::dbus::proxy(&conn, n, "/org/mpris/MediaPlayer2", "org.mpris.MediaPlayer2.Player").await {
            Ok(p) => p.get_property::<String>("PlaybackStatus").await.unwrap_or_default(),
            Err(_) => continue,
        };
        players.push((n.to_owned(), status));
    }
    let Some(name) = pick_player(&players) else { return Ok(false) };
    let p = crate::dbus::proxy(&conn, name, "/org/mpris/MediaPlayer2", "org.mpris.MediaPlayer2.Player").await?;
    p.call_method(method, &()).await?;
    Ok(true)
}

fn run_quiet(bin: &Path, args: &[&str]) -> bool {
    Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Volume through `wpctl` (PipeWire) or `pactl` (PulseAudio). Blocking; run off the main loop.
fn volume(key: MediaKey) -> bool {
    if let Some(wpctl) = find_in_path("wpctl") {
        let ok = match key {
            MediaKey::VolumeUp => run_quiet(&wpctl, &["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", "5%+"]),
            MediaKey::VolumeDown => run_quiet(&wpctl, &["set-volume", "@DEFAULT_AUDIO_SINK@", "5%-"]),
            _ => run_quiet(&wpctl, &["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"]),
        };
        if ok {
            return true;
        }
    }
    if let Some(pactl) = find_in_path("pactl") {
        return match key {
            MediaKey::VolumeUp => run_quiet(&pactl, &["set-sink-volume", "@DEFAULT_SINK@", "+5%"]),
            MediaKey::VolumeDown => run_quiet(&pactl, &["set-sink-volume", "@DEFAULT_SINK@", "-5%"]),
            _ => run_quiet(&pactl, &["set-sink-mute", "@DEFAULT_SINK@", "toggle"]),
        };
    }
    false
}

/// Handles a media key: players over MPRIS, volume over PipeWire / PulseAudio.
pub async fn media_key(key: MediaKey) -> MediaOutcome {
    let method = match key {
        MediaKey::PlayPause => "PlayPause",
        MediaKey::Next => "Next",
        MediaKey::Previous => "Previous",
        MediaKey::Stop => "Stop",
        MediaKey::VolumeUp | MediaKey::VolumeDown | MediaKey::Mute => {
            let ok = tokio::task::spawn_blocking(move || volume(key)).await.unwrap_or(false);
            return if ok { MediaOutcome::Handled } else { MediaOutcome::SendKey };
        }
    };
    match mpris(method).await {
        Ok(true) => MediaOutcome::Handled,
        Ok(false) => MediaOutcome::SendKey,
        Err(e) => {
            log::debug!("remote input: MPRIS {method} failed: {e}");
            MediaOutcome::SendKey
        }
    }
}

/// How the screen gets locked here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockMethod {
    /// An idle daemon (hypridle, swayidle, a desktop's own) handles logind's Lock signal.
    Logind,
    /// Start this locker directly (no idle daemon is running).
    Locker(PathBuf),
}

fn process_running(name: &str) -> bool {
    let Ok(dir) = std::fs::read_dir("/proc") else { return false };
    dir.flatten().any(|e| {
        e.file_name().to_str().is_some_and(|s| s.bytes().all(|b| b.is_ascii_digit()))
            && std::fs::read_to_string(e.path().join("comm")).is_ok_and(|c| c.trim() == name)
    })
}

/// Finds a way to lock the screen, or `None` (the UI then says what to install).
pub fn lock_method() -> Option<LockMethod> {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_ascii_lowercase();
    let full_desktop = ["gnome", "kde", "xfce", "cinnamon", "mate", "lxqt", "budgie"].iter().any(|d| desktop.contains(d));
    if full_desktop || ["hypridle", "swayidle", "xss-lock"].iter().any(|p| process_running(p)) {
        return Some(LockMethod::Logind);
    }
    ["hyprlock", "swaylock", "gtklock", "waylock"].iter().find_map(|n| find_in_path(n)).map(LockMethod::Locker)
}

/// Locks the screen (blocking for at most a moment; the locker runs detached).
pub fn lock_screen(method: &LockMethod) -> Result<(), String> {
    match method {
        LockMethod::Logind => {
            let bin = find_in_path("loginctl").ok_or_else(|| "loginctl is missing".to_owned())?;
            if run_quiet(&bin, &["lock-session"]) {
                Ok(())
            } else {
                Err("logind refused to lock this session".to_owned())
            }
        }
        LockMethod::Locker(bin) => {
            let mut cmd = Command::new(bin);
            if bin.file_name().is_some_and(|n| n == "swaylock") {
                cmd.arg("-f");
            }
            cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            let child = cmd.spawn().map_err(|_| "the screen locker did not start".to_owned())?;
            // Reap it in the background so it never lingers as a zombie.
            std::thread::spawn(move || {
                let mut child = child;
                let _ = child.wait();
            });
            Ok(())
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Screen capture

/// The screenshot tool for the shared screen (`grim`, wlroots compositors), if present.
pub fn screen_capture_tool() -> Option<PathBuf> {
    std::env::var_os("WAYLAND_DISPLAY")?;
    find_in_path("grim")
}

/// Whether the compositor lets `grim` take pictures. `None`: it could not be asked. Takes none.
pub fn grim_served() -> Option<bool> {
    let (_, _, globals) = WaylandVirtual::connect().ok()?;
    Some(serves_grim(|name| globals.iter().any(|g| g.1 == name)))
}

fn serves_grim(offers: impl Fn(&str) -> bool) -> bool {
    offers("zwlr_screencopy_manager_v1")
        || offers("ext_image_copy_capture_manager_v1") && offers("ext_output_image_capture_source_manager_v1")
}

/// Captures the whole desktop layout as a JPEG with `grim`, scaled by `scale` (0.05..=1).
/// Blocking: run on a worker thread.
pub fn capture_jpeg(grim: &Path, scale: f64, quality: u8) -> Result<Vec<u8>, String> {
    let scale = if scale.is_finite() { scale.clamp(0.05, 1.0) } else { 0.5 };
    let out = Command::new(grim)
        .args(["-t", "jpeg", "-q", &quality.clamp(1, 100).to_string(), "-s", &format!("{scale:.3}"), "-"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|_| "grim did not start".to_owned())?;
    if !out.status.success() || out.stdout.len() < 4 {
        return Err("grim could not capture the screen".to_owned());
    }
    Ok(out.stdout)
}

/// The next capture scale so the image's longest edge lands near `max_edge`.
pub fn next_scale(current: f64, width: u32, height: u32, max_edge: u32) -> f64 {
    let longest = width.max(height);
    if longest == 0 || max_edge == 0 {
        return current;
    }
    let ideal = current * f64::from(max_edge) / f64::from(longest);
    // Only adjust for a real difference, so rounding never makes it oscillate.
    if (ideal - current).abs() / current > 0.05 {
        ideal.clamp(0.05, 1.0)
    } else {
        current
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn us_table_covers_printable_ascii() {
        for c in (0x20u8..0x7f).map(char::from) {
            assert!(us_key_for(c).is_some(), "missing {c:?}");
        }
        assert_eq!(us_key_for('a'), Some((30, false)));
        assert_eq!(us_key_for('Z'), Some((44, true)));
        assert_eq!(us_key_for('0'), Some((11, false)));
        assert_eq!(us_key_for('?'), Some((53, true)));
        assert_eq!(us_key_for('\n'), Some((keys::ENTER, false)));
        assert_eq!(us_key_for('é'), None);
    }

    #[test]
    fn unicode_runs_respect_slot_count() {
        assert_eq!(plan_unicode_runs("abc"), vec![("abc".to_owned(), vec![])]);
        assert_eq!(plan_unicode_runs("héé"), vec![("héé".to_owned(), vec!['é'])]);
        let many: String = (0..14).map(|i| char::from_u32(0x3b1 + i).unwrap_or('a')).collect();
        let runs = plan_unicode_runs(&many);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].1.len(), UNICODE_SLOTS);
        assert_eq!(runs[1].1.len(), 2);
        assert_eq!(runs.iter().map(|r| r.0.as_str()).collect::<String>(), many);
    }

    #[test]
    fn keymap_has_us_base_and_slots() {
        let k = keymap_text(&['é', '😀']);
        assert!(k.contains("include \"pc+us+inet(evdev)\""));
        assert!(k.contains("override key <FK13> { [ U00E9 ] };"));
        assert!(k.contains("override key <FK14> { [ U1F600 ] };"));
        assert_eq!(k.matches('{').count(), k.matches('}').count());
    }

    #[test]
    fn wayland_messages_encode() {
        // wl_display.get_registry(new_id 2)
        let m = wl_message(1, 1, &[Arg::U(2)]);
        assert_eq!(m.len(), 12);
        assert_eq!(u32::from_ne_bytes(m[4..8].try_into().expect("4")), (12 << 16) | 1);
        // A string pads to 4 bytes and counts its NUL.
        let m = wl_message(2, 0, &[Arg::U(7), Arg::S("wl_seat"), Arg::U(1), Arg::U(3)]);
        assert_eq!(m.len(), 8 + 4 + 4 + 8 + 4 + 4);
        assert_eq!(wl_read_string(&m[8..], 4), Some(("wl_seat".to_owned(), 16)));
        let f = wl_message(5, 0, &[Arg::F(1.5), Arg::F(-0.5)]);
        assert_eq!(i32::from_ne_bytes(f[8..12].try_into().expect("4")), 384);
        assert_eq!(i32::from_ne_bytes(f[12..16].try_into().expect("4")), -128);
    }

    #[test]
    fn modifier_masks() {
        assert_eq!(xkb_mask(mods::CTRL | mods::SHIFT), 5);
        assert_eq!(xkb_mask(mods::ALT | mods::SUPER), 72);
        assert_eq!(mod_keys(mods::CTRL | mods::SUPER), vec![keys::LEFTCTRL, keys::LEFTMETA]);
        assert_eq!(mod_bit_of_key(keys::RIGHTALT), mods::ALT);
        assert_eq!(mod_bit_of_key(30), 0);
    }

    #[test]
    fn player_choice_prefers_playing() {
        let p = vec![
            ("org.mpris.MediaPlayer2.a".to_owned(), "Stopped".to_owned()),
            ("org.mpris.MediaPlayer2.b".to_owned(), "Playing".to_owned()),
            ("org.mpris.MediaPlayer2.c".to_owned(), "Paused".to_owned()),
        ];
        assert_eq!(pick_player(&p), Some("org.mpris.MediaPlayer2.b"));
        assert_eq!(pick_player(&p[..1]), Some("org.mpris.MediaPlayer2.a"));
        assert_eq!(pick_player(&[]), None);
    }

    #[test]
    fn scale_converges_on_max_edge() {
        let s = next_scale(0.5, 1920, 1080, 1280);
        assert!((s - 0.5 * 1280.0 / 1920.0).abs() < 1e-9);
        assert_eq!(next_scale(0.5, 1290, 700, 1280), 0.5);
        assert_eq!(next_scale(0.5, 0, 0, 1280), 0.5);
        assert_eq!(next_scale(1.0, 100, 100, 5000), 1.0);
    }

    #[test]
    fn grim_needs_a_compositor_that_serves_it() {
        let offers = |have: &'static [&'static str]| serves_grim(|n| have.contains(&n));
        assert!(offers(&["wl_seat", "zwlr_screencopy_manager_v1"]));
        assert!(offers(&["ext_image_copy_capture_manager_v1", "ext_output_image_capture_source_manager_v1"]));
        assert!(!offers(&["wl_seat", "xdg_wm_base"]), "GNOME and KDE");
    }

    /// Notes only what comes up; that is all these tests look at.
    #[derive(Default)]
    struct Ups(Vec<u16>);

    impl Injector for Ups {
        fn name(&self) -> &'static str {
            "test"
        }

        fn caps(&self) -> InputCaps {
            InputCaps::default()
        }

        fn apply(&mut self, action: &InputAction) -> Result<(), InjectError> {
            match action {
                InputAction::Key { code, press: Press::Up, .. } => self.0.push(*code),
                InputAction::Button { button, press: Press::Up } => self.0.push(button.code()),
                _ => panic!("not a release"),
            }
            Err(InjectError::Unsupported("one that fails does not stop the others"))
        }
    }

    #[test]
    fn everything_held_comes_up_again() {
        let key = |code, press| InputAction::Key { code, press, mods: mods::CTRL };
        let mut held = Held::default();
        for a in [
            key(keys::LEFTCTRL, Press::Down),
            key(30, Press::Down),
            // Down twice, as a key that repeats.
            key(30, Press::Down),
            InputAction::Button { button: Button::Left, press: Press::Down },
            key(31, Press::Tap),
            key(48, Press::Down),
            key(48, Press::Up),
            InputAction::Move { dx: 1.0, dy: 1.0 },
        ] {
            held.note(&a);
        }
        assert_eq!(held.mods(), mods::CTRL);
        let mut ups = Ups::default();
        held.let_go(&mut ups);
        assert_eq!(ups.0, [BTN_LEFT, 30, keys::LEFTCTRL], "the last one first, each once");
        held.let_go(&mut ups);
        assert_eq!(ups.0.len(), 3, "and only once");
    }

    #[test]
    fn debug_hides_keystrokes() {
        let d = format!("{:?}", InputAction::Text("secret".into()));
        assert!(!d.contains("secret"));
        let d = format!("{:?}", InputAction::Key { code: 30, press: Press::Tap, mods: 0 });
        assert!(!d.contains("30"));
    }

    /// Live check on a real desktop: opens the backend and moves the pointer by zero.
    /// `cargo test -p conduit-platform remote_input::tests::live -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_open_backend() {
        let (inj, report) = open_injector();
        println!("report: {report:?}");
        if let Some(mut inj) = inj {
            inj.apply(&InputAction::Move { dx: 0.0, dy: 0.0 }).expect("zero move");
        }
        println!("lock: {:?}", lock_method());
        if let Some(grim) = screen_capture_tool() {
            let t = Instant::now();
            let jpeg = capture_jpeg(&grim, 0.4, 60).expect("capture");
            println!("grim: {} bytes in {:?}, starts {:02x?}", jpeg.len(), t.elapsed(), &jpeg[..4]);
        }
    }
}

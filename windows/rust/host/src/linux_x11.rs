//! Linux X11 / XWayland backend: monitors (RandR), other processes' windows (EWMH), the foreground
//! process, own-window styling and system hotkeys (key grabs on the root window).
//!
//! Wayland gives no app control over other apps' windows or global keys, so Conduit runs scrcpy and
//! its own helper windows (toasts, PC Mode taskbar) as X11 clients, under XWayland on a Wayland
//! session. Everything here talks the X protocol through `x11rb` (pure Rust, no libX11). Every
//! function degrades to "nothing found / false" when there is no X display.
//!
//! Window ids cross the bridge as i64 (the X11 window id). Coordinates are X11 root coordinates,
//! which are physical pixels like the Win32 ones the Dart side expects.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ClientMessageEvent, ConnectionExt as _, EventMask, GrabMode, MapState, ModMask, Window,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::CURRENT_TIME;

use crate::winmgmt::{Monitor, ProcWindow};

/// EWMH "source indication": a pager / task manager, which window managers obey without
/// focus-stealing prevention.
const SOURCE_PAGER: u32 = 2;
/// ICCCM IconicState for `WM_CHANGE_STATE`.
const ICONIC_STATE: u32 = 3;
const NET_WM_STATE_REMOVE: u32 = 0;
const NET_WM_STATE_ADD: u32 = 1;

macro_rules! atoms {
    ($($field:ident => $name:literal),* $(,)?) => {
        struct Atoms { $($field: Atom),* }
        impl Atoms {
            fn intern(conn: &RustConnection) -> Option<Self> {
                $(let $field = conn.intern_atom(false, $name).ok()?;)*
                Some(Self { $($field: $field.reply().ok()?.atom),* })
            }
        }
    };
}

atoms! {
    net_client_list => b"_NET_CLIENT_LIST",
    net_active_window => b"_NET_ACTIVE_WINDOW",
    net_wm_pid => b"_NET_WM_PID",
    net_wm_name => b"_NET_WM_NAME",
    utf8_string => b"UTF8_STRING",
    net_moveresize_window => b"_NET_MOVERESIZE_WINDOW",
    net_close_window => b"_NET_CLOSE_WINDOW",
    net_wm_state => b"_NET_WM_STATE",
    net_wm_state_above => b"_NET_WM_STATE_ABOVE",
    net_wm_state_hidden => b"_NET_WM_STATE_HIDDEN",
    net_wm_state_max_v => b"_NET_WM_STATE_MAXIMIZED_VERT",
    net_wm_state_max_h => b"_NET_WM_STATE_MAXIMIZED_HORZ",
    net_wm_state_skip_taskbar => b"_NET_WM_STATE_SKIP_TASKBAR",
    net_wm_state_skip_pager => b"_NET_WM_STATE_SKIP_PAGER",
    net_frame_extents => b"_NET_FRAME_EXTENTS",
    net_workarea => b"_NET_WORKAREA",
    wm_change_state => b"WM_CHANGE_STATE",
    wm_state => b"WM_STATE",
    resource_manager => b"RESOURCE_MANAGER",
}

struct X {
    conn: RustConnection,
    root: Window,
    atoms: Atoms,
}

/// Whether an X display is configured at all (no connection attempt without one).
pub fn has_display() -> bool {
    std::env::var_os("DISPLAY").is_some_and(|d| !d.is_empty())
}

fn open() -> Option<X> {
    if !has_display() {
        return None;
    }
    let (conn, screen) = x11rb::connect(None).ok()?;
    let root = conn.setup().roots.get(screen)?.root;
    let atoms = Atoms::intern(&conn)?;
    Some(X { conn, root, atoms })
}

/// The shared query connection; reconnects after the X server went away.
fn shared() -> Option<Arc<X>> {
    static SLOT: OnceLock<Mutex<Option<Arc<X>>>> = OnceLock::new();
    let slot = SLOT.get_or_init(|| Mutex::new(None));
    let mut guard = slot.lock().ok()?;
    if let Some(x) = guard.as_ref() {
        // A cheap round trip tells a live connection from a dead one.
        if x.conn.get_input_focus().ok().and_then(|c| c.reply().ok()).is_some() {
            return Some(Arc::clone(x));
        }
    }
    *guard = open().map(Arc::new);
    guard.clone()
}

impl X {
    fn prop32(&self, window: Window, prop: Atom, ty: impl Into<Atom>) -> Vec<u32> {
        self.conn
            .get_property(false, window, prop, ty, 0, 1024)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().map(|it| it.collect()))
            .unwrap_or_default()
    }

    fn pid_of(&self, window: Window) -> Option<u32> {
        self.prop32(window, self.atoms.net_wm_pid, AtomEnum::CARDINAL).first().copied()
    }

    fn active_window(&self) -> Option<Window> {
        self.prop32(self.root, self.atoms.net_active_window, AtomEnum::WINDOW).first().copied().filter(|w| *w != 0)
    }

    fn title(&self, window: Window) -> String {
        let read = |prop: Atom, ty: Atom| {
            self.conn
                .get_property(false, window, prop, ty, 0, 256)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| String::from_utf8_lossy(&r.value).into_owned())
                .filter(|s| !s.is_empty())
        };
        read(self.atoms.net_wm_name, self.atoms.utf8_string)
            .or_else(|| read(AtomEnum::WM_NAME.into(), AtomEnum::STRING.into()))
            .unwrap_or_default()
    }

    fn states(&self, window: Window) -> Vec<Atom> {
        self.prop32(window, self.atoms.net_wm_state, AtomEnum::ATOM)
    }

    fn minimized(&self, window: Window) -> bool {
        self.states(window).contains(&self.atoms.net_wm_state_hidden)
            || self.prop32(window, self.atoms.wm_state, self.atoms.wm_state).first() == Some(&ICONIC_STATE)
    }

    /// The outer (frame) rectangle in root coordinates, like Win32 `GetWindowRect`.
    fn outer_rect(&self, window: Window) -> Option<(i32, i32, i32, i32)> {
        let geo = self.conn.get_geometry(window).ok()?.reply().ok()?;
        let at = self.conn.translate_coordinates(window, self.root, 0, 0).ok()?.reply().ok()?;
        let ext = self.prop32(window, self.atoms.net_frame_extents, AtomEnum::CARDINAL);
        let e = |i: usize| ext.get(i).copied().map(|v| i32::try_from(v).unwrap_or(0)).unwrap_or(0);
        let (left, right, top, bottom) = (e(0), e(1), e(2), e(3));
        Some((
            i32::from(at.dst_x) - left,
            i32::from(at.dst_y) - top,
            i32::from(geo.width) + left + right,
            i32::from(geo.height) + top + bottom,
        ))
    }

    fn client_message(&self, window: Window, ty: Atom, data: [u32; 5]) -> bool {
        let ev = ClientMessageEvent::new(32, window, ty, data);
        let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
        self.conn.send_event(false, self.root, mask, ev).is_ok() && self.conn.flush().is_ok()
    }

    fn set_state(&self, window: Window, add: bool, a: Atom, b: Atom) -> bool {
        let action = if add { NET_WM_STATE_ADD } else { NET_WM_STATE_REMOVE };
        self.client_message(window, self.atoms.net_wm_state, [action, a, b, SOURCE_PAGER, 0])
    }

    fn exists(&self, window: Window) -> bool {
        window != 0 && self.conn.get_window_attributes(window).ok().and_then(|c| c.reply().ok()).is_some()
    }

    /// `Xft.dpi` from the root resource database / 96 (1.0 when unset).
    fn scale(&self) -> f64 {
        let db = self
            .conn
            .get_property(false, self.root, self.atoms.resource_manager, AtomEnum::STRING, 0, 64 * 1024)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| String::from_utf8_lossy(&r.value).into_owned())
            .unwrap_or_default();
        xft_scale(&db)
    }
}

/// Parses `Xft.dpi:\t<n>` out of an X resource database string; 1.0 if missing or silly.
pub fn xft_scale(db: &str) -> f64 {
    db.lines()
        .filter_map(|l| l.strip_prefix("Xft.dpi:"))
        .filter_map(|v| v.trim().parse::<f64>().ok())
        .find(|d| (48.0..=480.0).contains(d))
        .map(|d| d / 96.0)
        .unwrap_or(1.0)
}

/// Intersection of two rectangles (x, y, w, h); None when they don't overlap.
pub fn intersect(a: (i32, i32, i32, i32), b: (i32, i32, i32, i32)) -> Option<(i32, i32, i32, i32)> {
    let x0 = a.0.max(b.0);
    let y0 = a.1.max(b.1);
    let x1 = (a.0 + a.2).min(b.0 + b.2);
    let y1 = (a.1 + a.3).min(b.1 + b.3);
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1 - x0, y1 - y0))
}

pub fn monitors() -> Vec<Monitor> {
    let Some(x) = shared() else { return Vec::new() };
    let scale = x.scale();
    let work = x.prop32(x.root, x.atoms.net_workarea, AtomEnum::CARDINAL);
    let work_rect = (work.len() >= 4).then(|| {
        let v = |i: usize| i32::try_from(work[i]).unwrap_or(0);
        (v(0), v(1), v(2), v(3))
    });
    let mut rects: Vec<((i32, i32, i32, i32), bool)> = x
        .conn
        .randr_get_monitors(x.root, true)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| {
            r.monitors
                .iter()
                .map(|m| ((i32::from(m.x), i32::from(m.y), i32::from(m.width), i32::from(m.height)), m.primary))
                .collect()
        })
        .unwrap_or_default();
    if rects.is_empty() {
        let Some(geo) = x.conn.get_geometry(x.root).ok().and_then(|c| c.reply().ok()) else { return Vec::new() };
        rects.push(((0, 0, i32::from(geo.width), i32::from(geo.height)), true));
    }
    if !rects.iter().any(|(_, p)| *p) {
        if let Some(first) = rects.first_mut() {
            first.1 = true;
        }
    }
    rects
        .into_iter()
        .map(|(r, primary)| {
            // _NET_WORKAREA spans the whole desktop; its overlap with this monitor is the work area.
            let w = work_rect.and_then(|wr| intersect(r, wr)).unwrap_or(r);
            Monitor {
                x: r.0,
                y: r.1,
                width: r.2,
                height: r.3,
                work_x: w.0,
                work_y: w.1,
                work_width: w.2,
                work_height: w.3,
                scale,
                primary,
            }
        })
        .collect()
}

pub fn windows_of(pids: &[u32]) -> Vec<ProcWindow> {
    if pids.is_empty() {
        return Vec::new();
    }
    let Some(x) = shared() else { return Vec::new() };
    let active = x.active_window();
    let mut out = Vec::new();
    for w in x.prop32(x.root, x.atoms.net_client_list, AtomEnum::WINDOW) {
        let Some(pid) = x.pid_of(w) else { continue };
        if !pids.contains(&pid) {
            continue;
        }
        let Some((wx, wy, ww, wh)) = x.outer_rect(w) else { continue };
        let viewable = x
            .conn
            .get_window_attributes(w)
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some_and(|a| a.map_state == MapState::VIEWABLE);
        let minimized = x.minimized(w);
        out.push(ProcWindow {
            hwnd: i64::from(w),
            pid,
            title: x.title(w),
            x: wx,
            y: wy,
            width: ww,
            height: wh,
            visible: viewable || minimized,
            minimized,
            foreground: active == Some(w),
        });
    }
    out
}

fn win(hwnd: i64) -> Option<Window> {
    u32::try_from(hwnd).ok().filter(|w| *w != 0)
}

pub fn alive(hwnd: i64) -> bool {
    match (win(hwnd), shared()) {
        (Some(w), Some(x)) => x.exists(w),
        _ => false,
    }
}

pub fn focus(hwnd: i64) -> bool {
    let (Some(w), Some(x)) = (win(hwnd), shared()) else { return false };
    x.exists(w) && x.client_message(w, x.atoms.net_active_window, [SOURCE_PAGER, CURRENT_TIME, 0, 0, 0])
}

pub fn set_rect(hwnd: i64, left: i32, top: i32, width: i32, height: i32, activate: bool) -> bool {
    let (Some(w), Some(x)) = (win(hwnd), shared()) else { return false };
    if !x.exists(w) || width <= 0 || height <= 0 {
        return false;
    }
    if x.minimized(w) || activate {
        // Activating a minimized window restores it, like SW_RESTORE before SetWindowPos.
        x.client_message(w, x.atoms.net_active_window, [SOURCE_PAGER, CURRENT_TIME, 0, 0, 0]);
    }
    // A maximized window ignores move/resize requests.
    x.set_state(w, false, x.atoms.net_wm_state_max_v, x.atoms.net_wm_state_max_h);
    // Ask for the frame at (left, top) and a client area that makes the frame width x height.
    let ext = x.prop32(w, x.atoms.net_frame_extents, AtomEnum::CARDINAL);
    let e = |i: usize| ext.get(i).copied().and_then(|v| i32::try_from(v).ok()).unwrap_or(0);
    let cw = (width - e(0) - e(1)).max(1);
    let ch = (height - e(2) - e(3)).max(1);
    // Gravity NorthWest (1): x/y are the frame's top-left. Bits 8-11: x, y, width, height present.
    let flags = 1 | (0xF << 8) | (SOURCE_PAGER << 12);
    let as_u32 = |v: i32| v as u32; // two's complement, as the protocol expects for negative coords
    x.client_message(w, x.atoms.net_moveresize_window, [flags, as_u32(left), as_u32(top), as_u32(cw), as_u32(ch)])
}

pub fn minimize(hwnd: i64) -> bool {
    let (Some(w), Some(x)) = (win(hwnd), shared()) else { return false };
    x.exists(w) && x.client_message(w, x.atoms.wm_change_state, [ICONIC_STATE, 0, 0, 0, 0])
}

/// Asks the window to close (`_NET_CLOSE_WINDOW`; the app may still refuse).
pub fn close(hwnd: i64) -> bool {
    let (Some(w), Some(x)) = (win(hwnd), shared()) else { return false };
    x.exists(w) && x.client_message(w, x.atoms.net_close_window, [CURRENT_TIME, SOURCE_PAGER, 0, 0, 0])
}

pub fn set_topmost(hwnd: i64, topmost: bool) -> bool {
    let (Some(w), Some(x)) = (win(hwnd), shared()) else { return false };
    x.exists(w) && x.set_state(w, topmost, x.atoms.net_wm_state_above, 0)
}

/// Process owning the active window; 0 when unknown (including a native Wayland window in front).
pub fn foreground_process_id() -> u32 {
    shared().and_then(|x| x.active_window().and_then(|w| x.pid_of(w))).unwrap_or(0)
}

/// Marks this process's top-level X11 windows as skip-taskbar / skip-pager (and keep-above when
/// asked). The Linux runner already sets the matching GTK hints before mapping; this covers windows
/// mapped later. Returns how many windows were changed.
pub fn style_own_windows(keep_above: bool) -> usize {
    let Some(x) = shared() else { return 0 };
    let me = std::process::id();
    let mut n = 0;
    for w in x.prop32(x.root, x.atoms.net_client_list, AtomEnum::WINDOW) {
        if x.pid_of(w) != Some(me) {
            continue;
        }
        x.set_state(w, true, x.atoms.net_wm_state_skip_taskbar, x.atoms.net_wm_state_skip_pager);
        if keep_above {
            x.set_state(w, true, x.atoms.net_wm_state_above, 0);
        }
        n += 1;
    }
    n
}

// ---------------------------------------------------------------------------------------------
// Hotkeys

/// Windows `MOD_*` bits -> X11 modifier mask (Alt = Mod1, Win/Super = Mod4).
pub fn x_modifiers(win_mods: u32) -> u16 {
    let mut m = 0u16;
    if win_mods & crate::hotkeys::MOD_SHIFT != 0 {
        m |= u16::from(ModMask::SHIFT);
    }
    if win_mods & crate::hotkeys::MOD_CONTROL != 0 {
        m |= u16::from(ModMask::CONTROL);
    }
    if win_mods & crate::hotkeys::MOD_ALT != 0 {
        m |= u16::from(ModMask::M1);
    }
    if win_mods & crate::hotkeys::MOD_WIN != 0 {
        m |= u16::from(ModMask::M4);
    }
    m
}

/// The modifiers that count for matching (Caps Lock and Num Lock are ignored).
fn significant(state: u16) -> u16 {
    state & (u16::from(ModMask::SHIFT) | u16::from(ModMask::CONTROL) | u16::from(ModMask::M1) | u16::from(ModMask::M4))
}

/// Windows virtual-key code -> X keysym (the keys the shortcut editor accepts).
pub fn vk_to_keysym(vk: u32) -> Option<u32> {
    Some(match vk {
        0x30..=0x39 => vk,               // 0-9
        0x41..=0x5A => vk + 0x20,        // A-Z -> a-z
        0x70..=0x87 => 0xFFBE + (vk - 0x70), // F1-F24
        0x60..=0x69 => 0xFFB0 + (vk - 0x60), // Num 0-9
        0x08 => 0xFF08,
        0x09 => 0xFF09,
        0x0D => 0xFF0D,
        0x13 => 0xFF13,
        0x1B => 0xFF1B,
        0x20 => 0x0020,
        0x21 => 0xFF55,
        0x22 => 0xFF56,
        0x23 => 0xFF57,
        0x24 => 0xFF50,
        0x25 => 0xFF51,
        0x26 => 0xFF52,
        0x27 => 0xFF53,
        0x28 => 0xFF54,
        0x2C => 0xFF61,
        0x2D => 0xFF63,
        0x2E => 0xFFFF,
        0x5D => 0xFF67,
        0x6A => 0xFFAA,
        0x6B => 0xFFAB,
        0x6D => 0xFFAD,
        0x6E => 0xFFAE,
        0x6F => 0xFFAF,
        0x91 => 0xFF14,
        0xAD => 0x1008FF12, // XF86AudioMute
        0xAE => 0x1008FF11, // XF86AudioLowerVolume
        0xAF => 0x1008FF13, // XF86AudioRaiseVolume
        0xB0 => 0x1008FF17, // XF86AudioNext
        0xB1 => 0x1008FF16, // XF86AudioPrev
        0xB2 => 0x1008FF15, // XF86AudioStop
        0xB3 => 0x1008FF14, // XF86AudioPlay
        0xBA => 0x003B,
        0xBB => 0x003D,
        0xBC => 0x002C,
        0xBD => 0x002D,
        0xBE => 0x002E,
        0xBF => 0x002F,
        0xC0 => 0x0060,
        0xDB => 0x005B,
        0xDC => 0x005C,
        0xDD => 0x005D,
        0xDE => 0x0027,
        _ => return None,
    })
}

type Combo = (u8, u16);

#[derive(Default)]
struct GrabTable {
    by_id: HashMap<i32, Combo>,
    by_combo: HashMap<Combo, i32>,
}

/// Root-window key grabs on a dedicated connection, with an event thread. Under XWayland the
/// grabs fire only while an X11 window (scrcpy) has focus, which is exactly the Mirror / PC Mode
/// scope; the dispatcher also checks the foreground process.
pub struct Grabber {
    conn: Arc<RustConnection>,
    root: Window,
    table: Arc<Mutex<GrabTable>>,
}

impl Grabber {
    pub fn start(on_press: impl Fn(i32) + Send + 'static) -> Option<Self> {
        if !has_display() {
            return None;
        }
        let (conn, screen) = x11rb::connect(None).ok()?;
        let root = conn.setup().roots.get(screen)?.root;
        // Detectable auto-repeat: a held key sends repeated presses but no releases in between,
        // so one press = one action (Win32 MOD_NOREPEAT).
        {
            use x11rb::protocol::xkb::{BoolCtrl, ConnectionExt as _, PerClientFlag};
            if conn.xkb_use_extension(1, 0).ok().and_then(|c| c.reply().ok()).is_some_and(|r| r.supported) {
                let flag = PerClientFlag::DETECTABLE_AUTO_REPEAT;
                let none = BoolCtrl::from(0u32);
                let _ = conn.xkb_per_client_flags(0x0100, flag, flag, none, none, none).ok().and_then(|c| c.reply().ok());
            }
        }
        let conn = Arc::new(conn);
        let table: Arc<Mutex<GrabTable>> = Arc::default();
        let (thread_conn, thread_table) = (Arc::clone(&conn), Arc::clone(&table));
        std::thread::Builder::new()
            .name("conduit-hotkeys".into())
            .spawn(move || {
                let mut held: HashSet<Combo> = HashSet::new();
                // Ends when the X server goes away.
                while let Ok(ev) = thread_conn.wait_for_event() {
                    match ev {
                        Event::KeyPress(k) => {
                            let combo = (k.detail, significant(u16::from(k.state)));
                            if !held.insert(combo) {
                                continue; // auto-repeat
                            }
                            let id = thread_table.lock().ok().and_then(|t| t.by_combo.get(&combo).copied());
                            if let Some(id) = id {
                                on_press(id);
                            }
                        }
                        Event::KeyRelease(k) => {
                            held.retain(|(code, _)| *code != k.detail);
                        }
                        _ => {}
                    }
                }
            })
            .ok()?;
        Some(Self { conn, root, table })
    }

    fn keycode_for(&self, keysym: u32) -> Option<u8> {
        let setup = self.conn.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let map = self.conn.get_keyboard_mapping(min, max - min + 1).ok()?.reply().ok()?;
        let per = usize::from(map.keysyms_per_keycode);
        if per == 0 {
            return None;
        }
        map.keysyms.chunks(per).position(|syms| syms.contains(&keysym)).and_then(|i| u8::try_from(usize::from(min) + i).ok())
    }

    /// The four lock-key variants of a grab (none, Caps Lock, Num Lock, both).
    fn variants(mods: u16) -> [u16; 4] {
        let caps = u16::from(ModMask::LOCK);
        let num = u16::from(ModMask::M2);
        [mods, mods | caps, mods | num, mods | caps | num]
    }

    fn ungrab(&self, (code, mods): Combo) {
        for m in Self::variants(mods) {
            let _ = self.conn.ungrab_key(code, self.root, ModMask::from(m));
        }
        let _ = self.conn.flush();
    }

    /// Grabs `win_mods + vk` as hotkey `id`; false when the key is unknown or another client
    /// already grabbed the combination.
    pub fn register(&self, id: i32, win_mods: u32, vk: u32) -> bool {
        self.unregister(id);
        let Some(code) = vk_to_keysym(vk).and_then(|s| self.keycode_for(s)) else { return false };
        let mods = x_modifiers(win_mods);
        let combo = (code, mods);
        let mut ok = true;
        for m in Self::variants(mods) {
            let grabbed = self
                .conn
                .grab_key(false, self.root, ModMask::from(m), code, GrabMode::ASYNC, GrabMode::ASYNC)
                .ok()
                .is_some_and(|c| c.check().is_ok());
            ok &= grabbed;
        }
        if !ok {
            self.ungrab(combo);
            return false;
        }
        if let Ok(mut t) = self.table.lock() {
            t.by_id.insert(id, combo);
            t.by_combo.insert(combo, id);
        }
        true
    }

    pub fn unregister(&self, id: i32) {
        let combo = self.table.lock().ok().and_then(|mut t| {
            let c = t.by_id.remove(&id)?;
            t.by_combo.remove(&c);
            Some(c)
        });
        if let Some(c) = combo {
            self.ungrab(c);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Clipboard targets

/// The formats (TARGETS) the X11 CLIPBOARD owner offers, without fetching any content; None when
/// there is no X display, no owner, or the owner doesn't answer within 300 ms.
pub fn clipboard_targets() -> Option<Vec<String>> {
    use x11rb::protocol::xproto::{CreateWindowAux, WindowClass};
    if !has_display() {
        return None;
    }
    let (conn, screen) = x11rb::connect(None).ok()?;
    let root = conn.setup().roots.get(screen)?.root;
    let atom = |name: &[u8]| conn.intern_atom(false, name).ok().and_then(|c| c.reply().ok()).map(|r| r.atom);
    let (clipboard, targets, prop) = (atom(b"CLIPBOARD")?, atom(b"TARGETS")?, atom(b"CONDUIT_TARGETS")?);
    let win = conn.generate_id().ok()?;
    conn.create_window(0, win, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new()).ok()?;
    conn.convert_selection(win, clipboard, targets, prop, CURRENT_TIME).ok()?;
    conn.flush().ok()?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(300);
    let mut answered = false;
    while std::time::Instant::now() < deadline {
        match conn.poll_for_event() {
            Ok(Some(Event::SelectionNotify(ev))) if ev.requestor == win => {
                answered = ev.property != u32::from(AtomEnum::NONE);
                break;
            }
            Ok(Some(_)) => {}
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(5)),
            Err(_) => return None,
        }
    }
    let names = if answered {
        let atoms: Vec<u32> = conn
            .get_property(true, win, prop, AtomEnum::ATOM, 0, 1024)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().map(|it| it.collect()))
            .unwrap_or_default();
        Some(
            atoms
                .into_iter()
                .filter_map(|a| conn.get_atom_name(a).ok().and_then(|c| c.reply().ok()))
                .map(|r| String::from_utf8_lossy(&r.name).into_owned())
                .collect(),
        )
    } else {
        None
    };
    let _ = conn.destroy_window(win);
    let _ = conn.flush();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_virtual_keys_to_keysyms() {
        assert_eq!(vk_to_keysym(0x41), Some(0x61)); // A -> a
        assert_eq!(vk_to_keysym(0x5A), Some(0x7A));
        assert_eq!(vk_to_keysym(0x35), Some(0x35));
        assert_eq!(vk_to_keysym(0x70), Some(0xFFBE)); // F1
        assert_eq!(vk_to_keysym(0x73), Some(0xFFC1)); // F4
        assert_eq!(vk_to_keysym(0x87), Some(0xFFD5)); // F24
        assert_eq!(vk_to_keysym(0x25), Some(0xFF51)); // Left
        assert_eq!(vk_to_keysym(0x60), Some(0xFFB0)); // Num 0
        assert_eq!(vk_to_keysym(0xBC), Some(0x2C)); // ,
        assert_eq!(vk_to_keysym(0x10), None); // Shift alone
        assert_eq!(vk_to_keysym(0xFF), None);
    }

    #[test]
    fn maps_modifiers() {
        use crate::hotkeys::{MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN};
        assert_eq!(x_modifiers(0), 0);
        assert_eq!(x_modifiers(MOD_CONTROL | MOD_ALT), u16::from(ModMask::CONTROL) | u16::from(ModMask::M1));
        assert_eq!(x_modifiers(MOD_SHIFT | MOD_WIN), u16::from(ModMask::SHIFT) | u16::from(ModMask::M4));
        // Caps Lock and Num Lock never change which hotkey matched.
        let ctrl = u16::from(ModMask::CONTROL);
        assert_eq!(significant(ctrl | u16::from(ModMask::LOCK) | u16::from(ModMask::M2)), ctrl);
    }

    #[test]
    fn parses_xft_dpi() {
        assert_eq!(xft_scale("Xft.antialias:\t1\nXft.dpi:\t144\n"), 1.5);
        assert_eq!(xft_scale("Xft.dpi: 96"), 1.0);
        assert_eq!(xft_scale(""), 1.0);
        assert_eq!(xft_scale("Xft.dpi:\t0"), 1.0);
    }

    #[test]
    fn intersects_rects() {
        assert_eq!(intersect((0, 0, 1920, 1080), (0, 0, 3840, 1040)), Some((0, 0, 1920, 1040)));
        assert_eq!(intersect((1920, 0, 1920, 1080), (0, 32, 3840, 1048)), Some((1920, 32, 1920, 1048)));
        assert_eq!(intersect((0, 0, 10, 10), (20, 20, 5, 5)), None);
    }
}

//! Remote PC: the phone's input on this PC, and pictures of one monitor for the phone.
//!
//! Nothing here decides whether the phone may: the session in `conduit_windows` does, after the user said yes. Windows
//! keeps both away from admin prompts (UAC), the lock screen and, for input, from windows run as administrator.
//! What the phone types is never logged; the types here have no `Debug`.

use crate::winmgmt::Monitor;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Up,
    Down,
    Tap,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MediaKey {
    PlayPause,
    Next,
    Previous,
    VolumeUp,
    VolumeDown,
    Mute,
    Stop,
}

/// What the phone sends. Positions are parts of the shared monitor, 0 to 65535.
#[derive(Clone, PartialEq, Eq)]
pub enum Input {
    Move { dx: i16, dy: i16 },
    MoveTo { x: u16, y: u16 },
    Button(Button, Press),
    /// 1/120 of a notch; down and right are positive.
    Scroll { dx: i16, dy: i16 },
    /// Linux key code; `mods`: 1 Ctrl, 2 Shift, 4 Alt, 8 Windows, held around it.
    Key { code: u16, press: Press, mods: u8 },
    Text(String),
    Media(MediaKey),
    Lock,
}

/// What is handed to Windows. Scan codes are of the "set 1" kind, places on the keyboard.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
enum Act {
    /// A pixel of the desktop.
    To(i32, i32),
    /// A way from where the pointer is.
    By(i32, i32),
    Button(u8, bool),
    Wheel { across: bool, amount: i32 },
    Scan { code: u16, extended: bool, down: bool },
    Unit(u16, bool),
    Virtual(u16, bool),
    Lock,
}

/// Linux key codes up to 88 are the PC's scan codes; the rest have a list.
fn scan_code(code: u16) -> Option<(u16, bool)> {
    Some(match code {
        1..=83 | 86..=88 => (code, false),
        96 => (0x1c, true),
        97 => (0x1d, true),
        98 => (0x35, true),
        99 => (0x37, true),
        100 => (0x38, true),
        102 => (0x47, true),
        103 => (0x48, true),
        104 => (0x49, true),
        105 => (0x4b, true),
        106 => (0x4d, true),
        107 => (0x4f, true),
        108 => (0x50, true),
        109 => (0x51, true),
        110 => (0x52, true),
        111 => (0x53, true),
        125 => (0x5b, true),
        126 => (0x5c, true),
        127 => (0x5d, true),
        183..=193 => (code - 183 + 0x64, false),
        194 => (0x76, false),
        _ => return None,
    })
}

const MODS: [(u8, u16, bool); 4] = [(1, 0x1d, false), (2, 0x2a, false), (4, 0x38, false), (8, 0x5b, true)];

/// Turns the phone's input into Windows', and knows what is held down.
pub struct Hands {
    monitor: Monitor,
    keys: Vec<(u16, bool)>,
    buttons: Vec<u8>,
}

impl Hands {
    pub fn new(monitor: Monitor) -> Self {
        Self { monitor, keys: Vec::new(), buttons: Vec::new() }
    }

    pub fn apply(&mut self, events: Vec<Input>) {
        let acts = self.acts(events);
        send(&acts);
    }

    /// Lets go of everything the phone holds.
    pub fn release(&mut self) {
        let acts = self.released();
        send(&acts);
    }

    fn released(&mut self) -> Vec<Act> {
        let keys = std::mem::take(&mut self.keys).into_iter().rev().map(|(code, extended)| Act::Scan { code, extended, down: false });
        let buttons = std::mem::take(&mut self.buttons);
        keys.chain(buttons.into_iter().map(|b| Act::Button(b, false))).collect()
    }

    fn acts(&mut self, events: Vec<Input>) -> Vec<Act> {
        let mut out = Vec::new();
        for e in events {
            match e {
                Input::Move { dx, dy } => {
                    let px = |d: i16| (f64::from(d) * self.monitor.scale).round() as i32;
                    out.push(Act::By(px(dx), px(dy)));
                }
                Input::MoveTo { x, y } => {
                    let at = |p: u16, size: i32| (f64::from(p) / 65_535.0 * f64::from((size - 1).max(0))).round() as i32;
                    out.push(Act::To(self.monitor.x + at(x, self.monitor.width), self.monitor.y + at(y, self.monitor.height)));
                }
                Input::Button(b, press) => {
                    let b = match b {
                        Button::Left => 0,
                        Button::Right => 1,
                        Button::Middle => 2,
                    };
                    if press != Press::Up {
                        out.push(Act::Button(b, true));
                    }
                    if press != Press::Down {
                        out.push(Act::Button(b, false));
                    }
                    self.buttons.retain(|h| *h != b);
                    if press == Press::Down {
                        self.buttons.push(b);
                    }
                }
                Input::Scroll { dx, dy } => {
                    if dy != 0 {
                        out.push(Act::Wheel { across: false, amount: -i32::from(dy) });
                    }
                    if dx != 0 {
                        out.push(Act::Wheel { across: true, amount: i32::from(dx) });
                    }
                }
                Input::Key { code, press, mods } => {
                    let Some(key) = scan_code(code) else { continue };
                    let scan = |(code, extended), down| Act::Scan { code, extended, down };
                    // One that is held already stays held.
                    let around: Vec<_> = MODS.iter().filter(|m| mods & m.0 != 0).map(|m| (m.1, m.2)).filter(|m| !self.keys.contains(m)).collect();
                    if press == Press::Tap {
                        out.extend(around.iter().map(|m| scan(*m, true)));
                        out.extend([scan(key, true), scan(key, false)]);
                        out.extend(around.iter().rev().map(|m| scan(*m, false)));
                    } else {
                        out.push(scan(key, press == Press::Down));
                    }
                    if press != Press::Down {
                        self.keys.retain(|k| *k != key);
                    } else if !self.keys.contains(&key) {
                        self.keys.push(key);
                    }
                }
                Input::Text(t) => {
                    for c in t.chars() {
                        match c {
                            '\n' => out.extend([Act::Virtual(0x0d, true), Act::Virtual(0x0d, false)]),
                            '\t' => out.extend([Act::Virtual(0x09, true), Act::Virtual(0x09, false)]),
                            c if c.is_control() => {}
                            c => out.extend(c.encode_utf16(&mut [0; 2]).iter().flat_map(|u| [Act::Unit(*u, true), Act::Unit(*u, false)])),
                        }
                    }
                }
                Input::Media(k) => {
                    let v = match k {
                        MediaKey::PlayPause => 0xb3,
                        MediaKey::Next => 0xb0,
                        MediaKey::Previous => 0xb1,
                        MediaKey::VolumeUp => 0xaf,
                        MediaKey::VolumeDown => 0xae,
                        MediaKey::Mute => 0xad,
                        MediaKey::Stop => 0xb2,
                    };
                    out.extend([Act::Virtual(v, true), Act::Virtual(v, false)]);
                }
                Input::Lock => out.push(Act::Lock),
            }
        }
        out
    }
}

impl Drop for Hands {
    fn drop(&mut self) {
        self.release();
    }
}

/// The picture's size: the longer side at most `edge`, never larger than the monitor.
fn picture_size(m: &Monitor, edge: u16) -> (i32, i32) {
    let f = (f64::from(edge) / f64::from(m.width.max(m.height).max(1))).min(1.0);
    let side = |v: i32| ((f64::from(v) * f).round() as i32).max(1);
    (side(m.width), side(m.height))
}

pub struct Picture {
    pub width: u16,
    pub height: u16,
    pub jpeg: Vec<u8>,
}

/// Takes pictures of one monitor. `None` while Windows shows a screen that belongs to nobody (UAC, lock).
pub struct Eye {
    monitor: Monitor,
    last: Option<u64>,
}

impl Eye {
    pub fn new(monitor: Monitor) -> Self {
        Self { monitor, last: None }
    }

    /// `None` also when nothing changed, unless `anyway`.
    pub fn look(&mut self, edge: u16, quality: u8, anyway: bool) -> Option<Picture> {
        let (w, h) = picture_size(&self.monitor, edge);
        let pixels = grab(&self.monitor, w, h)?;
        let print = {
            use std::hash::Hasher;
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            hasher.write(&pixels);
            hasher.finish()
        };
        if !anyway && self.last == Some(print) {
            return None;
        }
        let (width, height) = (u16::try_from(w).ok()?, u16::try_from(h).ok()?);
        let mut jpeg = Vec::new();
        jpeg_encoder::Encoder::new(&mut jpeg, quality.clamp(20, 95)).encode(&pixels, width, height, jpeg_encoder::ColorType::Bgra).ok()?;
        self.last = Some(print);
        Some(Picture { width, height, jpeg })
    }
}

#[cfg(windows)]
mod imp {
    use super::Act;
    use crate::winmgmt::Monitor;
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC, ReleaseDC, SelectObject, SetBrushOrgEx, SetStretchBltMode, StretchBlt, BITMAPINFO,
        BITMAPINFOHEADER, DIB_RGB_COLORS, HALFTONE, SRCCOPY,
    };
    use windows_sys::Win32::System::RemoteDesktop::{WTSFreeMemory, WTSQuerySessionInformationW, WTSSessionInfoEx, WTSINFOEXW, WTS_CURRENT_SESSION};
    use windows_sys::Win32::System::Shutdown::LockWorkStation;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DrawIconEx, GetCursorInfo, GetCursorPos, GetIconInfo, GetSystemMetrics, CURSORINFO, CURSOR_SHOWING, DI_NORMAL, ICONINFO, SM_CXCURSOR, SM_CXVIRTUALSCREEN, SM_CYCURSOR,
        SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    };

    fn mouse(dx: i32, dy: i32, data: i32, flags: u32) -> INPUT {
        INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dy, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
    }

    fn key(vk: u16, scan: u16, flags: u32, down: bool) -> INPUT {
        let flags = flags | if down { 0 } else { KEYEVENTF_KEYUP };
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
    }

    pub fn send(acts: &[Act]) {
        // SAFETY: plain queries; SendInput gets an array of its own size.
        unsafe {
            let [left, top, width, height] = [SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN].map(|m| GetSystemMetrics(m));
            let (width, height) = (width.max(2), height.max(2));
            let mut p = POINT { x: 0, y: 0 };
            GetCursorPos(&mut p);
            let mut inputs = Vec::with_capacity(acts.len());
            for a in acts {
                match *a {
                    Act::To(..) | Act::By(..) => {
                        let (x, y) = match *a {
                            Act::By(dx, dy) => (p.x + dx, p.y + dy),
                            Act::To(x, y) => (x, y),
                            _ => continue,
                        };
                        p = POINT { x: x.clamp(left, left + width - 1), y: y.clamp(top, top + height - 1) };
                        // Whole pixels, without the pointer speed of Windows: 65536 parts of the desktop, met in the pixel's middle.
                        let part = |v: i32, size: i32| ((i64::from(v) * 65_536 + 32_768) / i64::from(size)) as i32;
                        inputs.push(mouse(part(p.x - left, width), part(p.y - top, height), 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK));
                    }
                    Act::Button(b, down) => {
                        // Windows turns them round itself for left-handed users; the phone means the main button.
                        let b = if GetSystemMetrics(windows_sys::Win32::UI::WindowsAndMessaging::SM_SWAPBUTTON) != 0 && b < 2 { 1 - b } else { b };
                        inputs.push(mouse(
                            0,
                            0,
                            0,
                            match (b, down) {
                                (0, true) => MOUSEEVENTF_LEFTDOWN,
                                (0, false) => MOUSEEVENTF_LEFTUP,
                                (1, true) => MOUSEEVENTF_RIGHTDOWN,
                                (1, false) => MOUSEEVENTF_RIGHTUP,
                                (_, true) => MOUSEEVENTF_MIDDLEDOWN,
                                (_, false) => MOUSEEVENTF_MIDDLEUP,
                            },
                        ));
                    }
                    Act::Wheel { across, amount } => inputs.push(mouse(0, 0, amount, if across { MOUSEEVENTF_HWHEEL } else { MOUSEEVENTF_WHEEL })),
                    Act::Scan { code, extended, down } => inputs.push(key(0, code, KEYEVENTF_SCANCODE | if extended { KEYEVENTF_EXTENDEDKEY } else { 0 }, down)),
                    Act::Unit(u, down) => inputs.push(key(0, u, KEYEVENTF_UNICODE, down)),
                    Act::Virtual(v, down) => inputs.push(key(v, 0, 0, down)),
                    Act::Lock => {
                        LockWorkStation();
                    }
                }
            }
            if !inputs.is_empty() {
                SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32);
            }
        }
    }

    /// BGRA, top line first.
    pub fn grab(m: &Monitor, w: i32, h: i32) -> Option<Vec<u8>> {
        // SAFETY: every handle is checked and given back; `bits` holds w*h*4 bytes until DeleteObject.
        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            if screen.is_null() {
                return None;
            }
            let dc = CreateCompatibleDC(screen);
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..std::mem::zeroed() };
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            let mut out = None;
            if !dc.is_null() && !bitmap.is_null() && !bits.is_null() {
                let old = SelectObject(dc, bitmap);
                let copied = if (w, h) == (m.width, m.height) {
                    BitBlt(dc, 0, 0, w, h, screen, m.x, m.y, SRCCOPY)
                } else {
                    SetStretchBltMode(dc, HALFTONE);
                    SetBrushOrgEx(dc, 0, 0, std::ptr::null_mut());
                    StretchBlt(dc, 0, 0, w, h, screen, m.x, m.y, m.width, m.height, SRCCOPY)
                };
                if copied != 0 {
                    pointer(dc, m, f64::from(w) / f64::from(m.width));
                    GdiFlush();
                    out = Some(std::slice::from_raw_parts(bits as *const u8, w as usize * h as usize * 4).to_vec());
                }
                SelectObject(dc, old);
            }
            if !bitmap.is_null() {
                DeleteObject(bitmap);
            }
            if !dc.is_null() {
                DeleteDC(dc);
            }
            ReleaseDC(std::ptr::null_mut(), screen);
            out
        }
    }

    /// Windows leaves the pointer out of the picture.
    unsafe fn pointer(dc: windows_sys::Win32::Graphics::Gdi::HDC, m: &Monitor, f: f64) {
        // SAFETY: as in `grab`; the bitmaps GetIconInfo makes are deleted.
        unsafe {
            let mut c: CURSORINFO = std::mem::zeroed();
            c.cbSize = std::mem::size_of::<CURSORINFO>() as u32;
            if GetCursorInfo(&mut c) == 0 || c.flags & CURSOR_SHOWING == 0 {
                return;
            }
            let mut i: ICONINFO = std::mem::zeroed();
            if GetIconInfo(c.hCursor, &mut i) == 0 {
                return;
            }
            for b in [i.hbmMask, i.hbmColor] {
                if !b.is_null() {
                    DeleteObject(b);
                }
            }
            let at = |v: i32, hot: u32, origin: i32| (f64::from(v - hot as i32 - origin) * f).round() as i32;
            let side = |metric| ((f64::from(GetSystemMetrics(metric)) * f).round() as i32).max(8);
            DrawIconEx(dc, at(c.ptScreenPos.x, i.xHotspot, m.x), at(c.ptScreenPos.y, i.yHotspot, m.y), c.hCursor, side(SM_CXCURSOR), side(SM_CYCURSOR), 0, std::ptr::null_mut(), DI_NORMAL);
        }
    }

    /// Whether this user's session is locked. When Windows does not say: yes.
    pub fn is_locked() -> bool {
        // SAFETY: the buffer is checked for its size and given back.
        unsafe {
            let (mut p, mut n) = (std::ptr::null_mut(), 0u32);
            if WTSQuerySessionInformationW(std::ptr::null_mut(), WTS_CURRENT_SESSION, WTSSessionInfoEx, &mut p, &mut n) == 0 || p.is_null() {
                return true;
            }
            let locked = n as usize >= std::mem::size_of::<WTSINFOEXW>() && {
                let info = &*(p as *const WTSINFOEXW);
                // WTS_SESSIONSTATE_LOCK is 0.
                info.Level == 1 && info.Data.WTSInfoExLevel1.SessionFlags == 0
            };
            WTSFreeMemory(p as _);
            locked
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::Act;
    use crate::winmgmt::Monitor;
    pub fn send(_: &[Act]) {}
    pub fn grab(_: &Monitor, _: i32, _: i32) -> Option<Vec<u8>> {
        None
    }
    pub fn is_locked() -> bool {
        false
    }
}

pub use imp::is_locked;
use imp::{grab, send};

#[cfg(test)]
mod tests {
    use super::*;

    fn hands() -> Hands {
        Hands::new(Monitor { x: -1920, y: 100, width: 1920, height: 1080, work_x: -1920, work_y: 100, work_width: 1920, work_height: 1040, scale: 1.5, primary: false })
    }

    /// Never through `apply`: a test must not move the developer's mouse.
    fn acts(h: &mut Hands, e: Input) -> Vec<Act> {
        h.acts(vec![e])
    }

    #[test]
    fn the_pointer_stays_on_the_shared_monitor() {
        let mut h = hands();
        assert_eq!(acts(&mut h, Input::MoveTo { x: 0, y: 0 }), [Act::To(-1920, 100)]);
        assert_eq!(acts(&mut h, Input::MoveTo { x: 65_535, y: 65_535 }), [Act::To(-1, 1179)]);
        assert_eq!(acts(&mut h, Input::Move { dx: 10, dy: -4 }), [Act::By(15, -6)]);
        assert_eq!(acts(&mut h, Input::Scroll { dx: 0, dy: 120 }), [Act::Wheel { across: false, amount: -120 }], "Windows counts up as positive");
    }

    #[test]
    fn a_shortcut_holds_its_keys_around_the_tap() {
        let mut h = hands();
        let s = |code, extended, down| Act::Scan { code, extended, down };
        assert_eq!(
            acts(&mut h, Input::Key { code: 46, press: Press::Tap, mods: 1 | 8 }),
            [s(0x1d, false, true), s(0x5b, true, true), s(46, false, true), s(46, false, false), s(0x5b, true, false), s(0x1d, false, false)]
        );
        // Ctrl is held by hand: it stays held.
        acts(&mut h, Input::Key { code: 29, press: Press::Down, mods: 0 });
        assert_eq!(acts(&mut h, Input::Key { code: 105, press: Press::Tap, mods: 1 }), [s(0x4b, true, true), s(0x4b, true, false)]);
        assert!(acts(&mut h, Input::Key { code: 240, press: Press::Tap, mods: 1 }).is_empty(), "no such key here: no Ctrl either");
        h.released();
    }

    #[test]
    fn what_is_held_is_let_go() {
        let mut h = hands();
        acts(&mut h, Input::Button(Button::Left, Press::Down));
        acts(&mut h, Input::Key { code: 42, press: Press::Down, mods: 0 });
        acts(&mut h, Input::Button(Button::Right, Press::Tap));
        assert_eq!(h.released(), [Act::Scan { code: 42, extended: false, down: false }, Act::Button(0, false)]);
        assert!(h.released().is_empty());
    }

    #[test]
    fn text_is_typed_as_it_is() {
        let mut h = hands();
        assert_eq!(acts(&mut h, Input::Text("é\n\u{7}".into())), [Act::Unit(0xe9, true), Act::Unit(0xe9, false), Act::Virtual(0x0d, true), Act::Virtual(0x0d, false)]);
        assert_eq!(acts(&mut h, Input::Text("😀".into())).len(), 4, "both halves");
    }

    #[test]
    fn pictures_are_never_larger_than_asked() {
        let m = &hands().monitor;
        assert_eq!((picture_size(m, 960), picture_size(m, 2560)), ((960, 540), (1920, 1080)));
    }

    /// Needs a desktop; looks at it, keeps nothing.
    #[cfg(windows)]
    #[test]
    #[ignore = "reads this PC's screen"]
    fn takes_a_picture_fast_enough() {
        let m = crate::pcmode::in_order(crate::winmgmt::monitors()).remove(0);
        let mut eye = Eye::new(m);
        let t = std::time::Instant::now();
        let n = 20;
        let size: usize = (0..n).map(|_| eye.look(1600, 60, true).expect("a picture").jpeg.len()).sum();
        println!("{} ms, {} KB a picture", t.elapsed().as_millis() / n, size / 1024 / n as usize);
        assert!(!is_locked());
    }
}

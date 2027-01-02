//! The alert and call pop-ups: small windows that never take the focus, are on no taskbar and in no Alt+Tab list,
//! and are left out of screenshots, screen sharing and Recall (SECURITY-WINDOWS 6.2).

use super::layout::{self, Rect};
use super::{ActionKind, Card, Colors, Corner};
use crate::proc::wide;
use std::cell::RefCell;
use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen, CreateRoundRectRgn, CreateSolidBrush, DeleteDC,
    DeleteObject, DrawTextW, EndPaint, FillRect, GetDC, GetMonitorInfoW, GetSysColor, GetTextExtentPoint32W, InvalidateRect, MonitorFromWindow,
    ReleaseDC, RoundRect, SelectObject, SetBkMode, SetTextColor, SetWindowRgn, CLEARTYPE_QUALITY, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT,
    COLOR_WINDOW, COLOR_WINDOWTEXT, DT_CALCRECT, DT_CENTER, DT_EDITCONTROL, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
    DT_WORDBREAK, HDC, HFONT, MONITORINFO, MONITOR_DEFAULTTOPRIMARY, PAINTSTRUCT, PS_SOLID, SRCCOPY, SYS_COLOR_INDEX, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Accessibility::{NotifyWinEvent, HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetForegroundWindow, GetWindowLongPtrW, KillTimer, LoadCursorW, PostMessageW, RegisterClassW,
    SetCursor, SetTimer, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW, EVENT_SYSTEM_ALERT,
    GWLP_USERDATA, HWND_TOPMOST, IDC_ARROW, IDC_HAND, MA_NOACTIVATE, OBJID_WINDOW, SPI_GETHIGHCONTRAST, SWP_NOACTIVATE, SW_HIDE,
    SW_SHOWNOACTIVATE, WDA_EXCLUDEFROMCAPTURE, WM_ERASEBKGND, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NCDESTROY, WM_PAINT,
    WM_SETCURSOR, WM_TIMER, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

/// Not in windows-sys: sent by `TrackMouseEvent`.
const WM_MOUSELEAVE: u32 = 0x02A3;
const CLASS: &str = "ConduitOverlay";
/// To the shell window: wparam = this pop-up, lparam = the action's number, or [`TIMED_OUT`].
pub const WM_OVERLAY: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 2;
pub const TIMED_OUT: isize = -1;
const MOST: usize = 4;
const AFTER_HOVER_MS: u32 = 3000;

const WIDTH: i32 = 368;
const PAD: i32 = 16;
const BUTTON: i32 = 32;
const CROSS: i32 = 28;

fn px(v: i32, scale: f64) -> i32 {
    (f64::from(v) * scale).round() as i32
}

fn rgb(c: u32) -> COLORREF {
    (c & 0xFF) << 16 | c & 0xFF00 | c >> 16 & 0xFF
}

struct Fonts {
    label: HFONT,
    title: HFONT,
    body: HFONT,
}

impl Fonts {
    fn new(scale: f64) -> Self {
        let face = wide("Segoe UI");
        // SAFETY: `face` ends in 0.
        let font = |size, weight| unsafe { CreateFontW(-px(size, scale), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, CLEARTYPE_QUALITY.into(), 0, face.as_ptr()) };
        Self { label: font(12, 600), title: font(15, 600), body: font(13, 400) }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        for f in [self.label, self.title, self.body] {
            // SAFETY: ours, and no longer selected anywhere.
            unsafe { DeleteObject(f) };
        }
    }
}

/// What the window's procedure needs; owned by the window.
struct View {
    card: Card,
    owner: isize,
    scale: f64,
    fonts: Fonts,
    /// Each action and where it is.
    hits: Vec<Rect>,
    hot: Option<usize>,
    tracking: bool,
    texts: [Rect; 3],
}

/// Text height at `width`, at most `lines`.
unsafe fn height(dc: HDC, font: HFONT, text: &str, width: i32, lines: i32) -> i32 {
    if text.is_empty() {
        return 0;
    }
    let old = SelectObject(dc, font);
    let mut one = RECT { left: 0, top: 0, right: width, bottom: 0 };
    let probe = wide("Ág");
    DrawTextW(dc, probe.as_ptr(), -1, &mut one, DT_CALCRECT | DT_NOPREFIX | DT_SINGLELINE);
    let line = one.bottom;
    let mut r = RECT { left: 0, top: 0, right: width, bottom: 0 };
    let w = wide(text);
    DrawTextW(dc, w.as_ptr(), -1, &mut r, DT_CALCRECT | DT_NOPREFIX | DT_WORDBREAK | DT_EDITCONTROL);
    SelectObject(dc, old);
    r.bottom.min(line * lines)
}

unsafe fn text_width(dc: HDC, font: HFONT, text: &str) -> i32 {
    let old = SelectObject(dc, font);
    let w: Vec<u16> = text.encode_utf16().collect();
    let mut s = SIZE { cx: 0, cy: 0 };
    GetTextExtentPoint32W(dc, w.as_ptr(), w.len() as i32, &mut s);
    SelectObject(dc, old);
    s.cx
}

impl View {
    fn new(card: Card, owner: isize, scale: f64) -> Self {
        Self { card, owner, scale, fonts: Fonts::new(scale), hits: Vec::new(), hot: None, tracking: false, texts: Default::default() }
    }

    /// Places everything and returns the window's size.
    fn arrange(&mut self) -> (i32, i32) {
        let p = |v| px(v, self.scale);
        let (w, pad) = (p(WIDTH), p(PAD));
        let inner = w - 2 * pad;
        // SAFETY: the screen's DC, released below; the fonts are live.
        unsafe {
            let dc = GetDC(std::ptr::null_mut());
            let cross = self.card.actions.iter().any(|a| a.kind == ActionKind::Dismiss);
            let mut y = p(14);
            let mut row = |font, text: &str, width, lines, gap| {
                let h = height(dc, font, text, width, lines);
                let r = Rect { x: pad, y, w: width, h };
                y += if h > 0 { h + gap } else { 0 };
                r
            };
            self.texts = [
                row(self.fonts.label, &self.card.app, inner - if cross { p(CROSS) } else { 0 }, 1, p(6)),
                row(self.fonts.title, &self.card.title, inner, 2, p(2)),
                row(self.fonts.body, &self.card.body, inner, 3, p(4)),
            ];
            let mut x = pad;
            let mut buttons = false;
            self.hits = self
                .card
                .actions
                .iter()
                .map(|a| {
                    if a.kind == ActionKind::Dismiss {
                        return Rect { x: w - p(10) - p(CROSS), y: p(8), w: p(CROSS), h: p(CROSS) };
                    }
                    let bw = (text_width(dc, self.fonts.label, &a.label) + p(28)).min(inner);
                    if buttons && x + bw > w - pad {
                        x = pad;
                        y += p(BUTTON) + p(8);
                    }
                    let r = Rect { x, y: y + p(8), w: bw, h: p(BUTTON) };
                    x += bw + p(8);
                    buttons = true;
                    r
                })
                .collect();
            if buttons {
                y += p(8) + p(BUTTON);
            }
            ReleaseDC(std::ptr::null_mut(), dc);
            (w, y + p(14))
        }
    }

    unsafe fn paint(&self, dc: HDC, w: i32, h: i32) {
        let c = high_contrast().unwrap_or(self.card.colors);
        let fill = CreateSolidBrush(rgb(c.surface));
        FillRect(dc, &RECT { left: 0, top: 0, right: w, bottom: h }, fill);
        SetBkMode(dc, TRANSPARENT as _);
        let text = |font, r: Rect, s: &str, color, flags| {
            let old = SelectObject(dc, font);
            SetTextColor(dc, rgb(color));
            let t = wide(s);
            let mut r = RECT { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h };
            DrawTextW(dc, t.as_ptr(), -1, &mut r, flags | DT_NOPREFIX | DT_END_ELLIPSIS);
            SelectObject(dc, old);
        };
        let block = DT_WORDBREAK | DT_EDITCONTROL;
        text(self.fonts.label, self.texts[0], &self.card.app, c.muted, DT_SINGLELINE);
        text(self.fonts.title, self.texts[1], &self.card.title, c.text, block);
        text(self.fonts.body, self.texts[2], &self.card.body, c.muted, block);
        for (i, (a, r)) in self.card.actions.iter().zip(&self.hits).enumerate() {
            let hot = self.hot == Some(i);
            let center = DT_CENTER | DT_VCENTER | DT_SINGLELINE;
            if a.kind == ActionKind::Dismiss {
                text(self.fonts.title, *r, "\u{2715}", if hot { c.primary } else { c.muted }, center);
                continue;
            }
            let (back, front) = if a.kind == ActionKind::Primary { (c.primary, c.on_primary) } else { (c.secondary, c.on_secondary) };
            // A hovered button gets an edge instead of another colour, so the text stays readable.
            let pen = CreatePen(PS_SOLID, px(2, self.scale), rgb(if hot { c.text } else { back }));
            let brush = CreateSolidBrush(rgb(back));
            let (old_pen, old_brush) = (SelectObject(dc, pen), SelectObject(dc, brush));
            RoundRect(dc, r.x, r.y, r.x + r.w, r.y + r.h, r.h, r.h);
            SelectObject(dc, old_pen);
            SelectObject(dc, old_brush);
            DeleteObject(pen);
            DeleteObject(brush);
            text(self.fonts.label, *r, &a.label, front, center);
        }
        DeleteObject(fill);
    }
}

/// The system's own colours while a high-contrast theme is on.
fn high_contrast() -> Option<Colors> {
    // SAFETY: a zeroed struct with its size set, as documented; GetSysColor only reads.
    unsafe {
        let mut hc: HIGHCONTRASTW = std::mem::zeroed();
        hc.cbSize = std::mem::size_of::<HIGHCONTRASTW>() as u32;
        if SystemParametersInfoW(SPI_GETHIGHCONTRAST, hc.cbSize, (&mut hc as *mut HIGHCONTRASTW).cast(), 0) == 0 || hc.dwFlags & HCF_HIGHCONTRASTON == 0 {
            return None;
        }
        let sys = |i: SYS_COLOR_INDEX| rgb(GetSysColor(i));
        let (back, text, mark, on_mark) = (sys(COLOR_WINDOW), sys(COLOR_WINDOWTEXT), sys(COLOR_HIGHLIGHT), sys(COLOR_HIGHLIGHTTEXT));
        Some(Colors { surface: back, text, muted: text, primary: mark, on_primary: on_mark, secondary: mark, on_secondary: on_mark, outline: text })
    }
}

fn with<R>(hwnd: HWND, f: impl FnOnce(&mut View) -> R) -> Option<R> {
    // SAFETY: the pointer is the Box that `show` stored; it is freed in WM_NCDESTROY only, on this same thread.
    let cell = unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>).as_ref() }?;
    cell.try_borrow_mut().ok().map(|mut v| f(&mut v))
}

fn point(lparam: LPARAM) -> (i32, i32) {
    (i32::from(lparam as i16), i32::from((lparam >> 16) as i16))
}

fn hit(v: &View, lparam: LPARAM) -> Option<usize> {
    let (x, y) = point(lparam);
    v.hits.iter().position(|r| r.has(x, y))
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut r: RECT = std::mem::zeroed();
            windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut r);
            let mem = CreateCompatibleDC(dc);
            let bmp = CreateCompatibleBitmap(dc, r.right, r.bottom);
            let old = SelectObject(mem, bmp);
            with(hwnd, |v| v.paint(mem, r.right, r.bottom));
            BitBlt(dc, 0, 0, r.right, r.bottom, mem, 0, 0, SRCCOPY);
            SelectObject(mem, old);
            DeleteObject(bmp);
            DeleteDC(mem);
            EndPaint(hwnd, &ps);
            return 0;
        }
        WM_MOUSEMOVE => {
            let start = with(hwnd, |v| {
                let now = hit(v, lparam);
                if now != v.hot {
                    v.hot = now;
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                !std::mem::replace(&mut v.tracking, true)
            });
            if start == Some(true) {
                // It does not disappear under the pointer.
                KillTimer(hwnd, 1);
                let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                TrackMouseEvent(&mut t);
            }
        }
        WM_MOUSELEAVE => {
            let timed = with(hwnd, |v| {
                (v.tracking, v.hot) = (false, None);
                v.card.timeout_ms.is_some()
            });
            InvalidateRect(hwnd, std::ptr::null(), 0);
            if timed == Some(true) {
                SetTimer(hwnd, 1, AFTER_HOVER_MS, None);
            }
        }
        WM_SETCURSOR => {
            let hand = with(hwnd, |v| v.hot.is_some()).unwrap_or(false);
            SetCursor(LoadCursorW(std::ptr::null_mut(), if hand { IDC_HAND } else { IDC_ARROW }));
            return 1;
        }
        WM_LBUTTONUP => {
            // Beside the buttons means "open", if the card has that.
            let to = with(hwnd, |v| hit(v, lparam).or_else(|| v.card.actions.iter().position(|a| a.id == "open")).map(|i| (v.owner, i)));
            if let Some(Some((owner, i))) = to {
                PostMessageW(owner as HWND, WM_OVERLAY, hwnd as WPARAM, i as LPARAM);
            }
            return 0;
        }
        WM_TIMER => {
            KillTimer(hwnd, 1);
            if let Some(owner) = with(hwnd, |v| v.owner) {
                PostMessageW(owner as HWND, WM_OVERLAY, hwnd as WPARAM, TIMED_OUT);
            }
            return 0;
        }
        WM_NCDESTROY => {
            let p = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut RefCell<View>;
            if !p.is_null() {
                drop(Box::from_raw(p));
            }
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

struct Open {
    hwnd: isize,
    id: String,
    corner: Corner,
}

/// The pop-ups on the screen, newest first.
#[derive(Default)]
pub struct Overlays {
    open: Vec<Open>,
}

impl Overlays {
    pub fn has(&self, id: &str) -> bool {
        self.open.iter().any(|o| o.id == id)
    }

    /// Shows `card`, in place of an older one with its id.
    pub fn show(&mut self, owner: isize, card: Card) -> bool {
        let place = self.open.iter().position(|o| o.id == card.id);
        let (id, corner, timeout) = (card.id.clone(), card.corner, card.timeout_ms);
        let (work, scale) = monitor();
        let mut view = View::new(card, owner, scale);
        let size = view.arrange();
        // SAFETY: window calls of the shell thread; the Box goes to the window, which frees it in WM_NCDESTROY.
        unsafe {
            let class = wide(CLASS);
            let module = GetModuleHandleW(std::ptr::null());
            let wc = WNDCLASSW { lpfnWndProc: Some(procedure), hInstance: module, lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
            RegisterClassW(&wc);
            // The name is the same for every alert: any program can read window names.
            let name = wide("Conduit alert");
            let ex = WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
            let hwnd = CreateWindowExW(ex, class.as_ptr(), name.as_ptr(), WS_POPUP, work.x, work.y, size.0, size.1, std::ptr::null_mut(), std::ptr::null_mut(), module, std::ptr::null());
            if hwnd.is_null() {
                return false;
            }
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(Box::new(RefCell::new(view))) as isize);
            SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
            // Round corners: Windows 11 draws them (attribute 33, value 2), older ones cut the window.
            let round = 2u32;
            if DwmSetWindowAttribute(hwnd, 33, (&round as *const u32).cast(), 4) != 0 {
                let r = px(20, scale);
                SetWindowRgn(hwnd, CreateRoundRectRgn(0, 0, size.0 + 1, size.1 + 1, r, r), 0);
            }
            let new = Open { hwnd: hwnd as isize, id, corner };
            match place {
                Some(i) => {
                    let old = std::mem::replace(&mut self.open[i], new);
                    DestroyWindow(old.hwnd as HWND);
                }
                None => self.open.insert(0, new),
            }
            while self.open.len() > MOST {
                if let Some(o) = self.open.pop() {
                    DestroyWindow(o.hwnd as HWND);
                }
            }
            self.arrange();
            if let Some(ms) = timeout {
                SetTimer(hwnd, 1, ms.max(1000), None);
            }
            NotifyWinEvent(EVENT_SYSTEM_ALERT, hwnd, OBJID_WINDOW, 0);
        }
        true
    }

    /// Puts all of them where they belong: after a change, and when the monitors changed.
    pub fn arrange(&self) {
        let (work, scale) = monitor();
        for corner in [Corner::TopRight, Corner::BottomRight, Corner::TopCenter] {
            let here: Vec<HWND> = self.open.iter().filter(|o| o.corner == corner).map(|o| o.hwnd as HWND).collect();
            let sizes: Vec<(i32, i32)> = here
                .iter()
                .map(|h| {
                    with(*h, |v| {
                        if v.scale != scale {
                            (v.scale, v.fonts) = (scale, Fonts::new(scale));
                        }
                        v.arrange()
                    })
                    .unwrap_or_default()
                })
                .collect();
            for (h, at) in here.iter().zip(layout::stack(work, corner, &sizes, px(16, scale), px(10, scale))) {
                // SAFETY: live windows of this thread.
                unsafe {
                    match at {
                        Some(r) => {
                            SetWindowPos(*h, HWND_TOPMOST, r.x, r.y, r.w, r.h, SWP_NOACTIVATE);
                            ShowWindow(*h, SW_SHOWNOACTIVATE);
                            InvalidateRect(*h, std::ptr::null(), 0);
                        }
                        None => {
                            ShowWindow(*h, SW_HIDE);
                        }
                    }
                }
            }
        }
    }

    /// The card's id and the clicked action's.
    pub fn clicked(&self, hwnd: isize, action: usize) -> Option<(String, String)> {
        let o = self.open.iter().find(|o| o.hwnd == hwnd)?;
        let action = with(hwnd as HWND, |v| v.card.actions.get(action).map(|a| a.id.clone()))??;
        Some((o.id.clone(), action))
    }

    pub fn close(&mut self, which: impl Fn(&str, isize) -> bool) {
        let (gone, stay): (Vec<Open>, Vec<Open>) = std::mem::take(&mut self.open).into_iter().partition(|o| which(&o.id, o.hwnd));
        self.open = stay;
        for o in &gone {
            // SAFETY: ours, on this thread.
            unsafe { DestroyWindow(o.hwnd as HWND) };
        }
        if !gone.is_empty() {
            self.arrange();
        }
    }

    #[cfg(test)]
    pub fn first(&self) -> Option<isize> {
        self.open.first().map(|o| o.hwnd)
    }
}

/// Work area and scale of the monitor the user works on.
fn monitor() -> (Rect, f64) {
    // SAFETY: read-only queries; the struct's size is set.
    unsafe {
        let m = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(m, &mut info);
        let (mut x, mut y) = (96, 96);
        GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y);
        let r = info.rcWork;
        (Rect { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top }, f64::from(x) / 96.0)
    }
}

#[cfg(test)]
pub fn scale_for_tests() -> f64 {
    monitor().1
}

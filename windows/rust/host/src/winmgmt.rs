//! Window management for PC Mode / App Windows: monitors and the top-level windows of another
//! process (scrcpy). Win32 `SetWindowPos` on Windows; EWMH over X11 / XWayland on Linux
//! (`linux_x11`). Every function is a no-op (empty / false) elsewhere. Window handles cross the
//! bridge as i64.

#[derive(Debug, Clone, PartialEq)]
pub struct Monitor {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    /// Work area (excludes the Windows taskbar).
    pub work_x: i32,
    pub work_y: i32,
    pub work_width: i32,
    pub work_height: i32,
    /// DPI scale (1.0 = 96 dpi).
    pub scale: f64,
    pub primary: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProcWindow {
    pub hwnd: i64,
    pub pid: u32,
    pub title: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub visible: bool,
    pub minimized: bool,
    pub foreground: bool,
}

#[cfg(windows)]
mod imp {
    use super::{Monitor, ProcWindow};
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetForegroundWindow, GetWindow, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
        GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, PostMessageW, SetForegroundWindow, SetWindowPos,
        ShowWindow, GW_OWNER, HWND_NOTOPMOST, HWND_TOPMOST, MONITORINFOF_PRIMARY, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SWP_NOZORDER, SW_MINIMIZE, SW_RESTORE, SW_SHOW, WM_CLOSE,
    };

    fn h(hwnd: i64) -> HWND {
        hwnd as isize as HWND
    }

    pub fn monitors() -> Vec<Monitor> {
        unsafe extern "system" fn visit(m: HMONITOR, _: HDC, _: *mut RECT, lparam: LPARAM) -> BOOL {
            // SAFETY: EnumDisplayMonitors passes a valid HMONITOR; lparam is the Vec below.
            unsafe {
                let out = &mut *(lparam as *mut Vec<Monitor>);
                let mut info: MONITORINFO = std::mem::zeroed();
                info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
                if GetMonitorInfoW(m, &mut info) != 0 {
                    let (mut dx, mut dy) = (96u32, 96u32);
                    let scale = if GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) == 0 { dx as f64 / 96.0 } else { 1.0 };
                    let r = info.rcMonitor;
                    let w = info.rcWork;
                    out.push(Monitor {
                        x: r.left,
                        y: r.top,
                        width: r.right - r.left,
                        height: r.bottom - r.top,
                        work_x: w.left,
                        work_y: w.top,
                        work_width: w.right - w.left,
                        work_height: w.bottom - w.top,
                        scale,
                        primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
                    });
                }
            }
            1
        }
        let mut out: Vec<Monitor> = Vec::new();
        // SAFETY: `visit` only uses lparam as `out`, which outlives the call.
        unsafe {
            EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(visit), &mut out as *mut Vec<Monitor> as LPARAM);
        }
        out
    }

    fn describe(hwnd: HWND, pid: u32, fg: HWND) -> ProcWindow {
        // SAFETY: read-only queries on a live HWND from EnumWindows.
        unsafe {
            let mut r: RECT = std::mem::zeroed();
            GetWindowRect(hwnd, &mut r);
            let len = GetWindowTextLengthW(hwnd).max(0) as usize;
            let mut buf = vec![0u16; len + 1];
            let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
            ProcWindow {
                hwnd: hwnd as isize as i64,
                pid,
                title: String::from_utf16_lossy(&buf[..n.min(len)]),
                x: r.left,
                y: r.top,
                width: r.right - r.left,
                height: r.bottom - r.top,
                visible: IsWindowVisible(hwnd) != 0,
                minimized: IsIconic(hwnd) != 0,
                foreground: hwnd == fg,
            }
        }
    }

    pub fn windows_of(pids: &[u32]) -> Vec<ProcWindow> {
        struct Ctx<'a> {
            pids: &'a [u32],
            fg: HWND,
            out: Vec<ProcWindow>,
        }
        unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> BOOL {
            // SAFETY: valid HWND from EnumWindows; lparam is the Ctx below.
            unsafe {
                let ctx = &mut *(lparam as *mut Ctx);
                let mut pid = 0u32;
                GetWindowThreadProcessId(hwnd, &mut pid);
                // Top-level, unowned windows only (skips tooltips and helper windows).
                if ctx.pids.contains(&pid) && GetWindow(hwnd, GW_OWNER).is_null() {
                    ctx.out.push(describe(hwnd, pid, ctx.fg));
                }
            }
            1
        }
        // SAFETY: plain query.
        let fg = unsafe { GetForegroundWindow() };
        let mut ctx = Ctx { pids, fg, out: Vec::new() };
        // SAFETY: `visit` only uses lparam as `ctx`, which outlives the call.
        unsafe {
            EnumWindows(Some(visit), &mut ctx as *mut Ctx as LPARAM);
        }
        ctx.out
    }

    pub fn alive(hwnd: i64) -> bool {
        // SAFETY: IsWindow accepts any value.
        unsafe { IsWindow(h(hwnd)) != 0 }
    }

    pub fn set_rect(hwnd: i64, x: i32, y: i32, w: i32, hgt: i32, activate: bool) -> bool {
        if !alive(hwnd) {
            return false;
        }
        let flags = SWP_NOZORDER | if activate { 0 } else { SWP_NOACTIVATE };
        // SAFETY: checked live HWND.
        unsafe {
            if IsIconic(h(hwnd)) != 0 {
                ShowWindow(h(hwnd), SW_RESTORE);
            }
            SetWindowPos(h(hwnd), std::ptr::null_mut(), x, y, w, hgt, flags) != 0
        }
    }

    pub fn focus(hwnd: i64) -> bool {
        if !alive(hwnd) {
            return false;
        }
        // SAFETY: checked live HWND.
        unsafe {
            if IsIconic(h(hwnd)) != 0 {
                ShowWindow(h(hwnd), SW_RESTORE);
            } else {
                ShowWindow(h(hwnd), SW_SHOW);
            }
            SetForegroundWindow(h(hwnd)) != 0
        }
    }

    pub fn minimize(hwnd: i64) -> bool {
        // SAFETY: ShowWindow on a checked live HWND.
        alive(hwnd) && unsafe { ShowWindow(h(hwnd), SW_MINIMIZE) } >= 0
    }

    pub fn close(hwnd: i64) -> bool {
        // SAFETY: posts WM_CLOSE (the app may still refuse) to a checked live HWND.
        alive(hwnd) && unsafe { PostMessageW(h(hwnd), WM_CLOSE, 0 as WPARAM, 0) } != 0
    }

    pub fn set_topmost(hwnd: i64, topmost: bool) -> bool {
        if !alive(hwnd) {
            return false;
        }
        let after = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
        // SAFETY: z-order change only, on a checked live HWND.
        unsafe { SetWindowPos(h(hwnd), after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) != 0 }
    }
}

#[cfg(target_os = "linux")]
mod imp {
    pub use crate::linux_x11::{alive, close, focus, minimize, monitors, set_rect, set_topmost, windows_of};
}

#[cfg(not(any(windows, target_os = "linux")))]
mod imp {
    use super::{Monitor, ProcWindow};
    pub fn monitors() -> Vec<Monitor> {
        Vec::new()
    }
    pub fn windows_of(_: &[u32]) -> Vec<ProcWindow> {
        Vec::new()
    }
    pub fn alive(_: i64) -> bool {
        false
    }
    pub fn set_rect(_: i64, _: i32, _: i32, _: i32, _: i32, _: bool) -> bool {
        false
    }
    pub fn focus(_: i64) -> bool {
        false
    }
    pub fn minimize(_: i64) -> bool {
        false
    }
    pub fn close(_: i64) -> bool {
        false
    }
    pub fn set_topmost(_: i64, _: bool) -> bool {
        false
    }
}

pub use imp::*;

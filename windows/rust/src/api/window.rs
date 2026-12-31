//! Window styling for the toast host (see `conduit_host::window`).

/// Makes this process's windows non-activating tool windows (Windows only; 0 elsewhere).
#[flutter_rust_bridge::frb(sync)]
pub fn make_toast_window_non_activating() -> u32 {
    u32::try_from(conduit_host::window::make_own_windows_non_activating()).unwrap_or(u32::MAX)
}

/// Makes this process's windows tool windows that can still take focus: the PC Mode taskbar
/// host (no taskbar button, not in Alt+Tab). Windows only; 0 elsewhere.
#[flutter_rust_bridge::frb(sync)]
pub fn make_pcmode_window_tool_window() -> u32 {
    u32::try_from(conduit_host::window::style_own_windows(false)).unwrap_or(u32::MAX)
}

/// A display; pixel coordinates (physical), work area excludes the Windows taskbar.
pub struct MonitorInfo {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub work_x: i32,
    pub work_y: i32,
    pub work_width: i32,
    pub work_height: i32,
    pub scale: f64,
    pub primary: bool,
}

/// A top-level window of another process (e.g. scrcpy).
pub struct ExternalWindow {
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

/// Every display (Windows; empty elsewhere).
#[flutter_rust_bridge::frb(sync)]
pub fn list_monitors() -> Vec<MonitorInfo> {
    conduit_host::winmgmt::monitors()
        .into_iter()
        .map(|m| MonitorInfo {
            x: m.x,
            y: m.y,
            width: m.width,
            height: m.height,
            work_x: m.work_x,
            work_y: m.work_y,
            work_width: m.work_width,
            work_height: m.work_height,
            scale: m.scale,
            primary: m.primary,
        })
        .collect()
}

/// Unowned top-level windows of the given process ids (Windows; empty elsewhere).
#[flutter_rust_bridge::frb(sync)]
pub fn windows_of_processes(pids: Vec<u32>) -> Vec<ExternalWindow> {
    conduit_host::winmgmt::windows_of(&pids)
        .into_iter()
        .map(|w| ExternalWindow {
            hwnd: w.hwnd,
            pid: w.pid,
            title: w.title,
            x: w.x,
            y: w.y,
            width: w.width,
            height: w.height,
            visible: w.visible,
            minimized: w.minimized,
            foreground: w.foreground,
        })
        .collect()
}

#[flutter_rust_bridge::frb(sync)]
pub fn window_alive(hwnd: i64) -> bool {
    conduit_host::winmgmt::alive(hwnd)
}

/// Moves/resizes (physical pixels); restores a minimized window first.
#[flutter_rust_bridge::frb(sync)]
pub fn window_set_rect(hwnd: i64, x: i32, y: i32, width: i32, height: i32, activate: bool) -> bool {
    conduit_host::winmgmt::set_rect(hwnd, x, y, width, height, activate)
}

#[flutter_rust_bridge::frb(sync)]
pub fn window_focus(hwnd: i64) -> bool {
    conduit_host::winmgmt::focus(hwnd)
}

#[flutter_rust_bridge::frb(sync)]
pub fn window_minimize(hwnd: i64) -> bool {
    conduit_host::winmgmt::minimize(hwnd)
}

/// Asks the window to close (WM_CLOSE).
#[flutter_rust_bridge::frb(sync)]
pub fn window_close(hwnd: i64) -> bool {
    conduit_host::winmgmt::close(hwnd)
}

#[flutter_rust_bridge::frb(sync)]
pub fn window_set_topmost(hwnd: i64, topmost: bool) -> bool {
    conduit_host::winmgmt::set_topmost(hwnd, topmost)
}

/// The desktop wallpaper file (Windows; None elsewhere or for a solid colour).
#[flutter_rust_bridge::frb(sync)]
pub fn desktop_wallpaper_path() -> Option<String> {
    conduit_host::host::desktop_wallpaper_path()
}

//! Window styling the Flutter window plugins don't expose.

/// Makes this process's top-level windows non-activating tool windows (Windows): clicking a toast
/// never steals focus from the app you're typing in, and it has no taskbar button, like the Mac
/// app's non-activating NSPanel. Returns how many windows were changed; 0 on macOS.
pub fn make_own_windows_non_activating() -> usize {
    style_own_windows(true)
}

/// Makes this process's top-level windows tool windows (no taskbar button, not in Alt+Tab) that
/// still take focus when clicked or focused on purpose: the PC Mode taskbar host, whose popovers
/// hold a search field. With `no_activate` they also never take focus (toasts).
pub fn style_own_windows(no_activate: bool) -> usize {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
        use windows_sys::Win32::System::Threading::GetCurrentProcessId;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            EnumWindows, GetWindowLongPtrW, GetWindowThreadProcessId, SetWindowLongPtrW, GWL_EXSTYLE, WS_EX_APPWINDOW,
            WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        };

        struct Visit {
            count: usize,
            add: isize,
        }

        unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> BOOL {
            // SAFETY: called by EnumWindows with a valid HWND; `lparam` is the `&mut Visit` below.
            unsafe {
                let v = &mut *(lparam as *mut Visit);
                let mut pid = 0u32;
                GetWindowThreadProcessId(hwnd, &mut pid);
                if pid == GetCurrentProcessId() {
                    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                    let want = (ex | v.add) & !(WS_EX_APPWINDOW as isize);
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, want);
                    v.count += 1;
                }
            }
            1
        }

        let add = if no_activate { (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) as isize } else { WS_EX_TOOLWINDOW as isize };
        let mut v = Visit { count: 0, add };
        // SAFETY: `visit` only dereferences `lparam` as the `Visit` that outlives this call.
        unsafe {
            EnumWindows(Some(visit), &mut v as *mut Visit as LPARAM);
        }
        v.count
    }
    // Linux: the runner sets the GTK hints (no focus, skip taskbar) before the window maps; this
    // re-asserts skip-taskbar and keeps toasts above other windows.
    #[cfg(target_os = "linux")]
    {
        crate::linux_x11::style_own_windows(no_activate)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = no_activate;
        0
    }
}

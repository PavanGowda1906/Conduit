//! Conduit in Explorer and on the taskbar: "Send to > Conduit", the jump list and the badge on the taskbar button. All for
//! this user only, and nothing of the phone in any of it.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Badge {
    #[default]
    None,
    Connected,
    Searching,
    Problem,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub id: String,
    pub label: String,
}

/// The file in the user's SendTo folder; its name is what Explorer shows.
pub const SEND_TO: &str = "Conduit.lnk";

/// 16x16 pixels, BGRA: a dot with a soft edge and a dark rim, so it can be seen on any taskbar.
fn dot((r, g, b): (u8, u8, u8)) -> Vec<u8> {
    let mut out = Vec::with_capacity(16 * 16 * 4);
    for y in 0..16 {
        for x in 0..16 {
            let d = ((x as f32 - 7.5).powi(2) + (y as f32 - 7.5).powi(2)).sqrt();
            let alpha = (7.5 - d).clamp(0.0, 1.0);
            let light = if d > 5.8 { 0.45 } else { 1.0 };
            out.extend([b, g, r].map(|c| (f32::from(c) * light) as u8));
            out.push((alpha * 255.0) as u8);
        }
    }
    out
}

#[cfg(windows)]
mod imp {
    use super::{dot, Badge, Task, SEND_TO};
    use crate::proc::wide;
    use std::path::{Path, PathBuf};
    use windows::core::{Interface, Result, GUID, HSTRING};
    use windows::Win32::Foundation::{HWND, PROPERTYKEY};
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::Common::{IObjectArray, IObjectCollection};
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    use windows::Win32::UI::Shell::{
        DestinationList, EnumerableObjectCollection, FOLDERID_SendTo, ICustomDestinationList, IShellLinkW, ITaskbarList3, SHGetKnownFolderPath, ShellLink,
        TaskbarList, KF_FLAG_DEFAULT,
    };
    use windows::Win32::UI::WindowsAndMessaging::HICON;
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateIcon, DestroyIcon, FindWindowExW, GetWindowThreadProcessId, IsWindowVisible};

    /// PKEY_Title.
    const TITLE: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xf29f85e0_4ff9_1068_ab91_08002b27b3d9), pid: 2 };

    /// These objects want a single-threaded apartment; the shell thread has none.
    fn apart<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Option<T> {
        std::thread::Builder::new()
            .name("conduit-explorer".into())
            .spawn(move || {
                // SAFETY: balanced below; everything made by `f` is gone by then.
                unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok().ok()?;
                let r = f();
                unsafe { CoUninitialize() };
                r.ok()
            })
            .ok()?
            .join()
            .ok()?
    }

    fn link(exe: &Path, arguments: &str) -> Result<IShellLinkW> {
        // SAFETY: COM runs on this thread; strings live for their calls.
        unsafe {
            let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            l.SetPath(&HSTRING::from(exe))?;
            l.SetArguments(&HSTRING::from(arguments))?;
            l.SetIconLocation(&HSTRING::from(exe), 0)?;
            Ok(l)
        }
    }

    pub fn set_jump_list(app_id: &str, tasks: Vec<Task>) -> bool {
        let app_id = HSTRING::from(app_id);
        let Ok(exe) = std::env::current_exe() else { return false };
        apart(move || {
            // SAFETY: as in `link`.
            unsafe {
                let list: ICustomDestinationList = CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER)?;
                if tasks.is_empty() {
                    return list.DeleteList(&app_id);
                }
                list.SetAppID(&app_id)?;
                let mut slots = 0;
                let _removed: IObjectArray = list.BeginList(&mut slots)?;
                let all: IObjectCollection = CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER)?;
                for t in &tasks {
                    let l = link(&exe, &format!("--task={}", t.id))?;
                    let store: IPropertyStore = l.cast()?;
                    store.SetValue(&TITLE, &PROPVARIANT::from(t.label.as_str()))?;
                    store.Commit()?;
                    all.AddObject(&l)?;
                }
                list.AddUserTasks(&all.cast::<IObjectArray>()?)?;
                list.CommitList()
            }
        })
        .is_some()
    }

    fn send_to_file() -> Option<PathBuf> {
        // SAFETY: the returned string is freed after it was copied.
        unsafe {
            let p = SHGetKnownFolderPath(&FOLDERID_SendTo, KF_FLAG_DEFAULT, None).ok()?;
            let dir = p.to_string().ok();
            windows::Win32::System::Com::CoTaskMemFree(Some(p.0.cast()));
            Some(PathBuf::from(dir?).join(SEND_TO))
        }
    }

    pub(super) fn write_link(file: PathBuf, exe: PathBuf) -> bool {
        apart(move || {
            let l = link(&exe, "--send-to")?;
            // SAFETY: as in `link`.
            unsafe {
                l.SetDescription(&HSTRING::from("Send files to the phone with Conduit"))?;
                l.cast::<IPersistFile>()?.Save(&HSTRING::from(file.as_path()), true)
            }
        })
        .is_some()
    }

    pub(super) fn target_of(file: PathBuf) -> Option<PathBuf> {
        apart(move || {
            let mut path = [0u16; 1024];
            // SAFETY: as in `link`; the buffer's length goes along.
            unsafe {
                let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
                l.cast::<IPersistFile>()?.Load(&HSTRING::from(file.as_path()), windows::Win32::System::Com::STGM_READ)?;
                l.GetPath(&mut path, std::ptr::null_mut(), 0)?;
            }
            Ok(PathBuf::from(String::from_utf16_lossy(&path[..path.iter().position(|c| *c == 0).unwrap_or(0)])))
        })
    }

    pub fn send_to_enabled() -> bool {
        let (Some(file), Ok(exe)) = (send_to_file(), std::env::current_exe()) else { return false };
        file.is_file() && target_of(file).is_some_and(|t| t.as_os_str().eq_ignore_ascii_case(exe.as_os_str()))
    }

    pub fn set_send_to(on: bool) -> bool {
        let Some(file) = send_to_file() else { return false };
        if on {
            return std::env::current_exe().is_ok_and(|exe| write_link(file, exe));
        }
        !file.exists() || std::fs::remove_file(file).is_ok()
    }

    /// Conduit's main window (`windows/runner`), when this process has one.
    pub fn main_window() -> Option<isize> {
        let (class, title) = (wide("FLUTTER_RUNNER_WIN32_WINDOW"), wide("Conduit"));
        let mut w = std::ptr::null_mut();
        loop {
            // SAFETY: both names end in 0; `w` is null or the last window found.
            w = unsafe { FindWindowExW(std::ptr::null_mut(), w, class.as_ptr(), title.as_ptr()) };
            if w.is_null() {
                return None;
            }
            let mut pid = 0;
            // SAFETY: plain queries.
            unsafe { GetWindowThreadProcessId(w, &mut pid) };
            if pid == unsafe { GetCurrentProcessId() } {
                return Some(w as isize);
            }
        }
    }

    pub fn is_visible(window: isize) -> bool {
        // SAFETY: a plain query, also for a window that is gone.
        unsafe { IsWindowVisible(window as *mut _) != 0 }
    }

    pub fn set_badge(window: isize, badge: Badge) -> bool {
        let (color, words) = match badge {
            Badge::None => (None, ""),
            Badge::Connected => (Some((0x3c, 0xc4, 0x6a)), "Connected"),
            Badge::Searching => (Some((0xf2, 0xb5, 0x2c)), "Looking for the phone"),
            Badge::Problem => (Some((0xe5, 0x48, 0x4d)), "Needs attention"),
        };
        apart(move || {
            // SAFETY: the icon's bits are complete (16x16, 32 and 1 bit); the taskbar copies the icon, ours is destroyed.
            unsafe {
                let bar: ITaskbarList3 = CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)?;
                bar.HrInit()?;
                let icon = color.map(|c| CreateIcon(std::ptr::null_mut(), 16, 16, 1, 32, [0u8; 32].as_ptr(), dot(c).as_ptr()));
                let done = bar.SetOverlayIcon(HWND(window as *mut _), HICON(icon.unwrap_or(std::ptr::null_mut()).cast()), &HSTRING::from(words));
                if let Some(i) = icon {
                    DestroyIcon(i);
                }
                done
            }
        })
        .is_some()
    }
}

#[cfg(windows)]
pub use imp::{is_visible, main_window, send_to_enabled, set_badge, set_jump_list, set_send_to};

#[cfg(not(windows))]
mod other {
    use super::{Badge, Task};
    pub fn set_jump_list(_: &str, _: Vec<Task>) -> bool {
        false
    }
    pub fn send_to_enabled() -> bool {
        false
    }
    pub fn set_send_to(_: bool) -> bool {
        false
    }
    pub fn main_window() -> Option<isize> {
        None
    }
    pub fn is_visible(_: isize) -> bool {
        false
    }
    pub fn set_badge(_: isize, _: Badge) -> bool {
        false
    }
}
#[cfg(not(windows))]
pub use other::*;

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    #[test]
    fn the_dot_is_round() {
        let d = dot((1, 2, 250));
        assert_eq!(d.len(), 16 * 16 * 4);
        assert_eq!((d[3], &d[(7 * 16 + 7) * 4..(7 * 16 + 7) * 4 + 4]), (0, &[250, 2, 1, 255][..]), "corner clear, centre full");
    }

    /// In a folder of its own, not in SendTo.
    #[test]
    fn a_link_finds_its_program_again() {
        let dir = TestDir::new("explorer");
        let exe = std::env::current_exe().expect("exe");
        let file = dir.path().join("Ünï code.lnk");
        assert!(imp::write_link(file.clone(), exe.clone()) && file.is_file());
        let target = imp::target_of(file).expect("target");
        assert!(target.as_os_str().eq_ignore_ascii_case(exe.as_os_str()), "{target:?}");
    }

    /// Under an app id of its own, which it removes again.
    #[test]
    fn a_jump_list_can_be_set_and_removed() {
        let id = format!("Conduit.Test.{}", std::process::id());
        let set = set_jump_list(&id, vec![Task { id: "open.home".into(), label: "Open".into() }]);
        assert!(set_jump_list(&id, vec![]) && set);
    }
}

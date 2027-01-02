//! "Start with Windows": one value of this user's `Run` key. Works without administrator rights.

/// The value's name; the uninstaller removes it too.
pub const NAME: &str = "Conduit";

#[cfg(windows)]
mod imp {
    use crate::proc::wide;
    use windows_sys::Win32::System::Registry::{RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ};

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    /// Where Task Manager and Settings keep "disabled".
    const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

    fn command() -> Option<String> {
        Some(format!("\"{}\"", std::env::current_exe().ok()?.to_str()?))
    }

    fn read(name: &str) -> Option<String> {
        let (key, name) = (wide(RUN), wide(name));
        let mut buf = [0u16; 1024];
        let mut size = std::mem::size_of_val(&buf) as u32;
        // SAFETY: both names end in 0 and `size` is the buffer's size in bytes.
        let ok = unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut size) } == 0;
        ok.then(|| String::from_utf16_lossy(&buf[..buf.iter().position(|c| *c == 0).unwrap_or(0)]))
    }

    fn switched_off_in_windows(name: &str) -> bool {
        let (key, name) = (wide(APPROVED), wide(name));
        let mut buf = [0u8; 12];
        let mut size = buf.len() as u32;
        // SAFETY: as above.
        let ok = unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_BINARY, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut size) } == 0;
        ok && buf[0] & 1 == 1
    }

    pub fn enabled(name: &str) -> bool {
        read(name).is_some_and(|v| Some(v) == command()) && !switched_off_in_windows(name)
    }

    pub fn set(name: &str, on: bool) -> bool {
        let Some(command) = command() else { return false };
        let now = read(name);
        let (key, name) = (wide(RUN), wide(name));
        if on {
            if now.as_ref() == Some(&command) {
                return true;
            }
            let value = wide(&command);
            // SAFETY: `value` is live for the call and its size in bytes includes the final 0.
            return unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_SZ, value.as_ptr().cast(), (value.len() * 2) as u32) } == 0;
        }
        // SAFETY: both names end in 0.
        now.is_none() || unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) } == 0
    }
}

/// Whether Windows will really start this copy of Conduit.
pub fn enabled(name: &str) -> bool {
    #[cfg(windows)]
    return imp::enabled(name);
    #[cfg(not(windows))]
    {
        let _ = name;
        false
    }
}

pub fn set(name: &str, on: bool) -> bool {
    #[cfg(windows)]
    return imp::set(name, on);
    #[cfg(not(windows))]
    {
        let _ = (name, on);
        false
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// Under a name of its own, which it removes again.
    #[test]
    fn on_and_off() {
        let name = format!("ConduitTest{}", std::process::id());
        assert!(!enabled(&name));
        let on = set(&name, true) && enabled(&name);
        let off = set(&name, false) && !enabled(&name) && set(&name, false);
        assert!(on && off);
    }
}

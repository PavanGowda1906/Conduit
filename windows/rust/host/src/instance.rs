//! Whether the Conduit app runs for this user. The phone has one control session: a second program of ours must not take it away.

/// The mutex that `windows/runner/main.cpp` holds while the app runs (`MutexName`).
#[cfg(windows)]
fn mutex_name() -> Option<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    // Aligned for TOKEN_USER; a SID has at most 68 bytes.
    let mut buf = [0u64; 32];
    // SAFETY: the buffer is larger than TOKEN_USER with the longest SID; handles and the string are freed.
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let mut size = 0;
        let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), std::mem::size_of_val(&buf) as u32, &mut size);
        CloseHandle(token);
        let mut text = std::ptr::null_mut();
        if ok == 0 || ConvertSidToStringSidW((*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text) == 0 {
            return None;
        }
        let len = (0..).take_while(|i| *text.add(*i) != 0).count();
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        Some(format!(r"Local\com.conduit.windows.workspace.{sid}"))
    }
}

pub fn app_runs() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
        let Some(name) = mutex_name() else { return false };
        // SAFETY: the name ends in 0; the handle is closed.
        unsafe {
            let h = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, crate::proc::wide(&name).as_ptr());
            if h.is_null() {
                return false;
            }
            CloseHandle(h);
            true
        }
    }
    #[cfg(not(windows))]
    false
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn the_name_has_the_users_id() {
        assert!(super::mutex_name().is_some_and(|n| n.starts_with(r"Local\com.conduit.windows.workspace.S-1-")));
        // Must match the runner.
        let runner = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../windows/runner/main.cpp")).expect("runner");
        assert!(runner.contains(r#"L"Local\\com.conduit.windows.workspace""#));
    }
}

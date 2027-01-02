//! Keeps this app's memory, which can hold phone content and keys, out of crash reports
//! (SECURITY-WINDOWS 3.3). Nothing calls this by itself: the app does, first thing at start.

/// Turns crash reports and dumps off for this process and the programs it starts, and asks
/// Windows Error Reporting to skip this program (per user, kept by Windows). Returns whether
/// every step worked. Does nothing outside Windows.
pub fn opt_out_of_crash_reports() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Diagnostics::Debug::{GetErrorMode, SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX};
        use windows_sys::Win32::System::ErrorReporting::{WerAddExcludedApplication, WerSetFlags, WER_FAULT_REPORTING_FLAG_NOHEAP};
        let exe = std::env::current_exe().ok().and_then(|p| p.file_name().map(|n| crate::proc::wide(&n.to_string_lossy())));
        // SAFETY: the first three take plain values; `name` is a NUL-terminated string that outlives the call.
        unsafe {
            SetErrorMode(GetErrorMode() | SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
            let flags = WerSetFlags(WER_FAULT_REPORTING_FLAG_NOHEAP) >= 0;
            let excluded = exe.is_some_and(|name| WerAddExcludedApplication(name.as_ptr(), 0) >= 0);
            flags && excluded
        }
    }
    #[cfg(not(windows))]
    true
}

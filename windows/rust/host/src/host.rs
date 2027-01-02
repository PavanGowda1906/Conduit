//! This computer's display name (sent to the phone when pairing).

/// `COMPUTERNAME` on Windows, the short host name elsewhere; "Conduit PC" if unknown.
pub fn computer_name() -> String {
    let raw = if cfg!(windows) {
        std::env::var("COMPUTERNAME").unwrap_or_default()
    } else {
        std::process::Command::new("hostname")
            .arg("-s")
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .unwrap_or_default()
    };
    sanitize(&raw)
}

/// Printable, trimmed, at most 64 characters.
pub fn sanitize(raw: &str) -> String {
    let s: String = raw.trim().chars().filter(|c| !c.is_control()).take(64).collect();
    if s.is_empty() { "Conduit PC".into() } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_names() {
        assert_eq!(sanitize("  DESKTOP-1A2B\n"), "DESKTOP-1A2B");
        assert_eq!(sanitize(""), "Conduit PC");
        assert_eq!(sanitize("\t\n"), "Conduit PC");
        assert_eq!(sanitize(&"x".repeat(100)).len(), 64);
    }
}

/// Path of the current desktop wallpaper (Windows `SPI_GETDESKWALLPAPER`); None when unset, a
/// solid colour, or on other platforms.
pub fn desktop_wallpaper_path() -> Option<String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETDESKWALLPAPER};
        let mut buf = [0u16; 1024];
        // SAFETY: the buffer and its length in wide chars are passed together.
        let ok = unsafe { SystemParametersInfoW(SPI_GETDESKWALLPAPER, buf.len() as u32, buf.as_mut_ptr().cast(), 0) };
        if ok == 0 {
            return None;
        }
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let path = String::from_utf16_lossy(&buf[..n]);
        if path.trim().is_empty() {
            None
        } else {
            Some(path)
        }
    }
    #[cfg(not(windows))]
    {
        None
    }
}

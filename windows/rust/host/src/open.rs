//! Opens a web link in the user's browser, after the user said so (SECURITY-WINDOWS 1.4). `explorer.exe` is not
//! used: it splits its arguments at commas.

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum OpenError {
    #[error("only http and https links can be opened")]
    NotALink,
    #[error("Windows did not open the link ({0})")]
    Refused(isize),
}

/// `http` or `https` with a host, no spaces, control or quote characters, at most 2048 bytes. Nothing else
/// reaches the shell, which would start programs for other schemes and for paths.
pub fn is_web_link(s: &str) -> bool {
    let rest = ["https://", "http://"].iter().find_map(|p| s.get(..p.len()).filter(|h| h.eq_ignore_ascii_case(p)).map(|_| &s[p.len()..]));
    let Some(rest) = rest else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let plain = |c: char| !c.is_whitespace() && !c.is_control() && !matches!(c, '"' | '<' | '>' | '\\');
    !host.is_empty() && s.len() <= 2048 && s.chars().all(plain)
}

/// Blocks until the browser was asked. Call it off the UI thread.
pub fn web_link(url: &str) -> Result<(), OpenError> {
    if !is_web_link(url) {
        return Err(OpenError::NotALink);
    }
    shell_open(url)
}

#[cfg(windows)]
fn shell_open(url: &str) -> Result<(), OpenError> {
    use windows_sys::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (verb, target) = (wide("open"), wide(url));
    // SAFETY: both strings end in 0 and live through the call; COM is closed only if this opened it.
    let code = unsafe {
        let com = CoInitializeEx(std::ptr::null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32) >= 0;
        let r = ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), target.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL);
        if com {
            CoUninitialize();
        }
        r as isize
    };
    if code > 32 { Ok(()) } else { Err(OpenError::Refused(code)) }
}

#[cfg(not(windows))]
fn shell_open(_: &str) -> Result<(), OpenError> {
    Err(OpenError::Refused(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_links_only() {
        for ok in ["https://example.com", "HTTP://example.com/a,b?c=1&d=2#e", "https://[::1]:8080/x"] {
            assert!(is_web_link(ok), "{ok}");
        }
        for bad in ["", "https://", "https:///x", "file:///C:/x.exe", r"C:\x.exe", "ms-settings:", "javascript:x", "https://a b", "https://a\"b", "https://a\n", "calc", r"https://a\b"] {
            assert!(!is_web_link(bad), "{bad}");
            assert_eq!(web_link(bad), Err(OpenError::NotALink));
        }
        assert!(!is_web_link(&format!("https://{}", "a".repeat(2050))));
    }
}

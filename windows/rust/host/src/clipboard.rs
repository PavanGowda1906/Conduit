//! The computer's clipboard for Clipboard Sync and Copy actions. Contents are never logged or
//! written to disk by Conduit.
//!
//! Every write is excluded from Windows cloud clipboard (an upload beyond the paired phone) and
//! from clipboard history (pinned history items persist on disk). Concealed writes (one-time
//! codes) are also hidden from clipboard monitors; on macOS they get the Concealed marker. On
//! Linux every write carries the `x-kde-passwordManagerHint` MIME type, which Klipper, GNOME
//! clipboard extensions and other managers honour by keeping it out of their history.
//!
//! Linux serves clipboard contents from the owning process, so one `Clipboard` lives for the whole
//! process (dropping it would empty the clipboard we just set).

/// Largest text handled (same limit as the Mac app).
pub const MAX_TEXT_BYTES: usize = 256 * 1024;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ClipError {
    #[error("clipboard unavailable: {0}")]
    Unavailable(String),
    #[error("clipboard text too large")]
    TooLarge,
}

#[cfg(not(target_os = "linux"))]
fn with_board<T>(f: impl FnOnce(&mut arboard::Clipboard) -> Result<T, ClipError>) -> Result<T, ClipError> {
    let mut b = arboard::Clipboard::new().map_err(|e| ClipError::Unavailable(e.to_string()))?;
    f(&mut b)
}

#[cfg(target_os = "linux")]
fn with_board<T>(f: impl FnOnce(&mut arboard::Clipboard) -> Result<T, ClipError>) -> Result<T, ClipError> {
    use std::sync::{Mutex, OnceLock};
    static BOARD: OnceLock<Mutex<Option<arboard::Clipboard>>> = OnceLock::new();
    let mut guard = BOARD
        .get_or_init(|| Mutex::new(None))
        .lock()
        .map_err(|_| ClipError::Unavailable("clipboard lock poisoned".into()))?;
    if guard.is_none() {
        *guard = Some(arboard::Clipboard::new().map_err(|e| ClipError::Unavailable(e.to_string()))?);
    }
    let b = guard.as_mut().ok_or_else(|| ClipError::Unavailable("no clipboard".into()))?;
    f(b)
}

/// Current text (`None` when the clipboard holds no text or more than [`MAX_TEXT_BYTES`]).
pub fn get_text() -> Result<Option<String>, ClipError> {
    with_board(|b| match b.get_text() {
        Ok(t) if t.len() <= MAX_TEXT_BYTES => Ok(Some(t)),
        Ok(_) => Ok(None),
        Err(arboard::Error::ContentNotAvailable) => Ok(None),
        Err(e) => Err(ClipError::Unavailable(e.to_string())),
    })
}

/// Writes text. `concealed` also hides it from clipboard monitors (one-time codes).
pub fn set_text(text: &str, concealed: bool) -> Result<(), ClipError> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(ClipError::TooLarge);
    }
    with_board(|b| {
        #[allow(unused_mut)]
        let mut set = b.set();
        #[cfg(windows)]
        {
            use arboard::SetExtWindows;
            set = set.exclude_from_cloud().exclude_from_history();
            if concealed {
                set = set.exclude_from_monitoring();
            }
        }
        #[cfg(target_os = "macos")]
        {
            use arboard::SetExtApple;
            if concealed {
                set = set.exclude_from_history();
            }
        }
        #[cfg(target_os = "linux")]
        {
            use arboard::SetExtLinux;
            let _ = concealed; // every write is already a "secret" for clipboard managers
            set = set.exclude_from_history();
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        let _ = concealed;
        set.text(text.to_string()).map_err(|e| ClipError::Unavailable(e.to_string()))
    })
}

/// A token that changes whenever the clipboard changes (Windows: the clipboard sequence number;
/// Linux: a counter kept by a background watcher, so this call never blocks the UI thread;
/// elsewhere: a hash of the current text, kept in memory only).
pub fn change_token() -> u64 {
    #[cfg(windows)]
    {
        // SAFETY: GetClipboardSequenceNumber takes no arguments and has no preconditions.
        u64::from(unsafe { windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber() })
    }
    #[cfg(target_os = "linux")]
    {
        crate::linux_desktop::clipboard_change_counter()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        get_text().ok().flatten().hash(&mut h);
        h.finish()
    }
}

/// The clipboard was written by a password manager or similar that asked not to be synced
/// (Windows `ExcludeClipboardContentFromMonitorProcessing` / `CanIncludeInClipboardHistory`;
/// Linux `x-kde-passwordManagerHint`, which Conduit's own writes also carry, so a copy from the
/// phone is never echoed back).
pub fn is_concealed() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::DataExchange::{IsClipboardFormatAvailable, RegisterClipboardFormatW};
        fn wide(s: &str) -> Vec<u16> {
            s.encode_utf16().chain(std::iter::once(0)).collect()
        }
        ["ExcludeClipboardContentFromMonitorProcessing", "CanIncludeInClipboardHistory", "Clipboard Viewer Ignore"]
            .iter()
            .any(|name| {
                let w = wide(name);
                // SAFETY: `w` is a NUL-terminated UTF-16 string that outlives both calls.
                unsafe {
                    let fmt = RegisterClipboardFormatW(w.as_ptr());
                    fmt != 0 && IsClipboardFormatAvailable(fmt) != 0
                }
            })
    }
    #[cfg(target_os = "linux")]
    {
        crate::linux_desktop::clipboard_is_secret()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        false
    }
}

/// Largest image handled (Mac: 8 MB PNG; RGBA here, so allow up to 64 MiB of pixels).
pub const MAX_IMAGE_RGBA_BYTES: usize = 64 * 1024 * 1024;

/// Writes an RGBA image (excluded from Windows cloud clipboard and history like text).
pub fn set_image(width: usize, height: usize, rgba: Vec<u8>) -> Result<(), ClipError> {
    if width == 0 || height == 0 || rgba.len() != width * height * 4 || rgba.len() > MAX_IMAGE_RGBA_BYTES {
        return Err(ClipError::TooLarge);
    }
    with_board(|b| {
        #[allow(unused_mut)]
        let mut set = b.set();
        #[cfg(windows)]
        {
            use arboard::SetExtWindows;
            set = set.exclude_from_cloud().exclude_from_history();
        }
        #[cfg(target_os = "linux")]
        {
            use arboard::SetExtLinux;
            set = set.exclude_from_history();
        }
        set.image(arboard::ImageData { width, height, bytes: std::borrow::Cow::Owned(rgba) })
            .map_err(|e| ClipError::Unavailable(e.to_string()))
    })
}

/// The clipboard image as (width, height, RGBA), or `None` when there is no image.
pub fn get_image() -> Result<Option<(usize, usize, Vec<u8>)>, ClipError> {
    with_board(|b| match b.get_image() {
        Ok(img) if img.bytes.len() <= MAX_IMAGE_RGBA_BYTES => Ok(Some((img.width, img.height, img.bytes.into_owned()))),
        Ok(_) => Ok(None),
        Err(arboard::Error::ContentNotAvailable) => Ok(None),
        Err(e) => Err(ClipError::Unavailable(e.to_string())),
    })
}

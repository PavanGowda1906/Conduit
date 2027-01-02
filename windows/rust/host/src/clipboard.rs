//! The computer's clipboard for Clipboard Sync and Copy actions. Contents are never logged or
//! written to disk by Conduit.
//!
//! On Windows every write, text or image, carries three formats that keep it out of clipboard
//! monitors, clipboard history (pinned items persist on disk) and the cloud clipboard. They are
//! set before the content and under the same clipboard lock, so nothing sees one without the
//! other; if they can't be set, nothing is written. arboard is not used for writing on Windows
//! because it leaves them out for images. On macOS concealed writes get the Concealed marker.
//!
//! Each write also carries a marker of its own, so [`clear_if_ours`] never
//! removes something the user copied.

use std::time::Duration;

/// Largest text handled (same limit as the Mac app).
pub const MAX_TEXT_BYTES: usize = 256 * 1024;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ClipError {
    #[error("clipboard unavailable: {0}")]
    Unavailable(String),
    #[error("clipboard text too large")]
    TooLarge,
}

fn board() -> Result<arboard::Clipboard, ClipError> {
    arboard::Clipboard::new().map_err(|e| ClipError::Unavailable(e.to_string()))
}

/// How long a one-time code stays on the clipboard.
pub const ONE_TIME_CODE_LIFETIME: Duration = Duration::from_secs(45);

/// What [`read_for_phone`] found.
#[derive(PartialEq, Eq)]
pub enum ForPhone {
    Text(String),
    /// No text.
    Nothing,
    /// The program that copied it asked not to have it shared, or we wrote it ourselves.
    Concealed,
    TooLarge,
}

/// Text that may be sent to the phone. Content and concealment are read under one lock, so a
/// password copied in between can't slip through.
pub fn read_for_phone(limit: usize) -> Result<ForPhone, ClipError> {
    #[cfg(windows)]
    {
        let clip = win::Open::new()?;
        if clip.is_concealed() {
            return Ok(ForPhone::Concealed);
        }
        Ok(match clip.text() {
            Some(t) if t.len() <= limit => ForPhone::Text(t),
            Some(_) => ForPhone::TooLarge,
            None => ForPhone::Nothing,
        })
    }
    #[cfg(not(windows))]
    Ok(match board()?.get_text() {
        Ok(t) if t.len() <= limit => ForPhone::Text(t),
        Ok(_) => ForPhone::TooLarge,
        Err(arboard::Error::ContentNotAvailable) => ForPhone::Nothing,
        Err(e) => return Err(ClipError::Unavailable(e.to_string())),
    })
}

/// Writes a one-time code (concealed) and removes it after 45 s if it is still there. When the
/// app quits earlier it must call [`clear_if_ours`].
pub fn set_one_time_code(code: &str) -> Result<(), ClipError> {
    set_code_for(code, ONE_TIME_CODE_LIFETIME).map(|_| ())
}

fn set_code_for(code: &str, lifetime: Duration) -> Result<std::thread::JoinHandle<()>, ClipError> {
    set_text(code, true)?;
    #[cfg(windows)]
    let marker = win::last_marker();
    std::thread::Builder::new()
        .name("conduit-clip-clear".into())
        .spawn(move || {
            std::thread::sleep(lifetime);
            #[cfg(windows)]
            let _ = win::clear_if(marker);
        })
        .map_err(|e| {
            // A code that would never be removed must not stay.
            let _ = clear_if_ours();
            ClipError::Unavailable(e.to_string())
        })
}

/// Empties the clipboard if it still holds our last write (on quit and on unpair).
/// Returns whether it did. Does nothing outside Windows.
pub fn clear_if_ours() -> Result<bool, ClipError> {
    #[cfg(windows)]
    {
        win::clear_if(win::last_marker())
    }
    #[cfg(not(windows))]
    Ok(false)
}

/// Current text (`None` when the clipboard holds no text or more than [`MAX_TEXT_BYTES`]).
pub fn get_text() -> Result<Option<String>, ClipError> {
    match board()?.get_text() {
        Ok(t) if t.len() <= MAX_TEXT_BYTES => Ok(Some(t)),
        Ok(_) => Ok(None),
        Err(arboard::Error::ContentNotAvailable) => Ok(None),
        Err(e) => Err(ClipError::Unavailable(e.to_string())),
    }
}

/// Writes text. `concealed` marks it as a secret (one-time codes): also for clipboard tools that
/// only know the older "Clipboard Viewer Ignore" marker.
pub fn set_text(text: &str, concealed: bool) -> Result<(), ClipError> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(ClipError::TooLarge);
    }
    #[cfg(windows)]
    {
        win::set_text(text, concealed)
    }
    #[cfg(not(windows))]
    {
        let mut b = board()?;
        #[allow(unused_mut)]
        let mut set = b.set();
        #[cfg(target_os = "macos")]
        if concealed {
            use arboard::SetExtApple;
            set = set.exclude_from_history();
        }
        #[cfg(not(target_os = "macos"))]
        let _ = concealed;
        set.text(text.to_string()).map_err(|e| ClipError::Unavailable(e.to_string()))
    }
}

/// A token that changes whenever the clipboard changes (Windows: the clipboard sequence number;
/// elsewhere: a hash of the current text, kept in memory only).
pub fn change_token() -> u64 {
    #[cfg(windows)]
    {
        // SAFETY: GetClipboardSequenceNumber takes no arguments and has no preconditions.
        u64::from(unsafe { windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber() })
    }
    #[cfg(not(windows))]
    {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        get_text().ok().flatten().hash(&mut h);
        h.finish()
    }
}

/// The clipboard was written by a password manager or similar that asked not to have it shared:
/// `ExcludeClipboardContentFromMonitorProcessing` or `Clipboard Viewer Ignore` is there, or one of
/// `CanIncludeInClipboardHistory` / `CanUploadToCloudClipboard` is 0. Our own writes count too.
pub fn is_concealed() -> bool {
    #[cfg(windows)]
    {
        // A clipboard that can't be opened to look counts as concealed.
        win::has_marker_format() || (win::has_switch_format() && win::Open::new().map_or(true, |c| c.is_concealed()))
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Largest image handled (Mac: 8 MB PNG; RGBA here, so allow up to 64 MiB of pixels).
pub const MAX_IMAGE_RGBA_BYTES: usize = 64 * 1024 * 1024;

/// Writes an RGBA image, kept out of history, cloud and monitors like text.
pub fn set_image(width: usize, height: usize, rgba: Vec<u8>) -> Result<(), ClipError> {
    let size = width.checked_mul(height).and_then(|p| p.checked_mul(4));
    if width == 0 || height == 0 || size != Some(rgba.len()) || rgba.len() > MAX_IMAGE_RGBA_BYTES {
        return Err(ClipError::TooLarge);
    }
    #[cfg(windows)]
    {
        win::set_image(width, height, &rgba)
    }
    #[cfg(not(windows))]
    board()?
        .set_image(arboard::ImageData { width, height, bytes: std::borrow::Cow::Owned(rgba) })
        .map_err(|e| ClipError::Unavailable(e.to_string()))
}

/// The clipboard image as (width, height, RGBA), or `None` when there is no image.
pub fn get_image() -> Result<Option<(usize, usize, Vec<u8>)>, ClipError> {
    #[cfg(windows)]
    if let Some(image) = win::bitmap(MAX_IMAGE_RGBA_BYTES)? {
        return Ok(Some(image));
    }
    match board()?.get_image() {
        Ok(img) if img.bytes.len() <= MAX_IMAGE_RGBA_BYTES => Ok(Some((img.width, img.height, img.bytes.into_owned()))),
        Ok(_) => Ok(None),
        Err(arboard::Error::ContentNotAvailable) => Ok(None),
        Err(e) => Err(ClipError::Unavailable(e.to_string())),
    }
}

#[cfg(windows)]
mod win {
    use super::ClipError;
    use crate::proc::wide;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Mutex, OnceLock};
    use std::time::Duration;
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW,
        SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
    use zeroize::{Zeroize, Zeroizing};

    pub const CF_UNICODETEXT: u32 = 13;
    const CF_DIBV5: u32 = 17;

    /// https://learn.microsoft.com/windows/win32/dataxchg/clipboard-formats
    pub struct Formats {
        pub no_monitors: u32,
        pub history: u32,
        pub cloud: u32,
        viewer_ignore: u32,
        marker: u32,
    }

    pub fn register(name: &str) -> u32 {
        let name = wide(name);
        // SAFETY: a NUL-terminated string that outlives the call.
        unsafe { RegisterClipboardFormatW(name.as_ptr()) }
    }

    pub fn formats() -> &'static Formats {
        static F: OnceLock<Formats> = OnceLock::new();
        F.get_or_init(|| Formats {
            no_monitors: register("ExcludeClipboardContentFromMonitorProcessing"),
            history: register("CanIncludeInClipboardHistory"),
            cloud: register("CanUploadToCloudClipboard"),
            viewer_ignore: register("Clipboard Viewer Ignore"),
            marker: register("com.conduit.windows.marker"),
        })
    }

    pub fn available(format: u32) -> bool {
        // SAFETY: any value is allowed; no lock needed.
        format != 0 && unsafe { IsClipboardFormatAvailable(format) } != 0
    }

    pub fn has_marker_format() -> bool {
        available(formats().no_monitors) || available(formats().viewer_ignore)
    }

    pub fn has_switch_format() -> bool {
        available(formats().history) || available(formats().cloud)
    }

    type Marker = [u8; 16];
    static LAST: Mutex<Option<Marker>> = Mutex::new(None);

    pub fn last_marker() -> Option<Marker> {
        *LAST.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Different for every write of every run.
    fn new_marker() -> Marker {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let nanos = std::time::UNIX_EPOCH.elapsed().map(|d| d.as_nanos() as u64).unwrap_or_default();
        let mut m = [0u8; 16];
        m[..4].copy_from_slice(&std::process::id().to_le_bytes());
        m[4..8].copy_from_slice(&COUNT.fetch_add(1, Ordering::Relaxed).to_le_bytes());
        m[8..].copy_from_slice(&nanos.to_le_bytes());
        m
    }

    /// The clipboard, locked for this thread until dropped.
    pub struct Open(std::marker::PhantomData<*const ()>);

    impl Drop for Open {
        fn drop(&mut self) {
            // SAFETY: opened by this thread in `new`.
            unsafe { CloseClipboard() };
        }
    }

    impl Open {
        /// Another program may hold the clipboard for a moment: tries for about 100 ms.
        pub fn new() -> Result<Self, ClipError> {
            for attempt in 0..10 {
                if attempt > 0 {
                    std::thread::sleep(Duration::from_millis(10));
                }
                // SAFETY: a null window ties the lock to this thread.
                if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                    return Ok(Self(std::marker::PhantomData));
                }
            }
            Err(ClipError::Unavailable("in use by another program".into()))
        }

        pub fn get(&self, format: u32) -> Option<Zeroizing<Vec<u8>>> {
            if !available(format) {
                return None;
            }
            // SAFETY: the clipboard is open; the block belongs to it and stays valid while it is.
            // Only used for formats that are memory blocks.
            unsafe {
                let block = GetClipboardData(format);
                if block.is_null() {
                    return None;
                }
                let data = GlobalLock(block);
                if data.is_null() {
                    return None;
                }
                let bytes = std::slice::from_raw_parts(data.cast::<u8>(), GlobalSize(block)).to_vec();
                GlobalUnlock(block);
                Some(Zeroizing::new(bytes))
            }
        }

        pub fn text(&self) -> Option<String> {
            let bytes = self.get(CF_UNICODETEXT)?;
            let units = Zeroizing::new(bytes.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect::<Vec<u16>>());
            let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
            Some(String::from_utf16_lossy(&units[..end]))
        }

        pub fn is_concealed(&self) -> bool {
            let switched_off = |f| available(f) && self.get(f).is_none_or(|v| v.iter().take(4).all(|b| *b == 0));
            has_marker_format() || switched_off(formats().history) || switched_off(formats().cloud)
        }

        pub fn empty(&self) -> Result<(), ClipError> {
            // SAFETY: the clipboard is open.
            if unsafe { EmptyClipboard() } == 0 {
                return Err(last_error());
            }
            Ok(())
        }

        pub fn put(&self, format: u32, bytes: &[u8]) -> Result<(), ClipError> {
            if format == 0 {
                return Err(ClipError::Unavailable("format not registered".into()));
            }
            // SAFETY: the block is ours until SetClipboardData succeeds, then the clipboard's; on
            // failure it is wiped and freed here.
            unsafe {
                let block = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
                if block.is_null() {
                    return Err(last_error());
                }
                let data = GlobalLock(block);
                if data.is_null() {
                    let e = last_error();
                    GlobalFree(block);
                    return Err(e);
                }
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), data.cast::<u8>(), bytes.len());
                GlobalUnlock(block);
                if SetClipboardData(format, block).is_null() {
                    let e = last_error();
                    let data = GlobalLock(block);
                    if !data.is_null() {
                        std::slice::from_raw_parts_mut(data.cast::<u8>(), bytes.len()).zeroize();
                        GlobalUnlock(block);
                    }
                    GlobalFree(block);
                    return Err(e);
                }
            }
            Ok(())
        }
    }

    fn last_error() -> ClipError {
        ClipError::Unavailable(format!("Windows error {}", std::io::Error::last_os_error().raw_os_error().unwrap_or(0)))
    }

    /// Replaces the clipboard: first what keeps it private, then the content.
    fn write(format: u32, content: &[u8], concealed: bool) -> Result<(), ClipError> {
        let f = formats();
        let marker = new_marker();
        let off = 0u32.to_le_bytes();
        let mut last = LAST.lock().unwrap_or_else(|p| p.into_inner());
        let clip = Open::new()?;
        clip.empty()?;
        let done = (|| {
            for no in [f.no_monitors, f.history, f.cloud] {
                clip.put(no, &off)?;
            }
            if concealed {
                clip.put(f.viewer_ignore, &off)?;
            }
            clip.put(f.marker, &marker)?;
            clip.put(format, content)
        })();
        match done {
            Ok(()) => *last = Some(marker),
            Err(_) => {
                let _ = clip.empty();
            }
        }
        done
    }

    pub fn set_text(text: &str, concealed: bool) -> Result<(), ClipError> {
        // Room for every unit up front, so growing leaves no copies behind.
        let mut bytes = Zeroizing::new(Vec::with_capacity(text.len() * 2 + 2));
        for unit in text.encode_utf16().chain(std::iter::once(0)) {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        write(CF_UNICODETEXT, &bytes, concealed)
    }

    /// Windows offers the older bitmap formats from this one by itself.
    pub fn set_image(width: usize, height: usize, rgba: &[u8]) -> Result<(), ClipError> {
        let dib = Zeroizing::new(crate::dib::encode(width, height, rgba).ok_or(ClipError::TooLarge)?);
        write(CF_DIBV5, &dib, false)
    }

    /// `None` when there is no bitmap that [`crate::dib`] can read, or a PNG is there as well.
    pub fn bitmap(max: usize) -> Result<Option<(usize, usize, Vec<u8>)>, ClipError> {
        if available(register("PNG")) || !available(CF_DIBV5) {
            return Ok(None);
        }
        let clip = Open::new()?;
        Ok(clip.get(CF_DIBV5).and_then(|dib| crate::dib::decode(&dib, max)))
    }

    /// Empties the clipboard if it holds the write with `marker`; checked under the lock.
    pub fn clear_if(marker: Option<Marker>) -> Result<bool, ClipError> {
        let Some(marker) = marker else { return Ok(false) };
        if !available(formats().marker) {
            return Ok(false);
        }
        let clip = Open::new()?;
        let ours = clip.get(formats().marker).is_some_and(|m| m.get(..16) == Some(&marker[..]));
        if ours {
            clip.empty()?;
        }
        Ok(ours)
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    const CHILD: &str = "CONDUIT_CLIPBOARD_TEST_CHILD";

    /// Every window station has a clipboard of its own, so on a new one this process can't see or
    /// change the clipboard of the person at the PC.
    fn use_a_private_clipboard() {
        use windows_sys::Win32::System::StationsAndDesktops::{CreateWindowStationW, GetProcessWindowStation, SetProcessWindowStation};
        const ALL_ACCESS: u32 = 0x000F_037F;
        // SAFETY: no name and default security; the handles are checked and kept until the process ends.
        unsafe {
            let before = GetProcessWindowStation();
            let station = CreateWindowStationW(std::ptr::null(), 0, ALL_ACCESS, std::ptr::null());
            assert!(!station.is_null(), "no window station: {}", std::io::Error::last_os_error());
            assert!(SetProcessWindowStation(station) != 0, "not switched: {}", std::io::Error::last_os_error());
            assert_ne!(GetProcessWindowStation(), before);
        }
    }

    fn assert_private(what: &str) {
        let clip = win::Open::new().expect("open");
        let f = win::formats();
        for format in [f.no_monitors, f.history, f.cloud] {
            let v = clip.get(format).unwrap_or_else(|| panic!("{what}: {} is missing", format));
            assert_eq!(v[..4], [0; 4], "{what}: {}", format);
        }
        assert!(clip.is_concealed(), "{what}");
    }

    /// Runs [`checks`] in a process of its own: a window station belongs to the whole process.
    #[test]
    fn writes_are_private_and_only_ours_are_cleared() {
        if std::env::var_os(CHILD).is_some() {
            use_a_private_clipboard();
            checks();
            println!("clipboard checks done");
            return;
        }
        let out = std::process::Command::new(std::env::current_exe().expect("test program"))
            .args(["clipboard::tests::writes_are_private_and_only_ours_are_cleared", "--exact", "--nocapture"])
            .env(CHILD, "1")
            .output()
            .expect("runs");
        let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success() && text.contains("clipboard checks done"), "{text}");
    }

    fn checks() {
        const TEXT: &str = "Conduit test ✓ 😀";
        set_text(TEXT, false).expect("text");
        assert_private("text");
        assert_eq!(get_text(), Ok(Some(TEXT.into())));
        assert!(is_concealed());
        assert!(read_for_phone(MAX_TEXT_BYTES).expect("read") == ForPhone::Concealed);

        let rgba: Vec<u8> = vec![255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 10, 20, 30, 255, 1, 2, 3, 255, 9, 8, 7, 255];
        let token = change_token();
        set_image(2, 3, rgba.clone()).expect("image");
        assert_private("image");
        assert_ne!(change_token(), token);
        assert!(get_image().expect("image") == Some((2, 3, rgba)));

        // A code goes away after its time, but not something newer.
        set_code_for("000000", Duration::from_millis(50)).expect("code").join().expect("timer");
        assert_eq!(get_text(), Ok(None));
        let timer = set_code_for("000000", Duration::from_millis(100)).expect("code");
        assert_private("code");
        set_text(TEXT, false).expect("newer text");
        timer.join().expect("timer");
        assert_eq!(get_text(), Ok(Some(TEXT.into())));

        assert_eq!(clear_if_ours(), Ok(true));
        assert_eq!(clear_if_ours(), Ok(false));

        // Ordinary content of another program: allowed in history, so allowed for the phone.
        {
            let clip = win::Open::new().expect("open");
            clip.empty().expect("empty");
            let utf16: Vec<u8> = "other\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
            clip.put(win::formats().history, &1u32.to_le_bytes()).expect("history");
            clip.put(win::CF_UNICODETEXT, &utf16).expect("text");
        }
        assert_eq!(clear_if_ours(), Ok(false));
        assert!(!is_concealed());
        assert!(read_for_phone(100).expect("read") == ForPhone::Text("other".into()));
        assert!(read_for_phone(4).expect("read") == ForPhone::TooLarge);
    }

    #[test]
    fn refuses_bad_sizes_before_touching_the_clipboard() {
        assert_eq!(set_text(&"x".repeat(MAX_TEXT_BYTES + 1), false), Err(ClipError::TooLarge));
        assert_eq!(set_image(0, 1, vec![]), Err(ClipError::TooLarge));
        assert_eq!(set_image(usize::MAX, 2, vec![0; 8]), Err(ClipError::TooLarge));
        assert_eq!(set_image(2, 2, vec![0; 15]), Err(ClipError::TooLarge));
    }
}

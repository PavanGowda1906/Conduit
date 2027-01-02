//! Files that arrive from the phone: where they land, under which name, and marked as coming from elsewhere
//! (SECURITY-WINDOWS 1.1, 1.3 and 1.5).
//!
//! The data is written beside its destination under a name of our own, gets the Mark-of-the-Web there, and
//! only then its real name, so there is no moment in which Windows would open it unmarked.

use crate::names::safe_file_name;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, thiserror::Error)]
pub enum ReceiveError {
    /// Not an absolute path, or a name that Windows would read differently.
    #[error("this file name cannot be used")]
    BadName,
    #[error("no folder to save to")]
    NoFolder,
    #[error("there are too many files with this name")]
    NameTaken,
    #[error("file: {0}")]
    Io(#[from] std::io::Error),
}

/// The name as it is, when Windows keeps it that way.
fn checked(target: &Path) -> Result<&Path, ReceiveError> {
    let name = target.file_name().and_then(|n| n.to_str()).ok_or(ReceiveError::BadName)?;
    let same = target.is_absolute() && safe_file_name(name, "") == name;
    same.then_some(target).ok_or(ReceiveError::BadName)
}

/// A file on its way. Dropped before [`Arriving::replace`] or [`Arriving::place`], it leaves nothing behind.
pub struct Arriving {
    part: PathBuf,
}

impl Arriving {
    fn beside(dir: &Path) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::UNIX_EPOCH.elapsed().map(|d| d.subsec_nanos()).unwrap_or(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        Self { part: dir.join(format!(".{:x}-{n:x}-{nanos:x}.conduit-part", std::process::id())) }
    }

    /// For the exact path the user picked.
    pub fn for_target(target: &Path) -> Result<Self, ReceiveError> {
        Ok(Self::beside(checked(target)?.parent().ok_or(ReceiveError::NoFolder)?))
    }

    /// For a file in `dir`, which is created.
    pub fn for_folder(dir: &Path) -> Result<Self, ReceiveError> {
        if !dir.is_absolute() {
            return Err(ReceiveError::NoFolder);
        }
        std::fs::create_dir_all(dir)?;
        Ok(Self::beside(dir))
    }

    /// Where the data goes. Does not exist yet.
    pub fn path(&self) -> &Path {
        &self.part
    }

    pub fn write_text(&self, text: &str) -> Result<(), ReceiveError> {
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&self.part)?;
        f.write_all(text.as_bytes())?;
        Ok(f.sync_all()?)
    }

    /// Gives it the name of `target`; the user agreed to replace what is there.
    pub fn replace(self, target: &Path) -> Result<(), ReceiveError> {
        mark(&self.part)?;
        Ok(std::fs::rename(&self.part, checked(target)?)?)
    }

    /// Gives it `name`, or "name (2)" and so on. Never replaces a file.
    pub fn place(self, dir: &Path, name: &str) -> Result<PathBuf, ReceiveError> {
        mark(&self.part)?;
        let name = safe_file_name(name, "Shared File");
        let (base, ext) = match name.rfind('.') {
            Some(i) if i > 0 => name.split_at(i),
            _ => (name.as_str(), ""),
        };
        for i in 1..1000 {
            let to = dir.join(if i == 1 { name.clone() } else { format!("{base} ({i}){ext}") });
            // Taking the name first: a rename alone would replace a file that appears in between.
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&to) {
                Ok(_) => {
                    return std::fs::rename(&self.part, &to).map(|()| to.clone()).map_err(|e| {
                        let _ = std::fs::remove_file(&to);
                        e.into()
                    })
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                // A folder of that name answers "access denied" on Windows.
                Err(_) if to.exists() => {}
                Err(e) => return Err(e.into()),
            }
        }
        Err(ReceiveError::NameTaken)
    }
}

impl Drop for Arriving {
    fn drop(&mut self) {
        // After the rename there is nothing under this name.
        let _ = std::fs::remove_file(&self.part);
    }
}

/// Mark-of-the-Web: SmartScreen and Office's Protected View look at it. Names neither phone nor user.
#[cfg(windows)]
fn mark(file: &Path) -> Result<(), ReceiveError> {
    /// What file systems without such streams (exFAT, FAT32, some network drives) answer.
    const NO_STREAMS: [i32; 4] = [1, 50, 87, 123];
    let mut stream = file.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    match std::fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n") {
        Err(e) if !e.raw_os_error().is_some_and(|c| NO_STREAMS.contains(&c)) => Err(e.into()),
        _ => Ok(()),
    }
}

#[cfg(not(windows))]
fn mark(_: &Path) -> Result<(), ReceiveError> {
    Ok(())
}

/// `Downloads\Conduit`, wherever this user keeps Downloads. Not created yet.
pub fn folder() -> Option<PathBuf> {
    known(Place::Downloads)
}

/// A new name in `Videos\Conduit` for a recording: `<name>.mp4`, or "name (2)" and so on. Creates the folder, not the file.
pub fn free_recording(name: &str) -> Result<PathBuf, ReceiveError> {
    free_in(&known(Place::Videos).ok_or(ReceiveError::NoFolder)?, name)
}

fn free_in(dir: &Path, name: &str) -> Result<PathBuf, ReceiveError> {
    std::fs::create_dir_all(dir)?;
    (1..1000)
        .map(|i| dir.join(safe_file_name(&if i == 1 { format!("{name}.mp4") } else { format!("{name} ({i}).mp4") }, "Recording.mp4")))
        .find(|p| !p.exists())
        .ok_or(ReceiveError::NameTaken)
}

#[derive(Clone, Copy)]
enum Place {
    Downloads,
    Videos,
}

fn known(place: Place) -> Option<PathBuf> {
    user_folder(place).filter(|d| d.is_absolute()).map(|d| d.join("Conduit"))
}

#[cfg(windows)]
fn user_folder(place: Place) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_Downloads, FOLDERID_Videos, SHGetKnownFolderPath};
    let id = match place {
        Place::Downloads => FOLDERID_Downloads,
        Place::Videos => FOLDERID_Videos,
    };
    let mut p: *mut u16 = std::ptr::null_mut();
    // SAFETY: `p` receives a string that ends in 0, or null; it is freed in every case, as documented.
    unsafe {
        let ok = SHGetKnownFolderPath(&id, 0, std::ptr::null_mut(), &mut p) == 0 && !p.is_null();
        let path = ok.then(|| {
            let len = (0..).take_while(|i| *p.add(*i) != 0).count();
            PathBuf::from(std::ffi::OsString::from_wide(std::slice::from_raw_parts(p, len)))
        });
        CoTaskMemFree(p.cast());
        path
    }
}

#[cfg(not(windows))]
fn user_folder(place: Place) -> Option<PathBuf> {
    let name = match place {
        Place::Downloads => "Downloads",
        Place::Videos => "Videos",
    };
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    fn arrived(dir: &Path, text: &str) -> Arriving {
        let a = Arriving::for_folder(dir).expect("folder");
        a.write_text(text).expect("write");
        a
    }

    fn files(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir).expect("dir").map(|e| e.expect("entry").file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    #[test]
    fn never_replaces_and_numbers_the_next_one() {
        let d = TestDir::new("received");
        for _ in 0..2 {
            arrived(d.path(), "x").place(d.path(), "a.txt").expect("placed");
        }
        std::fs::create_dir(d.path().join("b.txt")).expect("dir");
        arrived(d.path(), "x").place(d.path(), "b.txt").expect("placed");
        assert_eq!(files(d.path()), ["a (2).txt", "a.txt", "b (2).txt", "b.txt"]);
    }

    #[test]
    fn a_recording_gets_a_free_name() {
        let d = TestDir::new("recordings");
        let a = free_in(d.path(), "Phone: 12").expect("name");
        assert_eq!(a.parent(), Some(d.path()));
        assert!(!a.exists() && a.extension() == Some("mp4".as_ref()) && !a.to_string_lossy()[2..].contains(':'));
        std::fs::write(&a, "x").expect("write");
        assert_ne!(free_in(d.path(), "Phone: 12").expect("name"), a);
    }

    #[test]
    fn a_cancelled_one_leaves_nothing() {
        let d = TestDir::new("received-drop");
        drop(arrived(d.path(), "x"));
        assert!(files(d.path()).is_empty());
    }

    #[test]
    fn the_phone_chooses_no_folder_and_no_tricky_name() {
        let d = TestDir::new("received-names");
        let p = arrived(d.path(), "x").place(d.path(), r"..\..\run.exe.").expect("placed");
        assert_eq!(p, d.path().join("run.exe"));
        for bad in ["x.exe.", "a:b.txt", "NUL", "con.txt"] {
            assert!(matches!(Arriving::for_target(&d.path().join(bad)), Err(ReceiveError::BadName)), "{bad}");
        }
        assert!(Arriving::for_target(Path::new("relative.txt")).is_err());
    }

    #[test]
    fn replaces_only_what_the_user_picked() {
        let d = TestDir::new("received-replace");
        let to = d.path().join("a.txt");
        std::fs::write(&to, "old").expect("write");
        let a = Arriving::for_target(&to).expect("target");
        a.write_text("new").expect("write");
        a.replace(&to).expect("replace");
        assert_eq!(std::fs::read_to_string(&to).expect("read"), "new");
        assert_eq!(files(d.path()), ["a.txt"]);
    }

    #[cfg(windows)]
    #[test]
    fn carries_the_mark_of_the_web() {
        let d = TestDir::new("received-mark");
        let p = arrived(d.path(), "x").place(d.path(), "a.txt").expect("placed");
        let mut stream = p.into_os_string();
        stream.push(":Zone.Identifier");
        assert!(std::fs::read_to_string(stream).expect("mark").contains("ZoneId=3"));
        assert!(folder().is_some_and(|f| f.ends_with("Conduit")));
    }
}

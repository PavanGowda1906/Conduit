//! The pairing credentials: Windows Credential Manager (or the macOS Keychain for development).
//!
//! The entry is distinct from the Conduit Mac app's (`com.conduit.mac.session`), so developing
//! this app on a Mac never touches the Mac app's pairing.
//!
//! Payload (little-endian): magic `CNDW`, version `1`, then `u16 len + bytes` for: session key
//! (>= 16), peer id (UTF-8, non-empty), device name, last LAN host, USB serial. Empty = none.
//!
//! Entries: one `phone-<peer id>` per paired phone, and `active-phone` with the peer id of the one
//! in use. Earlier builds had one entry, `paired-device`; [`load`] moves it over.

use zeroize::Zeroizing;

pub const SERVICE: &str = "com.conduit.windows.session";
/// The entry of earlier builds.
pub const ACCOUNT: &str = "paired-device";
const MAGIC: &[u8; 4] = b"CNDW";
const VERSION: u8 = 1;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CredError {
    #[error("credential store: {0}")]
    Store(String),
    #[error("stored pairing is unreadable")]
    Corrupt,
    #[error("invalid credentials: {0}")]
    Invalid(&'static str),
}

/// Paired phone. `Debug` never prints the key.
#[derive(Clone, PartialEq, Eq)]
pub struct Credentials {
    pub session_key: Zeroizing<Vec<u8>>,
    pub peer_id: String,
    pub device_name: String,
    pub last_lan_host: Option<String>,
    /// adb serial of the phone, learnt when pairing over USB; pins every adb call to it.
    pub usb_serial: Option<String>,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("peer_id", &short_peer(&self.peer_id))
            .field("device_name", &self.device_name)
            .field("has_lan_host", &self.last_lan_host.is_some())
            .field("has_usb_serial", &self.usb_serial.is_some())
            .finish_non_exhaustive()
    }
}

/// `first8…last4`, as the Mac app shows it.
pub fn short_peer(peer: &str) -> String {
    let chars: Vec<char> = peer.chars().collect();
    if chars.len() <= 12 {
        return peer.to_string();
    }
    let head: String = chars[..8].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}…{tail}")
}

fn put(out: &mut Vec<u8>, field: &[u8]) -> Result<(), CredError> {
    let len = u16::try_from(field.len()).map_err(|_| CredError::Invalid("field too long"))?;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(field);
    Ok(())
}

fn take<'a>(buf: &mut &'a [u8]) -> Result<&'a [u8], CredError> {
    if buf.len() < 2 {
        return Err(CredError::Corrupt);
    }
    let len = usize::from(u16::from_le_bytes([buf[0], buf[1]]));
    if buf.len() < 2 + len {
        return Err(CredError::Corrupt);
    }
    let field = &buf[2..2 + len];
    *buf = &buf[2 + len..];
    Ok(field)
}

fn text(b: &[u8]) -> Result<String, CredError> {
    String::from_utf8(b.to_vec()).map_err(|_| CredError::Corrupt)
}

fn opt(s: String) -> Option<String> {
    if s.is_empty() { None } else { Some(s) }
}

impl Credentials {
    pub fn validate(&self) -> Result<(), CredError> {
        if self.session_key.len() < 16 {
            return Err(CredError::Invalid("session key shorter than 16 bytes"));
        }
        if self.peer_id.is_empty() {
            return Err(CredError::Invalid("empty peer id"));
        }
        Ok(())
    }

    /// The caller must not keep the returned buffer longer than needed (it is zeroized on drop).
    pub fn encode(&self) -> Result<Zeroizing<Vec<u8>>, CredError> {
        self.validate()?;
        let mut out = Zeroizing::new(Vec::with_capacity(64 + self.session_key.len()));
        out.extend_from_slice(MAGIC);
        out.push(VERSION);
        put(&mut out, &self.session_key)?;
        put(&mut out, self.peer_id.as_bytes())?;
        put(&mut out, self.device_name.as_bytes())?;
        put(&mut out, self.last_lan_host.as_deref().unwrap_or("").as_bytes())?;
        put(&mut out, self.usb_serial.as_deref().unwrap_or("").as_bytes())?;
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, CredError> {
        if buf.len() < 5 || &buf[..4] != MAGIC || buf[4] != VERSION {
            return Err(CredError::Corrupt);
        }
        let mut rest = &buf[5..];
        let key = Zeroizing::new(take(&mut rest)?.to_vec());
        let creds = Self {
            session_key: key,
            peer_id: text(take(&mut rest)?)?,
            device_name: text(take(&mut rest)?)?,
            last_lan_host: opt(text(take(&mut rest)?)?),
            usb_serial: opt(text(take(&mut rest)?)?),
        };
        if !rest.is_empty() {
            return Err(CredError::Corrupt);
        }
        creds.validate().map_err(|_| CredError::Corrupt)?;
        Ok(creds)
    }
}

/// The entries of one service name. The app uses [`SERVICE`]; tests use a name of their own.
struct Store<'a> {
    service: &'a str,
}

const ACTIVE: &str = "active-phone";
const PHONE: &str = "phone-";

/// Peer ids are lower-case hex; this also keeps wildcards and separators out of entry names.
fn phone_entry(peer_id: &str) -> Result<String, CredError> {
    let ok = (1..=128).contains(&peer_id.len()) && peer_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if ok { Ok(format!("{PHONE}{peer_id}")) } else { Err(CredError::Invalid("bad peer id")) }
}

impl Store<'_> {
    fn load_phone(&self, peer_id: &str) -> Result<Option<Credentials>, CredError> {
        let Some(blob) = backend::read(self.service, &phone_entry(peer_id)?)? else { return Ok(None) };
        let creds = Credentials::decode(&blob)?;
        if creds.peer_id == peer_id { Ok(Some(creds)) } else { Err(CredError::Corrupt) }
    }

    fn active(&self) -> Result<Option<String>, CredError> {
        backend::read(self.service, ACTIVE)?.map(|b| text(&b)).transpose()
    }

    fn load(&self) -> Result<Option<Credentials>, CredError> {
        if let Some(id) = self.active()? {
            if let Some(creds) = self.load_phone(&id)? {
                return Ok(Some(creds));
            }
        }
        // The single entry of earlier builds, which could roam: move it to a local one.
        let Some(blob) = backend::read(self.service, ACCOUNT)? else { return Ok(None) };
        let creds = Credentials::decode(&blob)?;
        self.save(&creds)?;
        backend::remove(self.service, ACCOUNT)?;
        Ok(Some(creds))
    }

    fn save(&self, creds: &Credentials) -> Result<(), CredError> {
        backend::write(self.service, &phone_entry(&creds.peer_id)?, &creds.encode()?)?;
        self.set_active(&creds.peer_id)
    }

    /// Writes a changed entry back. False, and nothing written, when the phone was forgotten meanwhile.
    fn update(&self, peer_id: &str, change: impl FnOnce(&mut Credentials)) -> Result<bool, CredError> {
        let Some(mut creds) = self.load_phone(peer_id)? else { return Ok(false) };
        change(&mut creds);
        creds.peer_id = peer_id.to_string();
        backend::write(self.service, &phone_entry(peer_id)?, &creds.encode()?)?;
        Ok(true)
    }

    fn set_active(&self, peer_id: &str) -> Result<(), CredError> {
        phone_entry(peer_id)?;
        backend::write(self.service, ACTIVE, peer_id.as_bytes())
    }

    fn delete_phone(&self, peer_id: &str) -> Result<(), CredError> {
        backend::remove(self.service, &phone_entry(peer_id)?)?;
        if self.active()?.as_deref() == Some(peer_id) {
            backend::remove(self.service, ACTIVE)?;
        }
        Ok(())
    }

    fn delete(&self) -> Result<(), CredError> {
        if let Some(id) = self.active()? {
            // A damaged marker names no entry; removing the marker below is all that is left.
            if let Ok(entry) = phone_entry(&id) {
                backend::remove(self.service, &entry)?;
            }
        }
        backend::remove(self.service, ACCOUNT)?;
        backend::remove(self.service, ACTIVE)
    }

    fn list(&self) -> Result<Vec<String>, CredError> {
        let names = backend::names(self.service, PHONE)?;
        Ok(names.iter().filter_map(|n| n.strip_prefix(PHONE)).map(str::to_string).collect())
    }
}

const APP: Store<'static> = Store { service: SERVICE };

/// The phone in use, or `None` when not paired.
pub fn load() -> Result<Option<Credentials>, CredError> {
    APP.load()
}

/// Changes of the entries are read-then-write: one at a time, or a late address update would bring
/// back a phone that was just forgotten.
fn changing() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Saves a pairing and makes it the phone in use. Other phones stay saved.
pub fn save(creds: &Credentials) -> Result<(), CredError> {
    let _one = changing();
    APP.save(creds)
}

/// Remembers a phone's last Wi-Fi address. Nothing happens when it was forgotten meanwhile.
pub fn set_last_lan_host(peer_id: &str, host: &str) -> Result<(), CredError> {
    let _one = changing();
    APP.update(peer_id, |c| c.last_lan_host = Some(host.to_string())).map(|_| ())
}

/// Gives a saved phone another name.
pub fn rename_phone(peer_id: &str, name: &str) -> Result<(), CredError> {
    let _one = changing();
    if APP.update(peer_id, |c| c.device_name = name.to_string())? { Ok(()) } else { Err(CredError::Invalid("unknown phone")) }
}

/// Forgets the phone in use (local only, like the Mac app's Unpair).
pub fn delete() -> Result<(), CredError> {
    let _one = changing();
    APP.delete()
}

/// One saved phone by its peer id.
pub fn load_phone(peer_id: &str) -> Result<Option<Credentials>, CredError> {
    APP.load_phone(peer_id)
}

/// Makes a saved phone the one in use.
pub fn use_phone(peer_id: &str) -> Result<(), CredError> {
    let _one = changing();
    match APP.load_phone(peer_id)? {
        Some(_) => APP.set_active(peer_id),
        None => Err(CredError::Invalid("unknown phone")),
    }
}

/// Forgets one saved phone.
pub fn delete_phone(peer_id: &str) -> Result<(), CredError> {
    let _one = changing();
    APP.delete_phone(peer_id)
}

/// Peer ids of all saved phones (Windows only).
pub fn phones() -> Result<Vec<String>, CredError> {
    APP.list()
}

/// Windows Credential Manager, encrypted by Windows for this user on this PC. Written directly,
/// with `CRED_PERSIST_LOCAL_MACHINE`: the keyring crate uses `CRED_PERSIST_ENTERPRISE`, which
/// roams with a work or school account. Names are `<entry>.<service>`, as keyring wrote them.
///
/// Remaining risk: Windows has no per-app access list here, so any program running as the same
/// user can read the entry.
#[cfg(windows)]
mod backend {
    use super::CredError;
    use crate::proc::wide;
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_NOT_FOUND};
    use windows_sys::Win32::Security::Credentials::{
        CredDeleteW, CredEnumerateW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_MAX_CREDENTIAL_BLOB_SIZE,
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
    };
    use zeroize::{Zeroize, Zeroizing};

    fn target(service: &str, entry: &str) -> Vec<u16> {
        wide(&format!("{entry}.{service}"))
    }

    /// `None` for "not found", which is not an error here.
    fn failure() -> Option<CredError> {
        // SAFETY: no preconditions.
        match unsafe { GetLastError() } {
            ERROR_NOT_FOUND => None,
            code => Some(CredError::Store(format!("Windows error {code}"))),
        }
    }

    pub fn read(service: &str, entry: &str) -> Result<Option<Zeroizing<Vec<u8>>>, CredError> {
        let name = target(service, entry);
        let mut found: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: `name` is NUL-terminated and `found` receives a buffer that is freed below.
        if unsafe { CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut found) } == 0 {
            return failure().map_or(Ok(None), Err);
        }
        // SAFETY: on success `found` points to a credential whose blob has the stated size; it is
        // ours until CredFree, so it may be wiped.
        unsafe {
            let c = &*found;
            let mut out = Zeroizing::new(Vec::new());
            if !c.CredentialBlob.is_null() {
                let blob = std::slice::from_raw_parts_mut(c.CredentialBlob, c.CredentialBlobSize as usize);
                out.extend_from_slice(blob);
                blob.zeroize();
            }
            CredFree(found.cast());
            Ok(Some(out))
        }
    }

    pub fn write(service: &str, entry: &str, secret: &[u8]) -> Result<(), CredError> {
        if secret.len() > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize {
            return Err(CredError::Invalid("too large to store"));
        }
        let mut name = target(service, entry);
        let mut user = wide(entry);
        let mut blob = Zeroizing::new(secret.to_vec());
        // SAFETY: an all-zero CREDENTIALW is valid; every pointer set below outlives the call.
        let ok = unsafe {
            let mut c: CREDENTIALW = std::mem::zeroed();
            c.Type = CRED_TYPE_GENERIC;
            c.TargetName = name.as_mut_ptr();
            c.UserName = user.as_mut_ptr();
            c.CredentialBlob = blob.as_mut_ptr();
            c.CredentialBlobSize = blob.len() as u32;
            c.Persist = CRED_PERSIST_LOCAL_MACHINE;
            CredWriteW(&c, 0)
        };
        if ok != 0 {
            return Ok(());
        }
        Err(failure().unwrap_or_else(|| CredError::Store("not stored".into())))
    }

    pub fn remove(service: &str, entry: &str) -> Result<(), CredError> {
        let name = target(service, entry);
        // SAFETY: `name` is NUL-terminated.
        if unsafe { CredDeleteW(name.as_ptr(), CRED_TYPE_GENERIC, 0) } != 0 {
            return Ok(());
        }
        failure().map_or(Ok(()), Err)
    }

    /// Entry names that start with `prefix`, without reading any secret out.
    pub fn names(service: &str, prefix: &str) -> Result<Vec<String>, CredError> {
        let filter = wide(&format!("{prefix}*"));
        let suffix = format!(".{service}");
        let (mut count, mut list) = (0u32, std::ptr::null_mut());
        // SAFETY: `filter` is NUL-terminated; count and list are written on success.
        if unsafe { CredEnumerateW(filter.as_ptr(), 0, &mut count, &mut list) } == 0 {
            return failure().map_or(Ok(Vec::new()), Err);
        }
        let mut out = Vec::new();
        // SAFETY: `list` holds `count` valid credentials until CredFree; names are NUL-terminated.
        unsafe {
            for &item in std::slice::from_raw_parts(list, count as usize) {
                let c = &*item;
                let len = (0..).take_while(|&i| *c.TargetName.add(i) != 0).count();
                let name = String::from_utf16_lossy(std::slice::from_raw_parts(c.TargetName, len));
                if let Some(entry) = name.strip_suffix(&suffix) {
                    out.push(entry.to_string());
                    if !c.CredentialBlob.is_null() {
                        std::slice::from_raw_parts_mut(c.CredentialBlob, c.CredentialBlobSize as usize).zeroize();
                    }
                }
            }
            CredFree(list.cast());
        }
        Ok(out)
    }

    #[cfg(test)]
    pub fn persist_of(service: &str, entry: &str) -> Option<u32> {
        let name = target(service, entry);
        let mut found: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: as in `read`.
        unsafe {
            if CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut found) == 0 {
                return None;
            }
            let persist = (*found).Persist;
            CredFree(found.cast());
            Some(persist)
        }
    }
}

/// The macOS Keychain, for development.
#[cfg(not(windows))]
mod backend {
    use super::CredError;
    use zeroize::Zeroizing;

    fn err(e: keyring::Error) -> CredError {
        CredError::Store(e.to_string())
    }

    pub fn read(service: &str, entry: &str) -> Result<Option<Zeroizing<Vec<u8>>>, CredError> {
        match keyring::Entry::new(service, entry).map_err(err)?.get_secret() {
            Ok(bytes) => Ok(Some(Zeroizing::new(bytes))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(err(e)),
        }
    }

    pub fn write(service: &str, entry: &str, secret: &[u8]) -> Result<(), CredError> {
        keyring::Entry::new(service, entry).map_err(err)?.set_secret(secret).map_err(err)
    }

    pub fn remove(service: &str, entry: &str) -> Result<(), CredError> {
        match keyring::Entry::new(service, entry).map_err(err)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(err(e)),
        }
    }

    pub fn names(_: &str, _: &str) -> Result<Vec<String>, CredError> {
        Err(CredError::Store("listing is only available on Windows".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Credentials {
        Credentials {
            session_key: Zeroizing::new((0u8..32).collect()),
            peer_id: "5eed5eed0123456789abcdef".into(),
            device_name: "V2503".into(),
            last_lan_host: Some("192.0.2.20".into()),
            usb_serial: Some("TESTSERIAL00001".into()),
        }
    }

    #[test]
    fn roundtrips_with_and_without_optionals() {
        let c = sample();
        assert_eq!(Credentials::decode(&c.encode().expect("enc")).expect("dec"), c);
        let mut bare = sample();
        bare.last_lan_host = None;
        bare.usb_serial = None;
        assert_eq!(Credentials::decode(&bare.encode().expect("enc")).expect("dec"), bare);
    }

    #[test]
    fn rejects_bad_payloads() {
        let good = sample().encode().expect("enc").to_vec();
        assert_eq!(Credentials::decode(&good[..good.len() - 1]), Err(CredError::Corrupt));
        let mut extra = good.clone();
        extra.push(0);
        assert_eq!(Credentials::decode(&extra), Err(CredError::Corrupt));
        let mut magic = good.clone();
        magic[0] = b'X';
        assert_eq!(Credentials::decode(&magic), Err(CredError::Corrupt));
        // The Mac app's format (CNDT) is not accepted.
        let mut mac = good;
        mac[..4].copy_from_slice(b"TDNC");
        assert_eq!(Credentials::decode(&mac), Err(CredError::Corrupt));
        let mut short = sample();
        short.session_key = Zeroizing::new(vec![1; 8]);
        assert!(short.encode().is_err());
    }

    #[test]
    fn debug_hides_the_key() {
        let d = format!("{:?}", sample());
        assert!(!d.contains("session_key"));
        assert!(d.contains("5eed5eed…cdef"));
    }

    #[test]
    fn shortens_peer_ids() {
        assert_eq!(short_peer("abc"), "abc");
        assert_eq!(short_peer("0123456789abcdef"), "01234567…cdef");
    }

    #[test]
    fn entry_names_take_no_wildcards_or_separators() {
        assert_eq!(phone_entry("5eed-01_x"), Ok("phone-5eed-01_x".into()));
        for bad in ["", "a*", "a.b", "a b", &"a".repeat(129)] {
            assert!(phone_entry(bad).is_err(), "{bad}");
        }
    }

    /// Made-up phones under a service name of this test only, removed even when it fails.
    #[cfg(windows)]
    #[test]
    fn credential_manager_roundtrip() {
        let nanos = std::time::UNIX_EPOCH.elapsed().expect("clock").as_nanos();
        let service = format!("com.conduit.windows.test.{}.{nanos}", std::process::id());
        struct Cleanup<'a>(&'a str);
        impl Drop for Cleanup<'_> {
            fn drop(&mut self) {
                for e in ["phone-testphone1", "phone-testphone2", ACTIVE, ACCOUNT] {
                    let _ = backend::remove(self.0, e);
                }
            }
        }
        let _cleanup = Cleanup(&service);
        let store = Store { service: &service };
        assert_eq!(store.load(), Ok(None));
        assert_eq!(store.list(), Ok(vec![]));

        let mut one = sample();
        one.peer_id = "testphone1".into();
        let mut two = sample();
        two.peer_id = "testphone2".into();
        two.usb_serial = None;

        // An entry of an earlier build is found, moved, and no longer allowed to roam.
        backend::write(&service, ACCOUNT, &one.encode().expect("enc")).expect("write");
        assert_eq!(store.load(), Ok(Some(one.clone())));
        assert!(backend::read(&service, ACCOUNT).expect("read").is_none());
        let local = windows_sys::Win32::Security::Credentials::CRED_PERSIST_LOCAL_MACHINE;
        assert_eq!(backend::persist_of(&service, "phone-testphone1"), Some(local));

        store.save(&two).expect("save");
        assert_eq!(store.load(), Ok(Some(two.clone())));
        assert_eq!(store.load_phone("testphone1"), Ok(Some(one.clone())));
        let mut ids = store.list().expect("list");
        ids.sort();
        assert_eq!(ids, ["testphone1", "testphone2"]);

        // Forgetting another phone keeps the one in use; forgetting that one leaves none in use.
        store.delete_phone("testphone1").expect("delete");
        assert_eq!(store.load(), Ok(Some(two)));
        store.delete().expect("delete");
        assert_eq!(store.load(), Ok(None));
        assert_eq!(store.list(), Ok(vec![]));

        backend::write(&service, ACCOUNT, b"damaged").expect("write");
        assert_eq!(store.load(), Err(CredError::Corrupt));
        store.delete().expect("a damaged entry can be forgotten");
        assert_eq!(store.load(), Ok(None));
    }
}

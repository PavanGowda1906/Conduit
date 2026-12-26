//! The paired phones' session secrets (port of `SessionSecretStore` + `PairingSecretPayload`),
//! one item per phone.
//!
//! Primary backend: the freedesktop Secret Service (`org.freedesktop.secrets`: gnome-keyring,
//! KWallet 6, KeePassXC), items with attributes `application=conduit`, `account=phone`,
//! `peer=<peer id>`, each holding the same `CNDT` payload the macOS Keychain item holds.
//!
//! Fallback backend: `data_dir()/phones/<hash of the peer id>.bin`, mode 0600 inside 0700
//! directories. **This is weaker**: the keys sit on disk unencrypted, protected only by file
//! permissions (and disk encryption, if any); any process running as this user can read them. The
//! UI must say so whenever [`SecretStore::backend`] is [`SecretBackend::File`]. Removal
//! overwrites the file with zeros before unlinking it (best effort; journaling filesystems may
//! keep old blocks).
//!
//! Builds that knew one phone only kept one item (`account=paired-device`, or
//! `data_dir()/paired-device.bin`). [`SecretStore::tidy`] adopts it; until it has, every read
//! still finds the pairing there. That item then stays as a copy of the active phone's pairing, so
//! that going back to such a build finds it; unpairing removes it.
//!
//! A keyring that is not running or locked is never "no phone paired": reads say so
//! ([`KeyringTrouble`], [`SecretError::Unavailable`], [`SecretError::Locked`]) and [`watch`] tells
//! when it is worth another try.
//!
//! The last LAN host is not stored here (audit F-02); see `Settings::adopt_lan_host`.

pub mod payload;
mod service;
#[cfg(test)]
mod service_tests;

use std::io;
use std::path::{Path, PathBuf};

use zeroize::Zeroizing;

pub use payload::CodecError;
use service::SecretServiceClient;

/// Well-known bus name of the Secret Service.
pub(crate) const BUS_NAME: &str = service::BUS_NAME;

/// File name of the fallback secret inside [`crate::paths::data_dir`].
pub const FALLBACK_FILE: &str = "paired-device.bin";
/// Folder of the per-phone fallback files inside [`crate::paths::data_dir`].
const PHONES_DIR: &str = "phones";
/// Upper bound for the fallback file (a payload is three u16-length fields plus a header).
const MAX_PAYLOAD_LEN: u64 = 4 * 65_536;

#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error("Secret Service D-Bus error: {0}")]
    DBus(#[from] zbus::Error),
    #[error("no Secret Service is running or activatable")]
    Unavailable,
    #[error("the keyring is locked")]
    Locked,
    #[error("the keyring has no default collection; create one in your keyring manager")]
    NoDefaultCollection,
    #[error("the keyring unlock prompt was dismissed")]
    PromptDismissed,
    #[error("the keyring unlock prompt timed out")]
    PromptTimeout,
    /// The backend reported success, but reading the item back gave something else.
    #[error("the keyring did not keep the pairing")]
    NotStored,
    #[error(transparent)]
    Codec(#[from] CodecError),
    #[error("secret file: {0}")]
    Io(#[from] io::Error),
}

impl From<zbus::fdo::Error> for SecretError {
    fn from(e: zbus::fdo::Error) -> Self {
        SecretError::DBus(e.into())
    }
}

impl From<zvariant::Error> for SecretError {
    fn from(e: zvariant::Error) -> Self {
        SecretError::DBus(e.into())
    }
}

/// The paired phone. `Debug` never prints the secret.
#[derive(Clone)]
pub struct PairedDevice {
    /// Session key (>= 16 bytes); wiped on drop.
    pub secret: Zeroizing<Vec<u8>>,
    pub peer_id: String,
    /// Display name; empty when the phone sent none.
    pub name: String,
    /// On load: the host an older payload carried (migrate it with `Settings::adopt_lan_host`).
    /// Ignored on save: the host lives in settings.
    pub last_lan_host: Option<String>,
}

impl std::fmt::Debug for PairedDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PairedDevice")
            .field("secret_len", &self.secret.len())
            .field("peer_id", &self.peer_id)
            .field("name", &self.name)
            .field("last_lan_host", &self.last_lan_host)
            .finish()
    }
}

impl PairedDevice {
    fn encode(&self) -> Result<Zeroizing<Vec<u8>>, CodecError> {
        let name = (!self.name.is_empty()).then_some(self.name.as_str());
        payload::encode(&self.secret, &self.peer_id, name)
    }

    fn decode(bytes: &[u8]) -> Result<Self, CodecError> {
        let d = payload::decode(bytes)?;
        Ok(PairedDevice {
            secret: d.session_key,
            peer_id: d.peer_id,
            name: d.device_name.unwrap_or_default(),
            last_lan_host: d.legacy_lan_host,
        })
    }
}

/// Where the secret is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretBackend {
    SecretService,
    /// Weaker: a 0600 file. Show a warning.
    File,
}

/// One stored item.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Slot {
    /// The single pairing of builds that knew one phone only.
    Legacy,
    /// A phone, by peer id.
    Phone(String),
}

/// One place items are kept in.
enum Tier {
    Service(SecretServiceClient),
    Files(FileTier),
    #[cfg(test)]
    Memory(tests::Memory),
}

impl Tier {
    async fn read(&self, slot: &Slot) -> Result<Option<Zeroizing<Vec<u8>>>, SecretError> {
        match self {
            Tier::Service(s) => s.load(slot).await,
            Tier::Files(f) => read_file(&f.path(slot)),
            #[cfg(test)]
            Tier::Memory(m) => m.read(slot),
        }
    }

    async fn holds(&self, slot: &Slot) -> Result<bool, SecretError> {
        Ok(matches!(self.read(slot).await?, Some(b) if PairedDevice::decode(&b).is_ok()))
    }

    async fn read_all(&self) -> Result<Vec<Zeroizing<Vec<u8>>>, SecretError> {
        match self {
            Tier::Service(s) => s.load_all().await,
            Tier::Files(f) => f.read_all(),
            #[cfg(test)]
            Tier::Memory(m) => m.read_all(),
        }
    }

    async fn write(&self, slot: &Slot, bytes: &[u8]) -> Result<(), SecretError> {
        match self {
            Tier::Service(s) => s.save(slot, bytes).await,
            Tier::Files(f) => f.write(slot, bytes),
            #[cfg(test)]
            Tier::Memory(m) => m.write(slot, bytes),
        }
    }

    async fn remove(&self, slot: &Slot) -> Result<(), SecretError> {
        match self {
            Tier::Service(s) => s.clear(slot).await,
            Tier::Files(f) => Ok(scrub_and_remove(&f.path(slot))?),
            #[cfg(test)]
            Tier::Memory(m) => m.remove(slot),
        }
    }
}

/// The 0600 files: `<dir>/paired-device.bin` (older builds) and `<dir>/phones/<hash>.bin`.
struct FileTier {
    dir: PathBuf,
}

impl FileTier {
    /// The peer id is phone-supplied text, so its hash names the file.
    fn path(&self, slot: &Slot) -> PathBuf {
        use sha2::Digest;
        match slot {
            Slot::Legacy => self.dir.join(FALLBACK_FILE),
            Slot::Phone(peer) => {
                let hash = sha2::Sha256::digest(peer.as_bytes());
                let hex: String = hash.iter().take(16).map(|b| format!("{b:02x}")).collect();
                self.dir.join(PHONES_DIR).join(format!("{hex}.bin"))
            }
        }
    }

    fn read_all(&self) -> Result<Vec<Zeroizing<Vec<u8>>>, SecretError> {
        let entries = match std::fs::read_dir(self.dir.join(PHONES_DIR)) {
            Ok(e) => e,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e.into()),
        };
        let mut paths: Vec<PathBuf> =
            entries.filter_map(|e| Some(e.ok()?.path())).filter(|p| p.extension().is_some_and(|x| x == "bin")).collect();
        paths.sort();
        let mut out = Vec::new();
        for p in paths {
            out.extend(read_file(&p)?);
        }
        Ok(out)
    }

    fn write(&self, slot: &Slot, bytes: &[u8]) -> Result<(), SecretError> {
        let path = self.path(slot);
        crate::paths::ensure_private_dir(&self.dir)?;
        if let Some(dir) = path.parent() {
            crate::paths::ensure_private_dir(dir)?;
        }
        Ok(crate::paths::write_private_atomic(&path, bytes)?)
    }
}

/// A paired phone without its key: what a list of phones needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredPhone {
    pub peer_id: String,
    /// The name it paired with; empty when the phone sent none.
    pub name: String,
    /// Host an older payload carried (migrate it with `Settings::adopt_lan_host`).
    pub last_lan_host: Option<String>,
}

/// Every phone the store knows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StoredPhones {
    pub phones: Vec<StoredPhone>,
    /// Items that exist but can't be decoded.
    pub unreadable: usize,
    /// The keyring could not be asked: there may be more phones than these.
    pub trouble: Option<KeyringTrouble>,
}

/// Why the keyring did not give a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyringTrouble {
    /// No Secret Service is running.
    Away,
    /// It is locked; `dismissed`: the user closed its prompt just now.
    Locked { dismissed: bool },
    /// It runs, but does not have (or does not show) this phone's key. KeePassXC looks like this
    /// while its database is locked.
    NoKey,
    Failed(String),
}

impl From<&SecretError> for KeyringTrouble {
    fn from(e: &SecretError) -> Self {
        match e {
            SecretError::Unavailable => KeyringTrouble::Away,
            SecretError::PromptDismissed => KeyringTrouble::Locked { dismissed: true },
            SecretError::Locked | SecretError::PromptTimeout => KeyringTrouble::Locked { dismissed: false },
            e => KeyringTrouble::Failed(e.to_string()),
        }
    }
}

/// What [`SecretStore::tidy`] did.
#[derive(Debug, Default)]
pub struct Migration {
    /// Pairings that got an item of their own, or moved into the keyring.
    pub moved: usize,
    /// Why something stayed as it was. Nothing is lost: it is still read from there, and the next
    /// run tries again.
    pub failed: Option<SecretError>,
}

/// One task of this process changes items at a time: a clean-up never brings back what an unpair
/// is removing.
static WRITES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The paired phones' secrets, one item per phone.
pub struct SecretStore {
    /// Items are written to the first tier. The others only hold what an earlier session without
    /// a keyring left behind; [`tidy`](Self::tidy) empties them. Empty without a home folder and
    /// keyring: nothing can be loaded or saved then (fail closed).
    tiers: Vec<Tier>,
    service: bool,
    /// There is no keyring to ask. An item that is not in the files may be in one.
    away: bool,
    dir: Option<PathBuf>,
}

impl SecretStore {
    /// Connects to the Secret Service, or falls back to the file backend. Never fails, never
    /// panics; check [`backend`](Self::backend). Needs a tokio runtime (zbus).
    pub async fn open() -> SecretStore {
        let client = match zbus::Connection::session().await {
            Ok(conn) => SecretServiceClient::connect(conn).await,
            Err(e) => Err(e.into()),
        };
        Self::with(client, crate::paths::data_dir())
    }

    /// Never shows the keyring's prompt; what would need one fails with [`SecretError::Locked`].
    pub fn quiet(self) -> SecretStore {
        for tier in &self.tiers {
            if let Tier::Service(s) = tier {
                s.never_ask();
            }
        }
        self
    }

    fn with(client: Result<SecretServiceClient, SecretError>, dir: io::Result<PathBuf>) -> SecretStore {
        let mut tiers = Vec::new();
        let service = match client {
            Ok(s) => {
                tiers.push(Tier::Service(s));
                true
            }
            Err(e) => {
                log::warn!("Secret Service unavailable, using the 0600 file fallback: {e}");
                false
            }
        };
        let dir = match dir {
            Ok(dir) => {
                tiers.push(Tier::Files(FileTier { dir: dir.clone() }));
                Some(dir)
            }
            Err(e) => {
                log::warn!("no data folder for the fallback secret files ({e})");
                None
            }
        };
        SecretStore { tiers, service, away: !service, dir }
    }

    /// A file-only store in `dir` (tests, or a user who opted out of the keyring).
    pub fn file_only(dir: PathBuf) -> SecretStore {
        SecretStore { tiers: vec![Tier::Files(FileTier { dir: dir.clone() })], service: false, away: false, dir: Some(dir) }
    }

    pub fn backend(&self) -> SecretBackend {
        if self.service {
            SecretBackend::SecretService
        } else {
            SecretBackend::File
        }
    }

    /// The folder of the fallback files (shown in the UI next to the "weaker storage" warning).
    /// `None` when there is no home folder: then the file backend can neither load nor save.
    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    fn primary(&self) -> Result<&Tier, SecretError> {
        self.tiers.first().ok_or_else(|| crate::paths::no_home().into())
    }

    /// Gives the item of an older build an item per phone, and keeps the older one as a copy of
    /// `active`'s pairing for that build (it knows one phone only). With `into_keyring` the files
    /// of sessions without a keyring move into it. Nothing is removed before its replacement was
    /// written and read back, so an interruption at any point leaves at least one good copy, and
    /// running it again finishes the job. An item that can't be decoded is left alone.
    pub async fn tidy(&self, active: Option<&str>, into_keyring: bool) -> Migration {
        let _one = WRITES.lock().await;
        let mut done = Migration::default();
        for i in 0..self.tiers.len() {
            if let Err(e) = self.adopt(i, i > 0 && into_keyring, &mut done.moved).await {
                log::info!("a stored pairing was not moved yet: {e}");
                done.failed = Some(e);
            }
        }
        if let Some(active) = active {
            if let Err(e) = self.keep_copy(active).await {
                log::info!("the copy for older builds is not up to date: {e}");
                done.failed = Some(e);
            }
        }
        done
    }

    /// Items per phone for what tier `i` holds: in that tier, or (`up`) in the first one.
    async fn adopt(&self, i: usize, up: bool, moved: &mut usize) -> Result<(), SecretError> {
        let from = &self.tiers[i];
        let to = if up { self.primary()? } else { from };
        let mut found = Vec::new();
        if let Some(dev) = from.read(&Slot::Legacy).await?.and_then(|b| PairedDevice::decode(&b).ok()) {
            found.push((Slot::Legacy, dev));
        }
        if up {
            let own = from.read_all().await?;
            found.extend(own.iter().filter_map(|b| PairedDevice::decode(b).ok()).map(|d| (Slot::Phone(d.peer_id.clone()), d)));
        }
        for (source, dev) in found {
            let slot = Slot::Phone(dev.peer_id.clone());
            // Already there from an interrupted run (or a newer pairing under the same id).
            if !to.holds(&slot).await? {
                self.write_checked(to, &slot, &dev).await?;
                *moved += 1;
            }
            if up {
                from.remove(&source).await?;
            }
        }
        Ok(())
    }

    /// The older build's item is `active`'s, where its key is, and nowhere else: such a build
    /// reads the keyring first, then the file.
    async fn keep_copy(&self, active: &str) -> Result<(), SecretError> {
        let mut home = None;
        for (i, tier) in self.tiers.iter().enumerate() {
            if let Some(bytes) = tier.read(&Slot::Phone(active.to_owned())).await? {
                home = Some((i, PairedDevice::decode(&bytes)?));
                break;
            }
        }
        let Some((home, dev)) = home else { return Ok(()) };
        for (i, tier) in self.tiers.iter().enumerate() {
            let there = match tier.read(&Slot::Legacy).await? {
                None => None,
                Some(bytes) => match PairedDevice::decode(&bytes) {
                    Ok(d) => Some(d.peer_id.clone()),
                    // Somebody's key, but not one this build can read.
                    Err(_) => continue,
                },
            };
            // Only what has an item of its own may go.
            if let Some(peer) = &there {
                let mut kept = false;
                for t in &self.tiers {
                    kept |= t.holds(&Slot::Phone(peer.clone())).await?;
                }
                if !kept {
                    continue;
                }
            }
            match there {
                Some(p) if i == home && p == active => {}
                _ if i == home => self.write_checked(tier, &Slot::Legacy, &dev).await?,
                Some(_) => tier.remove(&Slot::Legacy).await?,
                None => {}
            }
        }
        Ok(())
    }

    /// Writes an item and reads it back.
    async fn write_checked(&self, to: &Tier, slot: &Slot, dev: &PairedDevice) -> Result<(), SecretError> {
        to.write(slot, &dev.encode()?).await?;
        let back = to.read(slot).await?.ok_or(SecretError::NotStored)?;
        let back = PairedDevice::decode(&back)?;
        if back.peer_id != dev.peer_id || *back.secret != *dev.secret {
            return Err(SecretError::NotStored);
        }
        Ok(())
    }

    /// Every paired phone, whatever build stored it, without the keys. What can't be asked is
    /// reported next to what was found.
    pub async fn phones(&self) -> StoredPhones {
        let mut out = StoredPhones { trouble: self.away.then_some(KeyringTrouble::Away), ..Default::default() };
        for tier in &self.tiers {
            let mut all = Vec::new();
            for got in [tier.read_all().await, tier.read(&Slot::Legacy).await.map(|b| b.into_iter().collect())] {
                match got {
                    Ok(items) => all.extend(items),
                    Err(SecretError::Codec(_)) => out.unreadable += 1,
                    Err(e) => {
                        log::warn!("stored pairings can't be read: {e}");
                        // The first answer tells most: after a dismissed prompt nothing is asked.
                        out.trouble.get_or_insert((&e).into());
                    }
                }
            }
            for bytes in all {
                match PairedDevice::decode(&bytes) {
                    Ok(d) if out.phones.iter().any(|p| p.peer_id == d.peer_id) => {}
                    Ok(d) => out.phones.push(StoredPhone {
                        peer_id: d.peer_id.clone(),
                        name: d.name.clone(),
                        last_lan_host: d.last_lan_host.clone(),
                    }),
                    Err(_) => out.unreadable += 1,
                }
            }
        }
        out
    }

    /// One phone's pairing, or `None` when it is certainly not stored: with the keyring missing or
    /// locked that is an error. So is a corrupt payload (the caller offers to unpair).
    pub async fn load_phone(&self, peer_id: &str) -> Result<Option<PairedDevice>, SecretError> {
        let slot = Slot::Phone(peer_id.to_owned());
        let mut failed = self.away.then_some(SecretError::Unavailable);
        // The files first: what is there needs no keyring, and no prompt.
        for tier in self.tiers.iter().rev() {
            let own = async { tier.read(&slot).await?.map(|b| PairedDevice::decode(&b)).transpose().map_err(SecretError::from) };
            match own.await {
                Ok(Some(dev)) => return Ok(Some(dev)),
                Ok(None) => match legacy_of(tier, peer_id).await {
                    Ok(Some(dev)) => return Ok(Some(dev)),
                    Ok(None) => {}
                    Err(e) => failed = Some(e),
                },
                Err(e) => failed = Some(e),
            }
        }
        failed.map_or(Ok(None), Err)
    }

    /// Stores (or replaces) one phone's pairing; the others are not touched. The item is read
    /// back before this reports success.
    pub async fn save_phone(&self, device: &PairedDevice) -> Result<(), SecretError> {
        let _one = WRITES.lock().await;
        let slot = Slot::Phone(device.peer_id.clone());
        self.write_checked(self.primary()?, &slot, device).await?;
        // A file left from a keyring-less session must not outlive the move.
        for tier in self.tiers.iter().skip(1) {
            tier.remove(&slot).await?;
        }
        Ok(())
    }

    /// Unpairs one phone: removes its items everywhere, and nothing else. When its key can only
    /// be in a keyring that is not running this is [`SecretError::Unavailable`]: it is still
    /// there, and has to be removed later.
    pub async fn remove_phone(&self, peer_id: &str) -> Result<(), SecretError> {
        let _one = WRITES.lock().await;
        let slot = Slot::Phone(peer_id.to_owned());
        let mut found = !self.away;
        for tier in &self.tiers {
            found = found || !matches!(tier.read(&slot).await, Ok(None)) || legacy_of(tier, peer_id).await?.is_some();
            tier.remove(&slot).await?;
            if legacy_of(tier, peer_id).await?.is_some() {
                tier.remove(&Slot::Legacy).await?;
            }
        }
        if found { Ok(()) } else { Err(SecretError::Unavailable) }
    }

    /// Removes a pairing of an older build that can't be decoded. A readable one is kept.
    pub async fn remove_unreadable_legacy(&self) -> Result<(), SecretError> {
        for tier in &self.tiers {
            if let Some(bytes) = tier.read(&Slot::Legacy).await? {
                if PairedDevice::decode(&bytes).is_err() {
                    tier.remove(&Slot::Legacy).await?;
                }
            }
        }
        Ok(())
    }
}

/// Says when it is worth asking the keyring again: it appeared, went away or changed. Start it on
/// a tokio runtime; it ends when the receiver is dropped.
pub fn watch() -> tokio::sync::mpsc::UnboundedReceiver<()> {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        let r = match zbus::Connection::session().await {
            Ok(conn) => service::watch(conn, tx).await,
            Err(e) => Err(e),
        };
        if let Err(e) = r {
            log::info!("the keyring can't be watched: {e}");
        }
    });
    rx
}

/// The older build's item in `tier`, when it is `peer_id`'s.
async fn legacy_of(tier: &Tier, peer_id: &str) -> Result<Option<PairedDevice>, SecretError> {
    let Some(bytes) = tier.read(&Slot::Legacy).await? else { return Ok(None) };
    Ok(PairedDevice::decode(&bytes).ok().filter(|d| d.peer_id == peer_id))
}

/// Reads the fallback file, refusing symlinks, oversized files and files another user owns.
fn read_file(path: &Path) -> Result<Option<Zeroizing<Vec<u8>>>, SecretError> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if !meta.file_type().is_file() || meta.len() > MAX_PAYLOAD_LEN {
        return Err(CodecError::Corrupted.into());
    }
    crate::paths::require_owned(&meta)?;
    Ok(Some(Zeroizing::new(std::fs::read(path)?)))
}

/// Overwrites the file with zeros, then removes it. Missing is fine.
fn scrub_and_remove(path: &Path) -> io::Result<()> {
    use std::io::Write;
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if meta.file_type().is_file() {
        if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(path) {
            let len = usize::try_from(meta.len().min(MAX_PAYLOAD_LEN)).unwrap_or(0);
            let _ = f.write_all(&vec![0u8; len]).and_then(|_| f.sync_all());
        }
    }
    std::fs::remove_file(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeMap;
    use std::os::unix::fs::PermissionsExt;
    use std::rc::Rc;

    /// An in-memory backend that stops working after a number of operations, like a process
    /// killed (or a keyring locked) at that point.
    #[derive(Clone, Default)]
    pub(super) struct Memory(Rc<MemoryState>);

    #[derive(Default)]
    struct MemoryState {
        items: RefCell<BTreeMap<String, Vec<u8>>>,
        /// Operations left before every further one fails; `None` never fails.
        budget: Cell<Option<usize>>,
        /// Reports success on write without keeping the item.
        drops_writes: Cell<bool>,
    }

    impl Memory {
        fn key(slot: &Slot) -> String {
            match slot {
                Slot::Legacy => "legacy".into(),
                Slot::Phone(p) => format!("phone:{p}"),
            }
        }

        fn step(&self) -> Result<(), SecretError> {
            match self.0.budget.get() {
                Some(0) => Err(SecretError::Unavailable),
                Some(n) => {
                    self.0.budget.set(Some(n - 1));
                    Ok(())
                }
                None => Ok(()),
            }
        }

        pub(super) fn read(&self, slot: &Slot) -> Result<Option<Zeroizing<Vec<u8>>>, SecretError> {
            self.step()?;
            Ok(self.0.items.borrow().get(&Self::key(slot)).cloned().map(Zeroizing::new))
        }

        pub(super) fn read_all(&self) -> Result<Vec<Zeroizing<Vec<u8>>>, SecretError> {
            self.step()?;
            let items = self.0.items.borrow();
            Ok(items.iter().filter(|(k, _)| k.starts_with("phone:")).map(|(_, v)| Zeroizing::new(v.clone())).collect())
        }

        pub(super) fn write(&self, slot: &Slot, bytes: &[u8]) -> Result<(), SecretError> {
            self.step()?;
            if !self.0.drops_writes.get() {
                self.0.items.borrow_mut().insert(Self::key(slot), bytes.to_vec());
            }
            Ok(())
        }

        pub(super) fn remove(&self, slot: &Slot) -> Result<(), SecretError> {
            self.step()?;
            self.0.items.borrow_mut().remove(&Self::key(slot));
            Ok(())
        }

        fn put(&self, slot: &Slot, dev: &PairedDevice) {
            self.0.items.borrow_mut().insert(Self::key(slot), dev.encode().unwrap().to_vec());
        }

        fn legacy(&self) -> Option<String> {
            let bytes = self.0.items.borrow().get("legacy").cloned()?;
            Some(PairedDevice::decode(&bytes).unwrap().peer_id)
        }

        fn keys(&self) -> Vec<String> {
            self.0.items.borrow().keys().cloned().collect()
        }
    }

    fn store(tiers: &[&Memory]) -> SecretStore {
        SecretStore { tiers: tiers.iter().map(|m| Tier::Memory((*m).clone())).collect(), service: true, away: false, dir: None }
    }

    fn phone(peer: &str, key: u8) -> PairedDevice {
        PairedDevice {
            secret: Zeroizing::new(vec![key; 32]),
            peer_id: peer.into(),
            name: format!("Phone {peer}"),
            last_lan_host: None,
        }
    }

    async fn key_of(s: &SecretStore, peer: &str) -> Option<u8> {
        s.load_phone(peer).await.unwrap().map(|d| d.secret[0])
    }

    /// The migration is stopped after every possible number of operations: the pairing is always
    /// still there, and running it again always finishes it.
    #[tokio::test]
    async fn a_migration_interrupted_anywhere_loses_nothing() {
        let mut interrupted = 0;
        for budget in 0..60 {
            let (keyring, files) = (Memory::default(), Memory::default());
            keyring.put(&Slot::Legacy, &phone("a", 1));
            files.put(&Slot::Phone("b".into()), &phone("b", 2));
            files.put(&Slot::Legacy, &phone("c", 3));
            let s = store(&[&keyring, &files]);

            for m in [&keyring, &files] {
                m.0.budget.set(Some(budget));
            }
            if s.tidy(Some("b"), true).await.failed.is_some() {
                interrupted += 1;
            }
            for m in [&keyring, &files] {
                m.0.budget.set(None);
            }
            // Before the next run every phone is still listed and loadable.
            assert_eq!(s.phones().await.phones.len(), 3, "budget {budget}");
            for (peer, key) in [("a", 1), ("b", 2), ("c", 3)] {
                assert_eq!(key_of(&s, peer).await, Some(key), "budget {budget}");
            }

            assert!(s.tidy(Some("b"), true).await.failed.is_none());
            assert_eq!(keyring.keys(), ["legacy", "phone:a", "phone:b", "phone:c"], "budget {budget}");
            assert_eq!(keyring.legacy().as_deref(), Some("b"), "the active phone, for an older build");
            assert!(files.keys().is_empty(), "budget {budget}");
            // Nothing left to do.
            let again = s.tidy(Some("b"), true).await;
            assert!(again.failed.is_none() && again.moved == 0);
        }
        assert!(interrupted > 5, "the budgets did cut the migration short");
    }

    /// A keyring that says "stored" and keeps nothing: the old item stays.
    #[tokio::test]
    async fn an_item_that_does_not_read_back_keeps_the_old_one() {
        let keyring = Memory::default();
        keyring.put(&Slot::Legacy, &phone("a", 1));
        keyring.0.drops_writes.set(true);
        let s = store(&[&keyring]);
        assert!(matches!(s.tidy(Some("a"), true).await.failed, Some(SecretError::NotStored)));
        assert_eq!(keyring.keys(), ["legacy"]);
        assert_eq!(key_of(&s, "a").await, Some(1));
        assert!(matches!(s.save_phone(&phone("b", 2)).await, Err(SecretError::NotStored)));
    }

    #[tokio::test]
    async fn an_unreadable_old_item_is_reported_and_left_alone() {
        let keyring = Memory::default();
        keyring.0.items.borrow_mut().insert("legacy".into(), b"garbage".to_vec());
        let s = store(&[&keyring]);
        assert_eq!(s.tidy(None, true).await.moved, 0);
        assert_eq!(s.phones().await, StoredPhones { unreadable: 1, ..Default::default() });
        s.save_phone(&phone("a", 1)).await.unwrap();
        assert!(s.tidy(Some("a"), true).await.failed.is_none(), "never overwritten");
        assert_eq!(keyring.keys(), ["legacy", "phone:a"]);
        s.remove_unreadable_legacy().await.unwrap();
        assert_eq!(keyring.keys(), ["phone:a"]);
    }

    #[tokio::test]
    async fn unpairing_removes_only_that_phone() {
        let (keyring, files) = (Memory::default(), Memory::default());
        for m in [&keyring, &files] {
            m.put(&Slot::Phone("a".into()), &phone("a", 1));
            m.put(&Slot::Phone("b".into()), &phone("b", 2));
        }
        keyring.put(&Slot::Legacy, &phone("a", 1));
        files.put(&Slot::Legacy, &phone("c", 3));
        let s = store(&[&keyring, &files]);
        s.remove_phone("a").await.unwrap();
        assert_eq!(keyring.keys(), ["phone:b"]);
        assert_eq!(files.keys(), ["legacy", "phone:b"]);
        assert_eq!(key_of(&s, "a").await, None);
        s.remove_phone("missing").await.unwrap();
    }

    /// The copy for older builds follows the active phone, and is never the only thing kept of
    /// another one.
    #[tokio::test]
    async fn the_copy_for_older_builds_follows_the_active_phone() {
        let (keyring, files) = (Memory::default(), Memory::default());
        for (p, k) in [("a", 1), ("b", 2)] {
            keyring.put(&Slot::Phone(p.into()), &phone(p, k));
        }
        let s = store(&[&keyring, &files]);
        assert_eq!(s.tidy(Some("a"), true).await.moved, 0);
        assert_eq!(keyring.legacy().as_deref(), Some("a"));
        s.tidy(Some("b"), true).await;
        assert_eq!(keyring.legacy().as_deref(), Some("b"));
        // The older build paired another phone meanwhile: that one is adopted first.
        keyring.put(&Slot::Legacy, &phone("new", 7));
        assert_eq!(s.tidy(Some("b"), true).await.moved, 1);
        assert_eq!((key_of(&s, "new").await, keyring.legacy().as_deref()), (Some(7), Some("b")));
        // The active phone's key is in a file: the older build would read the keyring first.
        files.put(&Slot::Phone("c".into()), &phone("c", 3));
        s.tidy(Some("c"), false).await;
        assert_eq!((keyring.legacy(), files.legacy().as_deref()), (None, Some("c")));
        // Unpaired: gone everywhere.
        s.remove_phone("c").await.unwrap();
        assert!(files.keys().is_empty());
    }

    /// Both items of one phone, as an interim build left them: one phone, nothing to move on any
    /// start, and unpairing takes both.
    #[tokio::test]
    async fn an_old_item_beside_the_new_one_is_one_phone() {
        let keyring = Memory::default();
        keyring.put(&Slot::Legacy, &phone("a", 1));
        keyring.put(&Slot::Phone("a".into()), &phone("a", 1));
        let s = store(&[&keyring, &Memory::default()]);
        for _ in 0..3 {
            let done = s.tidy(Some("a"), true).await;
            assert!(done.moved == 0 && done.failed.is_none());
            assert_eq!(s.phones().await.phones.len(), 1);
        }
        assert_eq!(keyring.keys(), ["legacy", "phone:a"]);
        s.remove_phone("a").await.unwrap();
        assert!(keyring.keys().is_empty());
        assert!(s.phones().await.phones.is_empty());
    }

    /// A keyring that only runs sometimes does not get the files at once.
    #[tokio::test]
    async fn files_stay_until_they_are_asked_into_the_keyring() {
        let (keyring, files) = (Memory::default(), Memory::default());
        files.put(&Slot::Legacy, &phone("a", 1));
        let s = store(&[&keyring, &files]);
        assert!(s.tidy(Some("a"), false).await.failed.is_none());
        assert!(keyring.keys().is_empty());
        assert_eq!(files.keys(), ["legacy", "phone:a"]);
        assert!(s.tidy(Some("a"), true).await.failed.is_none());
        assert_eq!(keyring.keys(), ["legacy", "phone:a"]);
        assert!(files.keys().is_empty());
    }

    /// Without the keyring nothing claims that a phone is not paired, or that its key is gone.
    #[tokio::test]
    async fn a_missing_keyring_is_said_not_guessed() {
        let files = Memory::default();
        files.put(&Slot::Phone("filed".into()), &phone("filed", 1));
        let s = SecretStore { service: false, away: true, ..store(&[&files]) };
        let listed = s.phones().await;
        assert_eq!((listed.phones.len(), listed.trouble), (1, Some(KeyringTrouble::Away)));
        assert_eq!(key_of(&s, "filed").await, Some(1));
        assert!(matches!(s.load_phone("a").await, Err(SecretError::Unavailable)));
        assert!(matches!(s.remove_phone("a").await, Err(SecretError::Unavailable)), "the key is still in the keyring");
        s.remove_phone("filed").await.unwrap();
        assert!(files.keys().is_empty());
    }

    /// One tier failing does not hide what the other one has.
    #[tokio::test]
    async fn a_failing_keyring_does_not_hide_the_files() {
        let (keyring, files) = (Memory::default(), Memory::default());
        keyring.0.budget.set(Some(0));
        files.put(&Slot::Phone("a".into()), &phone("a", 1));
        let s = store(&[&keyring, &files]);
        let listed = s.phones().await;
        assert_eq!(listed.phones.len(), 1);
        assert!(listed.trouble.is_some());
        assert_eq!(key_of(&s, "a").await, Some(1));
        assert!(s.load_phone("b").await.is_err());
    }

    #[tokio::test]
    async fn file_backend_keeps_one_private_file_per_phone() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("data");
        let s = SecretStore::file_only(dir.clone());
        assert_eq!(s.backend(), SecretBackend::File);
        assert!(s.phones().await.phones.is_empty());

        s.save_phone(&device()).await.unwrap();
        s.save_phone(&phone("../../evil", 7)).await.unwrap();
        let phones = dir.join(PHONES_DIR);
        let files: Vec<PathBuf> = std::fs::read_dir(&phones).unwrap().map(|e| e.unwrap().path()).collect();
        assert_eq!(files.len(), 2);
        for f in &files {
            assert_eq!(std::fs::metadata(f).unwrap().permissions().mode() & 0o777, 0o600);
        }
        for d in [&dir, &phones] {
            assert_eq!(std::fs::metadata(d).unwrap().permissions().mode() & 0o777, 0o700);
        }

        let back = s.load_phone("peer-xyz").await.unwrap().unwrap();
        assert_eq!(&*back.secret, &[9u8; 32][..]);
        assert_eq!(back.name, "Phone");
        // F-02: the host is not persisted in the secret.
        assert_eq!(back.last_lan_host, None);

        s.remove_phone("peer-xyz").await.unwrap();
        assert!(s.load_phone("peer-xyz").await.unwrap().is_none());
        assert_eq!(key_of(&s, "../../evil").await, Some(7));
        s.remove_phone("peer-xyz").await.unwrap();
    }

    #[tokio::test]
    async fn the_single_file_of_older_builds_gets_an_own_item_and_stays() {
        let tmp = tempfile::tempdir().unwrap();
        let old = tmp.path().join(FALLBACK_FILE);
        std::fs::write(&old, &*device().encode().unwrap()).unwrap();
        let s = SecretStore::file_only(tmp.path().to_owned());
        assert_eq!(key_of(&s, "peer-xyz").await, Some(9), "readable before the migration");
        assert_eq!(s.tidy(Some("peer-xyz"), true).await.moved, 1);
        assert_eq!(s.tidy(Some("peer-xyz"), true).await.moved, 0, "not again on every start");
        assert_eq!(key_of(&s, "peer-xyz").await, Some(9));
        // What the previous build reads.
        let copy = PairedDevice::decode(&std::fs::read(&old).unwrap()).unwrap();
        assert_eq!((copy.peer_id.as_str(), copy.secret[0]), ("peer-xyz", 9));
        s.remove_phone("peer-xyz").await.unwrap();
        assert!(!old.exists(), "unpairing leaves nothing behind");
    }

    #[tokio::test]
    async fn corrupt_file_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let s = SecretStore::file_only(tmp.path().to_owned());
        s.save_phone(&device()).await.unwrap();
        let file = std::fs::read_dir(tmp.path().join(PHONES_DIR)).unwrap().next().unwrap().unwrap().path();
        std::fs::write(file, b"garbage").unwrap();
        assert!(matches!(s.load_phone("peer-xyz").await, Err(SecretError::Codec(_))));
        assert_eq!(s.phones().await.unreadable, 1);
    }

    #[tokio::test]
    async fn no_home_folder_fails_closed() {
        let s = store(&[]);
        assert!(s.dir().is_none());
        assert!(s.load_phone("a").await.unwrap().is_none());
        assert!(matches!(s.save_phone(&device()).await, Err(SecretError::Io(_))));
        s.remove_phone("a").await.unwrap();
    }

    fn device() -> PairedDevice {
        PairedDevice {
            secret: Zeroizing::new(vec![9u8; 32]),
            peer_id: "peer-xyz".into(),
            name: "Phone".into(),
            last_lan_host: Some("192.168.1.2".into()),
        }
    }

    #[test]
    fn debug_redacts_secret() {
        let s = format!("{:?}", device());
        assert!(s.contains("secret_len: 32"));
        assert!(!s.contains("[9"));
    }
}

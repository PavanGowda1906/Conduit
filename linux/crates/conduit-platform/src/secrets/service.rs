//! Minimal `org.freedesktop.secrets` client over zbus (gnome-keyring, KWallet 6, KeePassXC).
//!
//! Only what the pairing items need: open a session, search by attributes, unlock (with the
//! service's own prompt), read, create-or-replace in the default collection, delete.
//!
//! The session uses the spec's `plain` algorithm: the payload crosses the per-user session bus
//! unencrypted, which is what most clients do and is no weaker than the bus itself (any process
//! that can read the session bus as this user can also ask the service for the item). The
//! secret bytes are wiped from our buffers after use; the D-Bus message buffers are dropped
//! immediately.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use zbus::Connection;
use zeroize::{Zeroize, Zeroizing};
use zvariant::{OwnedObjectPath, OwnedValue, Type, Value};

use super::{SecretError, Slot};
use crate::dbus;

pub(crate) const BUS_NAME: &str = "org.freedesktop.secrets";
const SERVICE_PATH: &str = "/org/freedesktop/secrets";
const SERVICE_IFACE: &str = "org.freedesktop.Secret.Service";
const COLLECTION_IFACE: &str = "org.freedesktop.Secret.Collection";
const ITEM_IFACE: &str = "org.freedesktop.Secret.Item";
const PROMPT_IFACE: &str = "org.freedesktop.Secret.Prompt";
/// How long an unlock prompt may stay open before it is dismissed.
const PROMPT_TIMEOUT: Duration = Duration::from_secs(120);

/// The keyring's own window is open and waits for its password.
static ASKING: AtomicBool = AtomicBool::new(false);

pub fn is_asking() -> bool {
    ASKING.load(Ordering::Relaxed)
}

struct Asking;

impl Asking {
    fn start() -> Self {
        ASKING.store(true, Ordering::Relaxed);
        Asking
    }
}

impl Drop for Asking {
    fn drop(&mut self) {
        ASKING.store(false, Ordering::Relaxed);
    }
}

/// How long a service that has yet to be started may take to answer.
const START_TIMEOUT: Duration = Duration::from_secs(10);
/// It did not start in that time. Every store asks anew, and waiting each time held up the connection to the phone;
/// from now on only a service that is there is asked.
static DID_NOT_START: AtomicBool = AtomicBool::new(false);
/// Quiet time that ends a burst of signals.
const SETTLE: Duration = Duration::from_millis(300);

/// Attributes that identify Conduit's pairing item (not secret; visible in Seahorse).
const ATTR_APPLICATION: (&str, &str) = ("application", "conduit");
/// The single item of builds that knew one phone only.
const ACCOUNT_LEGACY: &str = "paired-device";
/// One item per phone, told apart by its `peer` attribute.
const ACCOUNT_PHONE: &str = "phone";
const ITEM_LABEL: &str = "Conduit phone pairing";

/// The spec's `Secret` struct. The value buffer is wiped on drop.
#[derive(Serialize, Deserialize, Type)]
#[zvariant(signature = "(oayays)")]
pub(super) struct SecretValue {
    session: OwnedObjectPath,
    parameters: Vec<u8>,
    value: Vec<u8>,
    content_type: String,
}

#[cfg(test)]
impl SecretValue {
    pub(super) fn for_test(session: OwnedObjectPath, value: Vec<u8>) -> Self {
        SecretValue { session, parameters: Vec::new(), value, content_type: String::new() }
    }
}

impl Drop for SecretValue {
    fn drop(&mut self) {
        self.value.zeroize();
    }
}

fn attributes(slot: &Slot) -> HashMap<&str, &str> {
    match slot {
        Slot::Legacy => HashMap::from([ATTR_APPLICATION, ("account", ACCOUNT_LEGACY)]),
        Slot::Phone(peer) => {
            HashMap::from([ATTR_APPLICATION, ("account", ACCOUNT_PHONE), ("peer", peer.as_str())])
        }
    }
}

/// Matches the items of every phone.
fn all_phones() -> HashMap<&'static str, &'static str> {
    HashMap::from([ATTR_APPLICATION, ("account", ACCOUNT_PHONE)])
}

fn is_root(path: &OwnedObjectPath) -> bool {
    path.as_str() == "/"
}

/// A service is there, or can be started as far as is known.
pub(crate) async fn is_available(conn: &Connection) -> bool {
    dbus::name_has_owner(conn, BUS_NAME).await
        || (!DID_NOT_START.load(Ordering::Relaxed) && dbus::name_available(conn, BUS_NAME).await)
}

pub(crate) struct SecretServiceClient {
    conn: Connection,
    session: OwnedObjectPath,
    /// No prompt is shown: whatever needs one fails with [`SecretError::Locked`]. Also set once
    /// the user dismissed (or missed) a prompt, so that one task never asks twice.
    quiet: AtomicBool,
}

impl SecretServiceClient {
    /// Connects to the session bus and opens a `plain` session. Fails when no Secret Service is
    /// running or activatable.
    pub(crate) async fn connect(conn: Connection) -> Result<Self, SecretError> {
        Self::connect_within(START_TIMEOUT, conn).await
    }

    pub(super) async fn connect_within(limit: Duration, conn: Connection) -> Result<Self, SecretError> {
        if !is_available(&conn).await {
            return Err(SecretError::Unavailable);
        }
        let service = dbus::proxy(&conn, BUS_NAME, SERVICE_PATH, SERVICE_IFACE).await?;
        let (_output, session): (OwnedValue, OwnedObjectPath) =
            tokio::time::timeout(limit, service.call("OpenSession", &("plain", Value::from(""))))
                .await
                .map_err(|_| {
                    DID_NOT_START.store(true, Ordering::Relaxed);
                    SecretError::Unavailable
                })??;
        Ok(SecretServiceClient { conn, session, quiet: AtomicBool::new(false) })
    }

    pub(crate) fn never_ask(&self) {
        self.quiet.store(true, Ordering::Relaxed);
    }

    async fn service(&self) -> Result<zbus::Proxy<'_>, SecretError> {
        Ok(dbus::proxy(&self.conn, BUS_NAME, SERVICE_PATH, SERVICE_IFACE).await?)
    }

    /// Every matching item, unlocking locked ones first (may show the keyring's prompt).
    async fn find_unlocked_items(&self, attributes: HashMap<&str, &str>) -> Result<Vec<OwnedObjectPath>, SecretError> {
        let service = self.service().await?;
        let (mut unlocked, locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) =
            service.call("SearchItems", &attributes).await?;
        if !locked.is_empty() {
            unlocked.extend(self.unlock(&locked).await?);
        }
        Ok(unlocked)
    }

    /// `Service.Unlock`, running the prompt if the service asks for one. Returns the objects
    /// that are unlocked now.
    async fn unlock(&self, objects: &[OwnedObjectPath]) -> Result<Vec<OwnedObjectPath>, SecretError> {
        let service = self.service().await?;
        let (unlocked, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) =
            service.call("Unlock", &objects.to_vec()).await?;
        if is_root(&prompt) {
            return Ok(unlocked);
        }
        self.run_prompt(&prompt).await?;
        // After the prompt every requested object is unlocked (or the prompt was dismissed).
        Ok(objects.to_vec())
    }

    /// Shows a service prompt and waits for `Completed`.
    async fn run_prompt(&self, prompt: &OwnedObjectPath) -> Result<(), SecretError> {
        let proxy = dbus::proxy(&self.conn, BUS_NAME, prompt.clone(), PROMPT_IFACE).await?;
        if self.quiet.load(Ordering::Relaxed) {
            let _ = proxy.call_method("Dismiss", &()).await;
            return Err(SecretError::Locked);
        }
        let mut completed = proxy.receive_signal("Completed").await?;
        // Empty window id: the service picks its own placement.
        let asking = Asking::start();
        proxy.call_method("Prompt", &"").await?;
        let answer = tokio::time::timeout(PROMPT_TIMEOUT, completed.next()).await;
        drop(asking);
        let result = match answer {
            Ok(Some(msg)) => {
                let (dismissed, _result): (bool, OwnedValue) = msg.body().deserialize()?;
                if dismissed {
                    Err(SecretError::PromptDismissed)
                } else {
                    Ok(())
                }
            }
            Ok(None) => Err(SecretError::PromptDismissed),
            Err(_) => {
                let _ = proxy.call_method("Dismiss", &()).await;
                Err(SecretError::PromptTimeout)
            }
        };
        if result.is_err() {
            self.never_ask();
        }
        result
    }

    /// The stored payload, or `None` when there is no item.
    pub(crate) async fn load(&self, slot: &Slot) -> Result<Option<Zeroizing<Vec<u8>>>, SecretError> {
        let items = self.find_unlocked_items(attributes(slot)).await?;
        let Some(item) = items.into_iter().next() else { return Ok(None) };
        self.read_item(item).await.map(Some)
    }

    /// The payload of every phone's item.
    pub(crate) async fn load_all(&self) -> Result<Vec<Zeroizing<Vec<u8>>>, SecretError> {
        let mut out = Vec::new();
        for item in self.find_unlocked_items(all_phones()).await? {
            out.push(self.read_item(item).await?);
        }
        Ok(out)
    }

    async fn read_item(&self, item: OwnedObjectPath) -> Result<Zeroizing<Vec<u8>>, SecretError> {
        let proxy = dbus::proxy(&self.conn, BUS_NAME, item, ITEM_IFACE).await?;
        let mut secret: SecretValue = proxy.call("GetSecret", &self.session).await?;
        Ok(Zeroizing::new(std::mem::take(&mut secret.value)))
    }

    /// Creates or replaces the item in the default collection.
    pub(crate) async fn save(&self, slot: &Slot, payload: &[u8]) -> Result<(), SecretError> {
        let service = self.service().await?;
        let collection: OwnedObjectPath = service.call("ReadAlias", &"default").await?;
        if is_root(&collection) {
            return Err(SecretError::NoDefaultCollection);
        }
        self.unlock(std::slice::from_ref(&collection)).await?;

        let properties: HashMap<&str, Value<'_>> = HashMap::from([
            ("org.freedesktop.Secret.Item.Label", Value::from(ITEM_LABEL)),
            ("org.freedesktop.Secret.Item.Attributes", Value::from(attributes(slot))),
        ]);
        let secret = SecretValue {
            session: self.session.clone(),
            parameters: Vec::new(),
            value: payload.to_vec(),
            content_type: "application/octet-stream".to_owned(),
        };
        let proxy = dbus::proxy(&self.conn, BUS_NAME, collection, COLLECTION_IFACE).await?;
        let (_item, prompt): (OwnedObjectPath, OwnedObjectPath) =
            proxy.call("CreateItem", &(properties, &secret, true)).await?;
        drop(secret);
        if !is_root(&prompt) {
            self.run_prompt(&prompt).await?;
        }
        Ok(())
    }

    /// Deletes the item. Missing items are not an error.
    pub(crate) async fn clear(&self, slot: &Slot) -> Result<(), SecretError> {
        for item in self.find_unlocked_items(attributes(slot)).await? {
            let proxy = dbus::proxy(&self.conn, BUS_NAME, item, ITEM_IFACE).await?;
            let prompt: OwnedObjectPath = proxy.call("Delete", &()).await?;
            if !is_root(&prompt) {
                self.run_prompt(&prompt).await?;
            }
        }
        Ok(())
    }
}

/// Sends whenever the Secret Service comes, goes or says anything (a collection was unlocked, a
/// database was opened). Ends when the receiver is dropped or the bus goes away.
pub(crate) async fn watch(conn: Connection, tx: tokio::sync::mpsc::UnboundedSender<()>) -> zbus::Result<()> {
    let owner = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender("org.freedesktop.DBus")?
        .interface("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .arg(0, BUS_NAME)?
        .build();
    let own = zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal).sender(BUS_NAME)?.build();
    let mut owner = zbus::MessageStream::for_match_rule(owner, &conn, None).await?;
    let mut own = zbus::MessageStream::for_match_rule(own, &conn, None).await?;
    // It may have come up while the rules were being added.
    if dbus::name_has_owner(&conn, BUS_NAME).await && tx.send(()).is_err() {
        return Ok(());
    }
    loop {
        tokio::select! {
            _ = tx.closed() => return Ok(()),
            m = owner.next() => if m.is_none() { return Ok(()) },
            m = own.next() => if m.is_none() { return Ok(()) },
        }
        // One database being opened is a burst of signals.
        let burst = async { while tokio::time::timeout(SETTLE, own.next()).await.is_ok_and(|m| m.is_some()) {} };
        let _ = tokio::time::timeout(4 * SETTLE, burst).await;
        if tx.send(()).is_err() {
            return Ok(());
        }
    }
}

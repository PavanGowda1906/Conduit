//! The Secret Service client against a pretend service on a private bus. The user's own bus and
//! keyring are never touched.

use std::collections::HashMap;
use std::io::BufRead;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use zbus::object_server::SignalEmitter;
use zbus::Connection;
use zvariant::{OwnedObjectPath, OwnedValue, Value};

use super::service::{self, is_asking, SecretServiceClient, SecretValue, BUS_NAME};
use super::{KeyringTrouble, PairedDevice, SecretError, SecretStore};

/// A bus of its own; ends with the test.
struct Bus(Child, String);

impl Bus {
    /// `dir`: for the socket. The configuration names no service folder: the bus must not start
    /// the keyring that is installed here.
    fn start(dir: &std::path::Path) -> Option<Bus> {
        Self::start_with(dir, "")
    }

    /// `more`: further lines of the configuration.
    fn start_with(dir: &std::path::Path, more: &str) -> Option<Bus> {
        let config = dir.join("bus.conf");
        std::fs::write(
            &config,
            format!(
                "<!DOCTYPE busconfig PUBLIC \"-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN\" \
                 \"http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd\"><busconfig><type>session</type>\
                 <listen>unix:path={}/bus</listen><auth>EXTERNAL</auth><policy context=\"default\">\
                 <allow send_destination=\"*\" eavesdrop=\"true\"/><allow eavesdrop=\"true\"/><allow own=\"*\"/>\
                 </policy>{more}</busconfig>",
                dir.display()
            ),
        )
        .ok()?;
        let mut child = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--nopidfile", "--print-address=1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut address = String::new();
        std::io::BufReader::new(child.stdout.take()?).read_line(&mut address).ok()?;
        Some(Bus(child, address.trim().to_owned()))
    }

    async fn connect(&self) -> Connection {
        zbus::connection::Builder::address(self.1.as_str()).unwrap().build().await.unwrap()
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[derive(Default)]
struct Keyring {
    locked: bool,
    prompts: usize,
    /// `is_asking` was true during the prompt.
    told: bool,
    payload: Vec<u8>,
}

type Shared = Arc<Mutex<Keyring>>;

fn path(p: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(p.to_owned()).unwrap()
}

struct Service(Shared);

#[zbus::interface(name = "org.freedesktop.Secret.Service")]
impl Service {
    fn open_session(&self, _algorithm: String, _input: OwnedValue) -> (OwnedValue, OwnedObjectPath) {
        (OwnedValue::try_from(Value::from("")).unwrap(), path("/session"))
    }

    fn search_items(&self, attributes: HashMap<String, String>) -> (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) {
        let k = self.0.lock().unwrap();
        let hit = if attributes["account"] == "phone" { vec![path("/item")] } else { Vec::new() };
        if k.locked { (Vec::new(), hit) } else { (hit, Vec::new()) }
    }

    fn unlock(&self, _objects: Vec<OwnedObjectPath>) -> (Vec<OwnedObjectPath>, OwnedObjectPath) {
        (Vec::new(), path("/prompt"))
    }

    #[zbus(signal)]
    async fn collection_changed(emitter: &SignalEmitter<'_>, collection: OwnedObjectPath) -> zbus::Result<()>;
}

/// The user always closes it.
struct Prompt(Shared);

#[zbus::interface(name = "org.freedesktop.Secret.Prompt")]
impl Prompt {
    async fn prompt(&self, _window: String, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        {
            let mut k = self.0.lock().unwrap();
            k.prompts += 1;
            k.told = is_asking();
        }
        let _ = Self::completed(&emitter, true, OwnedValue::try_from(Value::from("")).unwrap()).await;
    }

    fn dismiss(&self) {}

    #[zbus(signal)]
    async fn completed(emitter: &SignalEmitter<'_>, dismissed: bool, result: OwnedValue) -> zbus::Result<()>;
}

struct Item(Shared);

#[zbus::interface(name = "org.freedesktop.Secret.Item")]
impl Item {
    fn get_secret(&self, session: OwnedObjectPath) -> (SecretValue,) {
        (SecretValue::for_test(session, self.0.lock().unwrap().payload.clone()),)
    }
}

async fn serve(bus: &Bus, keyring: &Shared) -> Connection {
    let conn = bus.connect().await;
    let at = conn.object_server();
    at.at("/org/freedesktop/secrets", Service(Arc::clone(keyring))).await.unwrap();
    at.at("/prompt", Prompt(Arc::clone(keyring))).await.unwrap();
    at.at("/item", Item(Arc::clone(keyring))).await.unwrap();
    conn.request_name(BUS_NAME).await.unwrap();
    conn
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_keyring_that_is_missing_locked_and_opened_later() {
    let tmp = tempfile::tempdir().unwrap();
    let Some(bus) = Bus::start(tmp.path()) else {
        assert!(std::env::var_os("CI").is_none(), "these tests have to run on GitHub, and dbus-daemon is missing");
        eprintln!("skipped: dbus-daemon is not installed");
        return;
    };
    let client = bus.connect().await;
    let open = || async { SecretStore::with(SecretServiceClient::connect(client.clone()).await, Ok(tmp.path().join("data"))) };

    // Nobody there yet.
    let s = open().await;
    assert_eq!(s.phones().await.trouble, Some(KeyringTrouble::Away));
    assert!(matches!(s.load_phone("a").await, Err(SecretError::Unavailable)));

    let (tx, mut events) = tokio::sync::mpsc::unbounded_channel();
    let watcher = tokio::spawn(service::watch(bus.connect().await, tx));
    assert!(tokio::time::timeout(Duration::from_millis(300), events.recv()).await.is_err(), "nothing happened yet");

    // It comes up, locked.
    let device = PairedDevice { secret: zeroize::Zeroizing::new(vec![5; 32]), peer_id: "a".into(), name: "A".into(), last_lan_host: None };
    let keyring: Shared = Arc::new(Mutex::new(Keyring { locked: true, prompts: 0, told: false, payload: device.encode().unwrap().to_vec() }));
    let server = serve(&bus, &keyring).await;
    tokio::time::timeout(Duration::from_secs(5), events.recv()).await.expect("told that it is there");
    let prompts = || keyring.lock().unwrap().prompts;

    let s = open().await.quiet();
    assert_eq!(s.phones().await.trouble, Some(KeyringTrouble::Locked { dismissed: false }));
    assert!(matches!(s.load_phone("a").await, Err(SecretError::Locked)));
    assert!(matches!(s.remove_phone("a").await, Err(SecretError::Locked)));
    assert_eq!(prompts(), 0, "nobody was asked");

    // Asked once, dismissed: the rest of the work does not ask again.
    let s = open().await;
    assert_eq!(s.phones().await.trouble, Some(KeyringTrouble::Locked { dismissed: true }));
    assert!(s.load_phone("a").await.is_err());
    assert!(s.tidy(Some("a"), true).await.failed.is_some());
    assert_eq!(prompts(), 1);
    assert!(keyring.lock().unwrap().told, "the app can say that the keyring asks");
    assert!(!is_asking());

    // The user unlocks it in their keyring manager.
    while events.try_recv().is_ok() {}
    keyring.lock().unwrap().locked = false;
    let emitter = SignalEmitter::new(&server, "/org/freedesktop/secrets").unwrap();
    Service::collection_changed(&emitter, path("/collection")).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), events.recv()).await.expect("told that it changed");
    let s = open().await.quiet();
    let listed = s.phones().await;
    assert_eq!((listed.phones.len(), listed.trouble), (1, None));
    assert_eq!(s.load_phone("a").await.unwrap().unwrap().secret[0], 5);
    assert_eq!(prompts(), 1);

    drop(events);
    tokio::time::timeout(Duration::from_secs(5), watcher).await.expect("the watcher ends").unwrap().unwrap();
}

/// A keyring that is installed but does not come up holds up the first store only, and is used once it is there.
#[tokio::test]
async fn a_keyring_that_does_not_start_is_waited_for_once() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("k.service"), format!("[D-BUS Service]\nName={BUS_NAME}\nExec=/bin/sleep 30\n")).unwrap();
    let Some(bus) = Bus::start_with(dir.path(), &format!("<servicedir>{}</servicedir>", dir.path().display())) else {
        assert!(std::env::var_os("CI").is_none(), "these tests have to run on GitHub, and dbus-daemon is missing");
        eprintln!("skipped: dbus-daemon is not installed");
        return;
    };
    let on = &bus;
    let ask = |limit| async move { SecretServiceClient::connect_within(limit, on.connect().await).await.is_ok() };
    assert!(!ask(Duration::from_millis(500)).await);
    // It would take this long to give up, were it asked.
    let long = Duration::from_secs(60);
    assert!(!tokio::time::timeout(Duration::from_secs(20), ask(long)).await.expect("not waited for again"));
    let _service = serve(&bus, &Shared::default()).await;
    assert!(ask(long).await);
}

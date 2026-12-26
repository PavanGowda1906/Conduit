//! Finds the phone over Bluetooth LE when the network doesn't: the phone's advert carries a token that rotates every
//! 15 minutes and only this pairing recognises; on a match it is connected, sent a fresh challenge, and answers with
//! its addresses sealed with the pairing key. All crypto is in `conduit_protocol::ble`, and the handshake over the
//! network still decides who the phone is.
//!
//! Goes through BlueZ on the system bus. It listens in short turns, because a radio that searches all the time makes
//! Bluetooth headphones stutter. Content-free logging: outcomes and counts, never an address, token or key.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use conduit_protocol::ble::{
    encode_ble_challenge, new_ble_mac_nonce, BleKeys, BLE_CANDIDATES_CHAR_UUID, BLE_SERVICE_UUID, BLE_VERSION,
};
use tokio::sync::{mpsc, watch};
use zbus::Connection;
use zvariant::{OwnedObjectPath, OwnedValue, Value};

use crate::dbus::proxy;
use crate::lan::EndpointCandidate;

const BLUEZ: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const SERVICE: &str = "org.bluez.GattService1";
const CHARACTERISTIC: &str = "org.bluez.GattCharacteristic1";

/// One turn of listening, and how often it looks at what was heard.
const LISTEN: Duration = Duration::from_secs(10);
const LOOK: Duration = Duration::from_millis(700);
const EXCHANGE: Duration = Duration::from_secs(15);
/// Without a Bluetooth adapter that is switched on.
const NO_RADIO: Duration = Duration::from_secs(30);

/// How often the phone is asked.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    /// Between two answers; doubles up to [`Pace::MOST`] while they bring nothing new: the phone is near but not
    /// reachable over the network, and asking again only wakes its radio.
    pub ask: Duration,
    /// Pauses between turns of listening while the phone isn't heard: the first one, and the longest.
    pub pause: (Duration, Duration),
}

impl Pace {
    const MOST: Duration = Duration::from_secs(600);
    /// For the paired phone.
    pub const PAIRED: Pace = Pace {
        ask: Duration::from_secs(60),
        pause: (Duration::from_secs(5), Duration::from_secs(60)),
    };
    /// While a pairing code is on the screen.
    pub const PAIRING: Pace = Pace {
        ask: Duration::from_secs(5),
        pause: (Duration::from_secs(1), Duration::from_secs(1)),
    };
}

/// When to ask and when to listen again (pure).
struct Turns {
    pace: Pace,
    ask: Duration,
    pause: Duration,
    last: Vec<EndpointCandidate>,
}

impl Turns {
    fn new(pace: Pace) -> Turns {
        Turns { pace, ask: pace.ask, pause: pace.pause.0, last: Vec::new() }
    }

    /// The pause after a turn in which the phone wasn't heard.
    fn silence(&mut self) -> Duration {
        let now = self.pause;
        self.pause = (now * 2).min(self.pace.pause.1);
        now
    }

    /// The pause after asking the phone; `None`: it gave no answer.
    fn asked(&mut self, answer: Option<&[EndpointCandidate]>) -> Duration {
        self.pause = self.pace.pause.0;
        if let Some(answer) = answer {
            self.ask = if self.last == answer { (self.ask * 2).min(Pace::MOST) } else { self.pace.ask };
            self.last = answer.to_vec();
        }
        self.ask
    }
}

/// A running search. Dropping it ends it; a question that is under way is finished first, so no connection is left.
pub struct Finder {
    _stop: watch::Sender<()>,
}

/// Searches for the phone of `keys` until the [`Finder`] is dropped. Every answer goes to the receiver.
pub fn find(rt: &tokio::runtime::Handle, keys: Arc<BleKeys>, pace: Pace) -> (Finder, mpsc::UnboundedReceiver<Vec<EndpointCandidate>>) {
    let (stop, stopped) = watch::channel(());
    let (tx, rx) = mpsc::unbounded_channel();
    rt.spawn(async move {
        let mut stopped = stopped;
        let mut turns = Turns::new(pace);
        loop {
            let pause = match turn(&keys, &mut stopped).await {
                Heard::Stopped => return,
                Heard::NoRadio => NO_RADIO,
                Heard::Nothing => turns.silence(),
                Heard::Phone(answer) => {
                    log::info!("bluetooth: phone in range, {} addresses", answer.as_ref().map_or(0, Vec::len));
                    let pause = turns.asked(answer.as_deref());
                    if answer.is_some_and(|a| !a.is_empty() && tx.send(a).is_err()) {
                        return;
                    }
                    pause
                }
            };
            tokio::select! {
                _ = stopped.changed() => return,
                () = tokio::time::sleep(pause) => {}
            }
        }
    });
    (Finder { _stop: stop }, rx)
}

enum Heard {
    Stopped,
    NoRadio,
    Nothing,
    /// The phone was there; `None`: it didn't answer, or not for this pairing.
    Phone(Option<Vec<EndpointCandidate>>),
}

/// Whether this computer has Bluetooth at all. Asked first, so BlueZ isn't started for nothing.
fn has_radio() -> bool {
    std::fs::read_dir("/sys/class/bluetooth").is_ok_and(|mut d| d.next().is_some())
}

/// One turn. Its own connection: BlueZ ends the search with it whatever happens here.
async fn turn(keys: &BleKeys, stopped: &mut watch::Receiver<()>) -> Heard {
    if !has_radio() {
        return Heard::NoRadio;
    }
    let Ok(bus) = Connection::system().await else { return Heard::NoRadio };
    turn_on(&bus, keys, stopped, LISTEN).await.unwrap_or_else(|e| {
        log::info!("bluetooth: {}", reason(&e));
        Heard::NoRadio
    })
}

async fn turn_on(bus: &Connection, keys: &BleKeys, stopped: &mut watch::Receiver<()>, listen: Duration) -> zbus::Result<Heard> {
    let Some(adapter) = objects(bus).await?.adapter() else { return Ok(Heard::NoRadio) };
    let radio = proxy(bus, BLUEZ, adapter.as_ref(), ADAPTER).await?;
    let filter = HashMap::from([("Transport", Value::from("le")), ("DuplicateData", Value::from(true))]);
    radio.call_method("SetDiscoveryFilter", &(filter,)).await?;
    radio.call_method("StartDiscovery", &()).await?;
    let heard = tokio::select! {
        _ = stopped.changed() => Ok(None),
        phone = hear(bus, &adapter, keys, listen) => phone.map(Some),
    };
    let _ = radio.call_method("StopDiscovery", &()).await;
    Ok(match heard? {
        None => Heard::Stopped,
        Some(None) => Heard::Nothing,
        Some(Some(phone)) => {
            let answer = tokio::time::timeout(EXCHANGE, ask(bus, &phone, keys)).await;
            hang_up(bus, &radio, &phone).await;
            Heard::Phone(match answer {
                Ok(Ok(list)) => list,
                Ok(Err(e)) => {
                    log::info!("bluetooth: {}", reason(&e));
                    None
                }
                Err(_) => None,
            })
        }
    })
}

/// A device in range that recognisably is the phone.
struct Phone {
    path: OwnedObjectPath,
    /// The user connected or paired it: it isn't disconnected or removed.
    connected: bool,
    kept: bool,
}

/// Listens until the phone is heard or `listen` is over.
async fn hear(bus: &Connection, adapter: &OwnedObjectPath, keys: &BleKeys, listen: Duration) -> zbus::Result<Option<Phone>> {
    let end = Instant::now() + listen;
    loop {
        if let Some(phone) = objects(bus).await?.phone(adapter, keys) {
            return Ok(Some(phone));
        }
        if Instant::now() >= end {
            return Ok(None);
        }
        tokio::time::sleep(LOOK).await;
    }
}

/// Connects, and asks every Conduit service on the phone (an older phone app can run its paired beacon beside a
/// pairing one) until an answer opens.
async fn ask(bus: &Connection, phone: &Phone, keys: &BleKeys) -> zbus::Result<Option<Vec<EndpointCandidate>>> {
    let device = proxy(bus, BLUEZ, phone.path.as_ref(), DEVICE).await?;
    if !phone.connected {
        device.call_method("Connect", &()).await?;
    }
    let questions = loop {
        let now = objects(bus).await?;
        let q = now.questions(&phone.path);
        if !q.is_empty() || now.flag(&phone.path, DEVICE, "ServicesResolved") {
            break q;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    for path in questions {
        let Ok(nonce) = new_ble_mac_nonce() else { return Ok(None) };
        let at = proxy(bus, BLUEZ, path.as_ref(), CHARACTERISTIC).await?;
        let with_answer = HashMap::from([("type", Value::from("request"))]);
        if at.call_method("WriteValue", &(encode_ble_challenge(&nonce), with_answer)).await.is_err() {
            continue;
        }
        let Ok(reply) = at.call_method("ReadValue", &(HashMap::<&str, Value<'_>>::new(),)).await else { continue };
        let sealed: Vec<u8> = reply.body().deserialize()?;
        if let Ok(list) = keys.open_candidates(&nonce, &sealed) {
            return Ok(Some(list.iter().map(|c| EndpointCandidate::new(c.ip.to_string(), c.port)).collect()));
        }
    }
    Ok(None)
}

/// Leaves Bluetooth as it was: the phone's address changes all the time, so each would stay in the desktop's list.
async fn hang_up(bus: &Connection, radio: &zbus::Proxy<'_>, phone: &Phone) {
    if phone.connected {
        return;
    }
    if let Ok(device) = proxy(bus, BLUEZ, phone.path.as_ref(), DEVICE).await {
        let _ = device.call_method("Disconnect", &()).await;
    }
    if !phone.kept {
        let _ = radio.call_method("RemoveDevice", &(&phone.path,)).await;
    }
}

/// The error's name only: BlueZ's texts can hold a device address.
fn reason(e: &zbus::Error) -> String {
    match e {
        zbus::Error::MethodError(name, _, _) => name.to_string(),
        _ => "no answer from BlueZ".into(),
    }
}

type Interfaces = HashMap<String, HashMap<String, OwnedValue>>;

/// Everything BlueZ knows.
struct Objects(HashMap<OwnedObjectPath, Interfaces>);

async fn objects(bus: &Connection) -> zbus::Result<Objects> {
    let all = proxy(bus, BLUEZ, "/", "org.freedesktop.DBus.ObjectManager").await?;
    all.call("GetManagedObjects", &()).await.map(Objects)
}

impl Objects {
    fn get(&self, path: &OwnedObjectPath, interface: &str, key: &str) -> Option<&Value<'static>> {
        self.0.get(path)?.get(interface)?.get(key).map(|v| &**v)
    }

    fn flag(&self, path: &OwnedObjectPath, interface: &str, key: &str) -> bool {
        matches!(self.get(path, interface, key), Some(Value::Bool(true)))
    }

    fn is(&self, path: &OwnedObjectPath, interface: &str, uuid: &str) -> bool {
        matches!(self.get(path, interface, "UUID"), Some(Value::Str(u)) if u.eq_ignore_ascii_case(uuid))
    }

    /// The first adapter that is switched on.
    fn adapter(&self) -> Option<OwnedObjectPath> {
        self.0.keys().filter(|p| self.flag(p, ADAPTER, "Powered")).min_by_key(|p| p.as_str().to_owned()).cloned()
    }

    fn phone(&self, adapter: &OwnedObjectPath, keys: &BleKeys) -> Option<Phone> {
        let below = format!("{}/", adapter.as_str());
        let path = self.0.keys().find(|p| {
            p.as_str().starts_with(&below)
                // Only devices heard in this search have a signal strength.
                && self.get(p, DEVICE, "RSSI").is_some()
                && self.service_data(p).is_some_and(|d| is_phone(&d, keys))
        })?;
        let flag = |key| self.flag(path, DEVICE, key);
        Some(Phone { connected: flag("Connected"), kept: flag("Paired") || flag("Trusted"), path: path.clone() })
    }

    fn service_data(&self, path: &OwnedObjectPath) -> Option<Vec<u8>> {
        let Value::Dict(all) = self.get(path, DEVICE, "ServiceData")? else { return None };
        let data = all.iter().find(|(uuid, _)| matches!(uuid, Value::Str(u) if u.eq_ignore_ascii_case(BLE_SERVICE_UUID)))?.1;
        let data = if let Value::Value(inner) = data { inner } else { data };
        let Value::Array(bytes) = data else { return None };
        bytes.iter().map(|b| if let Value::U8(b) = b { Some(*b) } else { None }).collect()
    }

    /// Where the phone takes a challenge.
    fn questions(&self, device: &OwnedObjectPath) -> Vec<OwnedObjectPath> {
        let below = format!("{}/", device.as_str());
        let mut found: Vec<_> = self
            .0
            .keys()
            .filter(|p| p.as_str().starts_with(&below) && self.is(p, CHARACTERISTIC, BLE_CANDIDATES_CHAR_UUID))
            .filter(|p| {
                let Some(Value::ObjectPath(service)) = self.get(p, CHARACTERISTIC, "Service") else { return false };
                self.is(&service.clone().into(), SERVICE, BLE_SERVICE_UUID)
            })
            .cloned()
            .collect();
        found.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        found
    }
}

fn is_phone(data: &[u8], keys: &BleKeys) -> bool {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    matches!(data.split_first(), Some((&BLE_VERSION, token)) if keys.matches(token, now))
}

#[cfg(test)]
#[path = "bluetooth_tests.rs"]
mod tests;

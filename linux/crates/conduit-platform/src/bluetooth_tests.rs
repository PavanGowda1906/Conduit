//! A BlueZ made of zbus objects, on a private connection: no bus daemon and no radio.

use super::*;
use conduit_protocol::ble::{ble_slot, decode_ble_challenge, BleCandidate, BLE_PHONE_NONCE_LEN};
use std::net::Ipv4Addr;
use std::sync::Mutex;

const DEV: &str = "/org/bluez/hci0/dev_AA";

fn path(p: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(p.to_owned()).unwrap()
}

fn owned(v: impl Into<Value<'static>>) -> OwnedValue {
    OwnedValue::try_from(v.into()).unwrap()
}

/// What happened, in order, and what the phone is like.
#[derive(Default)]
struct World {
    did: Vec<&'static str>,
    keys: Option<BleKeys>,
    connected: bool,
    paired: bool,
    challenge: Vec<u8>,
    /// Another pairing's service comes first and answers for its own key.
    stranger_first: bool,
}

type Shared = Arc<Mutex<World>>;

struct Tree(Shared);

#[zbus::interface(name = "org.freedesktop.DBus.ObjectManager")]
impl Tree {
    fn get_managed_objects(&self) -> HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>> {
        let w = self.0.lock().unwrap();
        let mut all = HashMap::new();
        let mut put = |at: &str, interface: &str, props: Vec<(&str, OwnedValue)>| {
            let props = props.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
            all.insert(path(at), HashMap::from([(interface.to_owned(), props)]));
        };
        put("/org/bluez/hci0", ADAPTER, vec![("Powered", owned(true))]);
        put("/org/bluez/hci0/dev_BB", DEVICE, vec![("RSSI", owned(-50i16))]);
        if let Some(keys) = w.keys.as_ref().filter(|_| w.did.contains(&"search")) {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
            let mut data = vec![BLE_VERSION];
            data.extend(keys.token(ble_slot(now)));
            let data = HashMap::from([(BLE_SERVICE_UUID.to_owned(), Value::from(data))]);
            let props = vec![
                ("RSSI", owned(-60i16)),
                ("ServiceData", owned(data)),
                ("Connected", owned(w.connected)),
                ("Paired", owned(w.paired)),
                ("ServicesResolved", owned(w.connected)),
            ];
            put(DEV, DEVICE, props);
        }
        if w.connected {
            for (service, at) in [("service1", 1), ("service2", 2)] {
                if at == 1 && !w.stranger_first {
                    continue;
                }
                let service = format!("{DEV}/{service}");
                put(&service, SERVICE, vec![("UUID", owned(BLE_SERVICE_UUID.to_owned()))]);
                let props = vec![("UUID", owned(BLE_CANDIDATES_CHAR_UUID.to_owned())), ("Service", owned(path(&service).into_inner()))];
                put(&format!("{service}/char1"), CHARACTERISTIC, props);
            }
        }
        all
    }
}

struct Radio(Shared);

#[zbus::interface(name = "org.bluez.Adapter1")]
impl Radio {
    fn set_discovery_filter(&self, filter: HashMap<String, OwnedValue>) {
        assert_eq!(filter["Transport"], owned("le".to_owned()));
    }
    fn start_discovery(&self) {
        self.0.lock().unwrap().did.push("search");
    }
    fn stop_discovery(&self) {
        self.0.lock().unwrap().did.push("stop");
    }
    fn remove_device(&self, device: OwnedObjectPath) {
        assert_eq!(device.as_str(), DEV);
        self.0.lock().unwrap().did.push("remove");
    }
}

struct Device(Shared);

#[zbus::interface(name = "org.bluez.Device1")]
impl Device {
    fn connect(&self) {
        let mut w = self.0.lock().unwrap();
        w.connected = true;
        w.did.push("connect");
    }
    fn disconnect(&self) {
        let mut w = self.0.lock().unwrap();
        w.connected = false;
        w.did.push("disconnect");
    }
}

struct Characteristic(Shared, [u8; 32]);

#[zbus::interface(name = "org.bluez.GattCharacteristic1")]
impl Characteristic {
    fn write_value(&self, value: Vec<u8>, options: HashMap<String, OwnedValue>) {
        assert_eq!(options["type"], owned("request".to_owned()));
        self.0.lock().unwrap().challenge = value;
    }
    fn read_value(&self, _options: HashMap<String, OwnedValue>) -> Vec<u8> {
        let nonce = decode_ble_challenge(&self.0.lock().unwrap().challenge).unwrap();
        let at = [BleCandidate { ip: Ipv4Addr::new(192, 168, 0, 9).into(), port: 27777 }];
        BleKeys::derive(&self.1).unwrap().seal_candidates(&nonce, &[7; BLE_PHONE_NONCE_LEN], &at).unwrap()
    }
}

/// The phone was paired with `secret`; this computer asks with the same key unless `in_range` is false.
async fn listen(world: World, secret: [u8; 32], mine: [u8; 32]) -> (Heard, Vec<&'static str>) {
    let world = Arc::new(Mutex::new(World { keys: Some(BleKeys::derive(&secret).unwrap()), ..world }));
    let (a, b) = tokio::net::UnixStream::pair().unwrap();
    let guid = zbus::Guid::generate();
    let server = zbus::connection::Builder::unix_stream(a).server(guid).unwrap().p2p();
    let server = server.serve_at("/", Tree(Arc::clone(&world))).unwrap();
    let server = server.serve_at("/org/bluez/hci0", Radio(Arc::clone(&world))).unwrap();
    let server = server.serve_at(DEV, Device(Arc::clone(&world))).unwrap();
    let server = server.serve_at(format!("{DEV}/service1/char1"), Characteristic(Arc::clone(&world), [9; 32])).unwrap();
    let server = server.serve_at(format!("{DEV}/service2/char1"), Characteristic(Arc::clone(&world), secret)).unwrap();
    let client = zbus::connection::Builder::unix_stream(b).p2p();
    let (_server, client) = tokio::try_join!(server.build(), client.build()).unwrap();
    let (_stop, mut stopped) = watch::channel(());
    let keys = BleKeys::derive(&mine).unwrap();
    let heard = turn_on(&client, &keys, &mut stopped, Duration::from_millis(50)).await.unwrap();
    let did = world.lock().unwrap().did.clone();
    (heard, did)
}

#[tokio::test]
async fn the_phone_says_where_it_is_and_nothing_is_left_behind() {
    let (heard, did) = listen(World::default(), [1; 32], [1; 32]).await;
    let Heard::Phone(Some(at)) = heard else { panic!("no answer") };
    assert_eq!(at, [EndpointCandidate::new("192.168.0.9", 27777)]);
    assert_eq!(did, ["search", "stop", "connect", "disconnect", "remove"]);
}

#[tokio::test]
async fn an_answer_for_another_pairing_is_passed_over() {
    let world = World { stranger_first: true, ..World::default() };
    let (heard, _) = listen(world, [1; 32], [1; 32]).await;
    assert!(matches!(heard, Heard::Phone(Some(at)) if at.len() == 1));
}

#[tokio::test]
async fn another_phone_is_never_connected() {
    let (heard, did) = listen(World::default(), [1; 32], [2; 32]).await;
    assert!(matches!(heard, Heard::Nothing));
    assert_eq!(did, ["search", "stop"]);
}

#[tokio::test]
async fn a_phone_the_user_connected_stays_connected() {
    let world = World { connected: true, paired: true, ..World::default() };
    let (heard, did) = listen(world, [1; 32], [1; 32]).await;
    assert!(matches!(heard, Heard::Phone(Some(_))));
    assert_eq!(did, ["search", "stop"]);
    let paired = World { paired: true, ..World::default() };
    let (_, did) = listen(paired, [1; 32], [1; 32]).await;
    assert_eq!(did, ["search", "stop", "connect", "disconnect"], "still in the desktop's list");
}

#[test]
fn asks_less_often_while_the_answer_brings_nothing_new() {
    let mut t = Turns::new(Pace::PAIRED);
    let secs = |d: Duration| d.as_secs();
    assert_eq!([0; 6].map(|_| secs(t.silence())), [5, 10, 20, 40, 60, 60]);
    let (here, there) = ([EndpointCandidate::new("192.168.0.9", 1)], [EndpointCandidate::new("192.168.0.8", 1)]);
    assert_eq!([0; 6].map(|_| secs(t.asked(Some(&here)))), [60, 120, 240, 480, 600, 600]);
    assert_eq!(secs(t.asked(None)), 600);
    assert_eq!(secs(t.asked(Some(&there))), 60);
    assert_eq!(secs(t.silence()), 5);
}

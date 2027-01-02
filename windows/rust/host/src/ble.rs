//! Finds the phone over Bluetooth LE when the network doesn't: the phone's advert carries a token
//! that changes every 15 minutes and only this pairing recognises. On a match the phone is
//! connected, sent a fresh challenge, and answers with its addresses, sealed with the pairing
//! key. All crypto is in `conduit_protocol::ble`, and the handshake over the network still
//! decides who the phone is (same behaviour as `linux/crates/conduit-platform/src/bluetooth.rs`).
//!
//! It listens in short turns, because a radio that searches all the time makes Bluetooth
//! headphones stutter. The phone is never paired in Windows' Bluetooth settings.

use crate::discovery::HostPort;
use conduit_protocol::ble::{BleKeys, BLE_SERVICE_UUID};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch};

/// One turn of listening, and the longest exchange with the phone.
const LISTEN: Duration = Duration::from_secs(10);
const EXCHANGE: Duration = Duration::from_secs(15);
/// Until Bluetooth is looked for again when there is none, or it is off.
const NO_RADIO: Duration = Duration::from_secs(30);

/// This PC's Bluetooth.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Radio {
    /// No adapter, or one without Bluetooth LE.
    Missing,
    /// Switched off, by the user or by airplane mode.
    Off,
    On { name: String },
}

/// How often the phone is asked.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    /// Between two answers; doubles up to [`Pace::MOST`] while they bring nothing new: the phone is
    /// near but not reachable over the network, and asking again only wakes its radio.
    pub ask: Duration,
    /// Pauses between turns while the phone isn't heard: the first one, and the longest.
    pub pause: (Duration, Duration),
}

impl Pace {
    const MOST: Duration = Duration::from_secs(600);
    /// For the paired phone.
    pub const PAIRED: Pace = Pace { ask: Duration::from_secs(60), pause: (Duration::from_secs(5), Duration::from_secs(60)) };
    /// While a pairing code is on the screen.
    pub const PAIRING: Pace = Pace { ask: Duration::from_secs(5), pause: (Duration::from_secs(1), Duration::from_secs(1)) };
}

/// When to ask and when to listen again.
struct Turns {
    pace: Pace,
    ask: Duration,
    pause: Duration,
    last: Vec<HostPort>,
}

impl Turns {
    fn new(pace: Pace) -> Self {
        Self { pace, ask: pace.ask, pause: pace.pause.0, last: Vec::new() }
    }

    /// The pause after a turn in which the phone wasn't heard.
    fn silence(&mut self) -> Duration {
        let now = self.pause;
        self.pause = (now * 2).min(self.pace.pause.1);
        now
    }

    /// The pause after asking the phone; `None`: it gave no answer.
    fn asked(&mut self, answer: Option<&[HostPort]>) -> Duration {
        self.pause = self.pace.pause.0;
        if let Some(answer) = answer {
            self.ask = if self.last == answer { (self.ask * 2).min(Pace::MOST) } else { self.pace.ask };
            self.last = answer.to_vec();
        }
        self.ask
    }
}

/// The bytes of our service inside one section of an advert: type 0x21 is "service data" with a
/// 128-bit UUID in front, lowest byte first.
fn service_data(section_type: u8, section: &[u8]) -> Option<&[u8]> {
    const SERVICE_DATA_128: u8 = 0x21;
    let mut uuid = uuid_value(BLE_SERVICE_UUID)?.to_be_bytes();
    uuid.reverse();
    (section_type == SERVICE_DATA_128).then(|| section.strip_prefix(&uuid[..]))?
}

fn uuid_value(uuid: &str) -> Option<u128> {
    u128::from_str_radix(&uuid.replace('-', ""), 16).ok()
}

/// What the search is doing, for the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Bluetooth is missing or off; looked for again every half minute.
    NoRadio(Radio),
    /// The phone is near but gave no answer that this pairing can open.
    NoAnswer,
    /// Where the phone says it is.
    Addresses(Vec<HostPort>),
}

/// A running search. Dropping it ends it.
pub struct Finder {
    _stop: watch::Sender<()>,
}

enum Heard {
    NoRadio(Radio),
    Nothing,
    /// The phone was there; `None`: it didn't answer, or not for this pairing.
    Phone(Option<Vec<HostPort>>),
}

/// Searches for the phone of `keys` until the [`Finder`] is dropped. Must be called on a tokio
/// runtime.
pub fn find(keys: Arc<BleKeys>, pace: Pace) -> (Finder, mpsc::UnboundedReceiver<Event>) {
    let (stop, mut stopped) = watch::channel(());
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let search = async {
            let mut turns = Turns::new(pace);
            loop {
                let (event, pause) = match turn(&keys).await {
                    Heard::NoRadio(r) => (Some(Event::NoRadio(r)), NO_RADIO),
                    Heard::Nothing => (None, turns.silence()),
                    Heard::Phone(answer) => {
                        let pause = turns.asked(answer.as_deref());
                        (Some(answer.filter(|a| !a.is_empty()).map_or(Event::NoAnswer, Event::Addresses)), pause)
                    }
                };
                if event.is_some_and(|e| tx.send(e).is_err()) {
                    return;
                }
                tokio::time::sleep(pause).await;
            }
        };
        // Ending in the middle of a turn is fine: what it opened closes when it is dropped.
        tokio::select! {
            _ = stopped.changed() => {}
            () = search => {}
        }
    });
    (Finder { _stop: stop }, rx)
}

#[cfg(windows)]
use win::turn;

/// Whether this PC can use Bluetooth LE now. Changes nothing.
#[cfg(windows)]
pub async fn radio() -> Radio {
    win::radio().await.unwrap_or(Radio::Missing)
}

#[cfg(not(windows))]
pub async fn radio() -> Radio {
    Radio::Missing
}

#[cfg(not(windows))]
async fn turn(_: &Arc<BleKeys>) -> Heard {
    let _ = (LISTEN, EXCHANGE, service_data);
    Heard::NoRadio(Radio::Missing)
}

#[cfg(windows)]
mod win {
    use super::{service_data, uuid_value, Heard, HostPort, Radio, EXCHANGE, LISTEN};
    use crate::discovery::is_phone;
    use conduit_protocol::ble::{
        encode_ble_challenge, new_ble_mac_nonce, BleKeys, BLE_CANDIDATES_CHAR_UUID, BLE_SERVICE_UUID, MAX_BLE_ANSWER_LEN,
    };
    use tokio::sync::mpsc;
    use windows::core::{Result, GUID};
    use windows::Devices::Bluetooth::Advertisement::{
        BluetoothLEAdvertisementReceivedEventArgs, BluetoothLEAdvertisementWatcher, BluetoothLEScanningMode,
    };
    use windows::Devices::Bluetooth::GenericAttributeProfile::{GattCharacteristic, GattCommunicationStatus, GattDeviceService};
    use windows::Devices::Bluetooth::{BluetoothAdapter, BluetoothAddressType, BluetoothCacheMode, BluetoothLEDevice};
    use windows::Devices::Radios::RadioState;
    use windows::Foundation::TypedEventHandler;
    use windows::Storage::Streams::{DataReader, DataWriter, IBuffer};

    fn bytes(buffer: &IBuffer) -> Result<Vec<u8>> {
        let mut out = vec![0; buffer.Length()? as usize];
        DataReader::FromBuffer(buffer)?.ReadBytes(&mut out)?;
        Ok(out)
    }

    pub async fn radio() -> Result<Radio> {
        // Fails with an empty result when there is no adapter.
        let adapter = BluetoothAdapter::GetDefaultAsync()?.await?;
        if !adapter.IsLowEnergySupported()? || !adapter.IsCentralRoleSupported()? {
            return Ok(Radio::Missing);
        }
        let radio = adapter.GetRadioAsync()?.await?;
        Ok(if radio.State()? == RadioState::On { Radio::On { name: radio.Name()?.to_string_lossy() } } else { Radio::Off })
    }

    /// The radio address of a device in range. It changes all the time; never shown or kept.
    type Device = (u64, BluetoothAddressType);

    /// A running search for adverts, stopped when dropped.
    pub struct Watcher {
        watcher: BluetoothLEAdvertisementWatcher,
        token: i64,
    }

    impl Watcher {
        /// Hands every advert that carries our service data to `heard`.
        pub fn start(heard: impl Fn(Device, &[u8]) + Send + Sync + 'static) -> Result<Self> {
            let watcher = BluetoothLEAdvertisementWatcher::new()?;
            // The service data may only be in the answer to an active scan.
            watcher.SetScanningMode(BluetoothLEScanningMode::Active)?;
            let on_advert = move |args: &BluetoothLEAdvertisementReceivedEventArgs| -> Result<()> {
                for section in args.Advertisement()?.DataSections()? {
                    let data = bytes(&section.Data()?)?;
                    if let Some(ours) = service_data(section.DataType()?, &data) {
                        heard((args.BluetoothAddress()?, args.BluetoothAddressType()?), ours);
                    }
                }
                Ok(())
            };
            let token = watcher.Received(&TypedEventHandler::new(
                move |_, args: windows::core::Ref<BluetoothLEAdvertisementReceivedEventArgs>| {
                    args.as_ref().map_or(Ok(()), &on_advert)
                },
            ))?;
            let running = Self { watcher, token };
            running.watcher.Start()?;
            Ok(running)
        }
    }

    impl Drop for Watcher {
        fn drop(&mut self) {
            let _ = self.watcher.Stop();
            let _ = self.watcher.RemoveReceived(self.token);
        }
    }

    pub async fn turn(keys: &std::sync::Arc<BleKeys>) -> Heard {
        match radio().await {
            Ok(Radio::On { .. }) => {}
            Ok(other) => return Heard::NoRadio(other),
            Err(_) => return Heard::NoRadio(Radio::Missing),
        }
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mine = std::sync::Arc::clone(keys);
        let watcher = Watcher::start(move |device, data| {
            if is_phone(data, &mine) {
                let _ = tx.send(device);
            }
        });
        let Ok(watcher) = watcher else { return Heard::NoRadio(Radio::Off) };
        let device = tokio::time::timeout(LISTEN, rx.recv()).await.ok().flatten();
        // Searching and connecting at once is unreliable on many adapters.
        drop(watcher);
        let Some(device) = device else { return Heard::Nothing };
        Heard::Phone(tokio::time::timeout(EXCHANGE, ask(device, keys)).await.ok().and_then(|r| r.ok()).flatten())
    }

    /// Closes on drop, or Windows keeps the connection to the phone open.
    struct Connected(BluetoothLEDevice);

    impl Drop for Connected {
        fn drop(&mut self) {
            let _ = self.0.Close();
        }
    }

    struct Services(Vec<GattDeviceService>);

    impl Drop for Services {
        fn drop(&mut self) {
            for s in &self.0 {
                let _ = s.Close();
            }
        }
    }

    fn guid(uuid: &str) -> GUID {
        GUID::from_u128(uuid_value(uuid).unwrap_or(0))
    }

    /// Asks every Conduit service on the phone (an older phone app can run its paired beacon
    /// beside a pairing one) until an answer opens.
    async fn ask((address, kind): Device, keys: &BleKeys) -> Result<Option<Vec<HostPort>>> {
        // `services` is declared after `device`, so it closes first.
        let device = Connected(BluetoothLEDevice::FromBluetoothAddressWithBluetoothAddressTypeAsync(address, kind)?.await?);
        let fresh = BluetoothCacheMode::Uncached;
        let found = device.0.GetGattServicesForUuidWithCacheModeAsync(guid(BLE_SERVICE_UUID), fresh)?.await?;
        if found.Status()? != GattCommunicationStatus::Success {
            return Ok(None);
        }
        let services = Services(found.Services()?.into_iter().collect());
        for service in &services.0 {
            let found = service.GetCharacteristicsForUuidWithCacheModeAsync(guid(BLE_CANDIDATES_CHAR_UUID), fresh)?.await?;
            if found.Status()? != GattCommunicationStatus::Success {
                continue;
            }
            let all: Vec<GattCharacteristic> = found.Characteristics()?.into_iter().collect();
            for at in all {
                if let Ok(Some(list)) = question(&at, keys).await {
                    return Ok(Some(list));
                }
            }
        }
        Ok(None)
    }

    async fn question(at: &GattCharacteristic, keys: &BleKeys) -> Result<Option<Vec<HostPort>>> {
        let Ok(nonce) = new_ble_mac_nonce() else { return Ok(None) };
        // The buffer must not live across the wait: it belongs to this thread.
        let writing = {
            let w = DataWriter::new()?;
            w.WriteBytes(&encode_ble_challenge(&nonce))?;
            at.WriteValueAsync(&w.DetachBuffer()?)?
        };
        if writing.await? != GattCommunicationStatus::Success {
            return Ok(None);
        }
        let answer = at.ReadValueWithCacheModeAsync(BluetoothCacheMode::Uncached)?.await?;
        if answer.Status()? != GattCommunicationStatus::Success {
            return Ok(None);
        }
        let sealed = bytes(&answer.Value()?)?;
        if sealed.len() > MAX_BLE_ANSWER_LEN {
            return Ok(None);
        }
        Ok(keys.open_candidates(&nonce, &sealed).ok().map(|list| list.iter().map(|c| (c.ip, c.port)).collect()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_our_service_data_in_an_advert() {
        // As sent by the phone: UUID 8f3c2a71-5d4e-4b9a-9e61-2c7d0b5a43f1, lowest byte first.
        let mut section = vec![0xf1, 0x43, 0x5a, 0x0b, 0x7d, 0x2c, 0x61, 0x9e, 0x9a, 0x4b, 0x4e, 0x5d, 0x71, 0x2a, 0x3c, 0x8f];
        assert_eq!(service_data(0x21, &section), Some(&[][..]));
        section.extend([1, 2, 3]);
        assert_eq!(service_data(0x21, &section), Some(&[1, 2, 3][..]));
        assert_eq!(service_data(0x16, &section), None, "16-bit service data");
        assert_eq!(service_data(0x21, &section[..10]), None);
        section[0] = 0;
        assert_eq!(service_data(0x21, &section), None, "another service");
    }

    #[test]
    fn asks_less_often_while_nothing_changes() {
        let secs = Duration::from_secs;
        let mut t = Turns::new(Pace::PAIRED);
        assert_eq!([t.silence(), t.silence(), t.silence()], [secs(5), secs(10), secs(20)]);
        for _ in 0..5 {
            t.silence();
        }
        assert_eq!(t.silence(), secs(60));
        let here: Vec<HostPort> = vec![("10.0.0.2".parse().expect("ip"), 27777)];
        assert_eq!(t.asked(Some(&here)), secs(60));
        assert_eq!(t.silence(), secs(5), "heard again, so listen often again");
        assert_eq!([t.asked(Some(&here)), t.asked(None), t.asked(Some(&here))], [secs(120), secs(120), secs(240)]);
        for _ in 0..5 {
            t.asked(Some(&here));
        }
        assert_eq!(t.asked(Some(&here)), secs(600));
        assert_eq!(t.asked(Some(&[])), secs(60), "moved");
    }

    /// Prints whether there is a radio, and how many adverts of Conduit phones were heard.
    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "listens with this PC's Bluetooth for a few seconds"]
    async fn live_listening() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let on = match radio().await {
            Radio::On { .. } => true,
            other => {
                println!("Bluetooth: {other:?}");
                false
            }
        };
        if on {
            let count = Arc::new(AtomicUsize::new(0));
            let c = Arc::clone(&count);
            let watcher = win::Watcher::start(move |_, _| {
                let _ = c.fetch_add(1, Ordering::Relaxed);
            }).expect("listens");
            tokio::time::sleep(Duration::from_secs(6)).await;
            drop(watcher);
            println!("Bluetooth: on, {} adverts of Conduit phones", count.load(Ordering::Relaxed));
        }
        // A whole turn with keys that no phone has.
        let keys = Arc::new(BleKeys::derive(&[7; 32]).expect("keys"));
        let heard = turn(&keys).await;
        assert!(matches!((on, heard), (true, Heard::Nothing) | (false, Heard::NoRadio(_))));
    }
}

//! adb without the cable, for scrcpy: adbd on the phone listens on **5555**, which it shares with Shizuku, and this PC
//! reaches it only through the encrypted tunnel (`127.0.0.1:<port>` here). Root CLAUDE.md, rule 3.
//!
//! Every command this module can send is built by [`Step::args`], so what must never be sent can be tested: another
//! port than 5555, `adb usb` (it would close 5555 for Shizuku), and `adb connect` to the phone's 5555.

use crate::adb::{self, is_valid_usb_serial, AdbError, COMPANION_PACKAGE};
use crate::scrcpy::is_bridge_serial;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::time::Duration;

/// The one port adbd is ever asked to listen on.
pub const PORT: u16 = 5555;

/// The phone, as adb may be told about it.
#[derive(Clone, PartialEq, Eq)]
pub enum Device {
    Usb(String),
    /// Through the encrypted bridge.
    Bridge(u16),
    /// The phone's own Wireless debugging (TLS, paired with this PC before). Only to open 5555, then disconnected.
    Tls(SocketAddr),
}

impl Device {
    fn serial(&self) -> Option<String> {
        match self {
            Self::Usb(s) => is_valid_usb_serial(s).then(|| s.clone()),
            Self::Bridge(p) => Some(format!("127.0.0.1:{p}")).filter(|s| is_bridge_serial(s)),
            Self::Tls(a) => usable_tls(a).then(|| a.to_string()),
        }
    }
}

/// On this network, and not the plain port.
fn usable_tls(a: &SocketAddr) -> bool {
    matches!(a.ip(), IpAddr::V4(ip) if crate::lan::is_private_v4(ip) && !ip.is_loopback()) && a.port() >= 1024 && !(5554..=5585).contains(&a.port())
}

enum Step<'a> {
    Connect(&'a Device),
    Disconnect(&'a Device),
    /// `getprop <name>`; names from this file only.
    Property(&'a Device, &'static str),
    Companion(&'a Device),
    /// Makes adbd listen on [`PORT`].
    Open(&'a Device),
    /// What announces Wireless debugging here.
    Announced,
}

impl Step<'_> {
    /// `None`: must not be sent.
    fn args(&self) -> Option<Vec<String>> {
        let on = |d: &Device, rest: &[&str]| d.serial().map(|s| ["-s".into(), s].into_iter().chain(rest.iter().map(|r| (*r).to_owned())).collect());
        match self {
            Self::Connect(Device::Usb(_)) | Self::Disconnect(Device::Usb(_)) => None,
            Self::Connect(d) => Some(vec!["connect".into(), d.serial()?]),
            Self::Disconnect(d) => Some(vec!["disconnect".into(), d.serial()?]),
            Self::Property(d, name) => on(d, &["shell", "getprop", name]),
            Self::Companion(d) => on(d, &["shell", "pm", "path", COMPANION_PACKAGE]),
            // Restarting adbd through the bridge would cut the bridge.
            Self::Open(Device::Bridge(_)) => None,
            Self::Open(d) => on(d, &["tcpip", &PORT.to_string()]),
            Self::Announced => Some(vec!["mdns".into(), "services".into()]),
        }
    }
}

/// stdout and stderr; adb says "failed" with exit code 0.
async fn send(adb: &Path, step: Step<'_>, seconds: u64) -> Result<String, AdbError> {
    let args = step.args().ok_or(AdbError::InvalidSerial)?;
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    adb::host(adb, &refs, Duration::from_secs(seconds)).await
}

fn connected(output: &str) -> bool {
    let t = output.trim().to_ascii_lowercase();
    t.starts_with("connected to") || t.starts_with("already connected to")
}

fn serial_no(output: &str) -> Option<String> {
    let t = output.trim();
    is_valid_usb_serial(t).then(|| t.to_owned())
}

/// `ro.serialno`, when the companion is there and it is the `wanted` phone.
async fn verify(adb: &Path, d: &Device, wanted: Option<&str>) -> Result<String, AdbError> {
    let found = serial_no(&send(adb, Step::Property(d, "ro.serialno"), 8).await?).ok_or(AdbError::NoPhone)?;
    let ours = wanted.is_none_or(|w| w == found) && send(adb, Step::Companion(d), 8).await?.contains("package:");
    ours.then_some(found).ok_or(AdbError::NoPhone)
}

/// Connects adb to the bridge and makes sure it is the paired phone. Its serial for `-s`.
pub async fn connect(adb: &Path, port: u16, wanted: Option<&str>) -> Result<String, AdbError> {
    let d = Device::Bridge(port);
    let serial = d.serial().ok_or(AdbError::InvalidSerial)?;
    // adbd may still be starting after it got its port.
    for wait in [0, 1, 2] {
        tokio::time::sleep(Duration::from_secs(wait)).await;
        if connected(&send(adb, Step::Connect(&d), 10).await?) {
            return match verify(adb, &d, wanted).await {
                Ok(_) => Ok(serial),
                Err(e) => {
                    disconnect(adb, &d).await;
                    Err(e)
                }
            };
        }
        // A half-open entry would answer "already connected" next time.
        disconnect(adb, &d).await;
    }
    Err(AdbError::NoPhone)
}

pub async fn disconnect(adb: &Path, d: &Device) {
    let _ = send(adb, Step::Disconnect(d), 5).await;
}

async fn listens(adb: &Path, d: &Device) -> bool {
    send(adb, Step::Property(d, "service.adb.tcp.port"), 5).await.is_ok_and(|o| o.trim() == PORT.to_string())
}

/// Makes adbd listen on 5555 unless it does already. `d` was checked to be the paired phone.
pub async fn open_port(adb: &Path, d: &Device) -> Result<(), AdbError> {
    if listens(adb, d).await {
        return Ok(());
    }
    let out = send(adb, Step::Open(d), 15).await?;
    if out.to_ascii_lowercase().contains("error") {
        return Err(AdbError::Failed("adbd did not open its port".into()));
    }
    Ok(())
}

/// `adb mdns services`: `adb-SERIAL-ab12CD	_adb-tls-connect._tcp	192.0.2.5:37123`, newest entry last.
fn parse_announced(output: &str) -> Vec<(String, SocketAddr)> {
    output
        .lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            // "adb-…-…", or "adb-…-… (2)" when an old entry is still known.
            let name = f.next()?;
            let kind = f.find(|x| x.starts_with("_adb"))?;
            let at: SocketAddr = f.next()?.parse().ok()?;
            let (serial, _) = name.strip_prefix("adb-")?.rsplit_once('-')?;
            (kind.trim_end_matches('.') == "_adb-tls-connect._tcp" && is_valid_usb_serial(serial)).then(|| (serial.to_owned(), at))
        })
        .collect()
}

/// The paired phone's Wireless debugging: by serial, or without one at the tunnel's own address, when only one phone
/// announces itself there.
fn pick(found: Vec<(String, SocketAddr)>, wanted: Option<&str>, tunnel: IpAddr) -> Vec<SocketAddr> {
    let here: Vec<_> = found.into_iter().filter(|(s, a)| a.ip() == tunnel && usable_tls(a) && wanted.is_none_or(|w| w == s)).collect();
    let one = here.windows(2).all(|w| w[0].0 == w[1].0);
    if one { here.into_iter().rev().map(|(_, a)| a).collect() } else { Vec::new() }
}

/// Opens 5555 with no cable, over the phone's paired Wireless debugging, which is disconnected right after.
pub async fn open_port_without_cable(adb: &Path, wanted: Option<&str>, tunnel: IpAddr) -> Result<(), AdbError> {
    let found = parse_announced(&send(adb, Step::Announced, 6).await?);
    for at in pick(found, wanted, tunnel) {
        let d = Device::Tls(at);
        let done = async {
            if !connected(&send(adb, Step::Connect(&d), 8).await?) {
                return Err(AdbError::NoPhone);
            }
            verify(adb, &d, wanted).await?;
            open_port(adb, &d).await
        }
        .await;
        disconnect(adb, &d).await;
        if done.is_ok() {
            return done;
        }
    }
    Err(AdbError::NoPhone)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> SocketAddr {
        s.parse().expect("address")
    }

    #[test]
    fn what_must_never_be_sent_cannot_be_built() {
        let usb = Device::Usb("TESTSERIAL00001".into());
        let tls = Device::Tls(at("10.0.0.2:37123"));
        let bridge = Device::Bridge(51234);
        assert_eq!(Step::Open(&usb).args().expect("ok"), ["-s", "TESTSERIAL00001", "tcpip", "5555"]);
        assert_eq!(Step::Open(&tls).args().expect("ok"), ["-s", "10.0.0.2:37123", "tcpip", "5555"]);
        assert_eq!(Step::Connect(&bridge).args().expect("ok"), ["connect", "127.0.0.1:51234"]);
        assert_eq!(Step::Open(&bridge).args(), None);
        assert_eq!(Step::Connect(&usb).args(), None);
        for plain in ["10.0.0.2:5555", "8.8.8.8:37123", "127.0.0.1:37123", "10.0.0.2:80"] {
            let d = Device::Tls(at(plain));
            assert!(Step::Connect(&d).args().is_none() && Step::Open(&d).args().is_none() && Step::Companion(&d).args().is_none(), "{plain}");
        }
        for bad in [Device::Bridge(5555), Device::Bridge(5037), Device::Usb("10.0.0.2:5555".into()), Device::Usb("-d".into())] {
            assert!(Step::Connect(&bad).args().is_none() && Step::Property(&bad, "ro.serialno").args().is_none());
        }
        // No step says "usb": that would close the port for Shizuku.
        for d in [&usb, &tls, &bridge] {
            for s in [Step::Connect(d), Step::Disconnect(d), Step::Property(d, "x"), Step::Companion(d), Step::Open(d), Step::Announced] {
                let args = s.args().unwrap_or_default();
                assert!(!args.iter().any(|a| a == "usb" || a.ends_with(":5555")));
                assert!(args.is_empty() || matches!(args[0].as_str(), "-s" | "connect" | "disconnect" | "mdns"));
            }
        }
    }

    #[test]
    fn adb_says_failed_with_exit_code_zero() {
        assert!(connected("connected to 127.0.0.1:51234\n") && connected("already connected to 127.0.0.1:51234"));
        assert!(!connected("failed to connect to 127.0.0.1:51234") && !connected("cannot connect") && !connected(""));
        assert_eq!(serial_no("TESTSERIAL00001\r\n").as_deref(), Some("TESTSERIAL00001"));
        assert_eq!(serial_no("error: device offline"), None);
    }

    #[test]
    fn finds_only_the_paired_phone_s_wireless_debugging() {
        let text = "List of discovered mdns services\n\
            adb-TESTSERIAL00001-Ab12Cd\t_adb-tls-connect._tcp\t10.0.0.2:37001\n\
            adb-TESTSERIAL00001-Ab12Cd (2)\t_adb-tls-connect._tcp.\t10.0.0.2:37002\n\
            adb-OTHER2-Xy\t_adb-tls-connect._tcp\t10.0.0.3:37003\n\
            adb-TESTSERIAL00001-Zz\t_adb-tls-pairing._tcp\t10.0.0.2:37004\n\
            adb-TESTSERIAL00001\t_adb._tcp\t10.0.0.2:5555\n";
        let found = parse_announced(text);
        assert_eq!(found.len(), 3);
        let here = at("10.0.0.2:1").ip();
        assert_eq!(pick(found.clone(), Some("TESTSERIAL00001"), here), [at("10.0.0.2:37002"), at("10.0.0.2:37001")], "the newest first");
        assert_eq!(pick(found.clone(), None, here).len(), 2, "no serial known: one phone at the tunnel's address");
        assert!(pick(found.clone(), Some("OTHER2"), here).is_empty(), "its address is not the tunnel's");
        let two = [found, vec![("THIRD3".into(), at("10.0.0.2:37005"))]].concat();
        assert!(pick(two, None, here).is_empty(), "two phones behind one address");
    }
}

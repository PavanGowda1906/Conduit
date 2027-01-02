//! A pretend phone for trying the real app without one: `linux/scripts/pretend-phone/run.sh` runs both in
//! networks of their own.
//!
//! `pretend_phone CONFIG_DIR DATA_DIR ADDRESS` pairs that throwaway profile of the app with itself (`CONFIG_DIR` and
//! `DATA_DIR` are the app's own folders in it), listens on `ADDRESS:27777` and takes orders on stdin:
//! `notify ID TITLE|TEXT`, `running ID TITLE|PERMILLE`, `ended ID`, `battery PERCENT`, `ring`, `call`, `answered`, `hang-up`, `copy TEXT`, `plain-player`,
//! `slow MILLISECONDS`, `drop`, `gone SECONDS`, `forget` (the pairing), `calls`, `state`, `quit`.
//! Everything it holds is made up here. It prints method names, counts and lengths.

use std::io::BufRead;
use std::path::Path;
use std::time::Duration;

use conduit_e2e::{battery, call_notification, chat_notification, running_notification, MockPhone, SECRET};
use conduit_platform::secrets::{PairedDevice, SecretStore};
use conduit_platform::settings::{PhoneEntry, Settings};
use conduit_protocol::calls::{CallControls, CallRoute};
use conduit_protocol::{Contact, ContactsFound};
use conduit_protocol::device::{CallPhase, TelemetryPush};
use conduit_protocol::handoff::ScreenshotEvent;
use conduit_protocol::{AppEntry, CallState, LanStatus, MediaState, PlayerButton, PlayerState, RatingKind};

const PEER: &str = "00000000pretendphone0000000000ff";
const NAME: &str = "Pretend Phone";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [config, data, address] = args.as_slice() else { return Err("CONFIG_DIR DATA_DIR ADDRESS".into()) };
    pair(Path::new(config), Path::new(data), address)?;
    let mut phone = Some(start(address, SECRET)?);
    println!("ready");
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        let (order, rest) = line.split_once(' ').unwrap_or((&line, ""));
        if order == "gone" || order == "forget" {
            drop(phone.take());
            let forgot = order == "forget";
            std::thread::sleep(Duration::from_secs(if forgot { 0 } else { rest.parse()? }));
            phone = Some(start(address, if forgot { b"the key of another pairing" } else { SECRET })?);
            println!("back");
            continue;
        }
        let Some(p) = &phone else { continue };
        match order {
            "notify" => {
                let (id, said) = rest.split_once(' ').ok_or("notify ID TITLE|TEXT")?;
                let (title, text) = said.split_once('|').unwrap_or((said, ""));
                p.post_notification(chat_notification(id.parse()?, title, text));
            }
            // running ID TITLE|PERMILLE, or running ID TITLE|SECONDSs for a timer; ended ID
            "running" => {
                let (id, said) = rest.split_once(' ').ok_or("running ID TITLE|PERMILLE")?;
                let (title, far) = said.split_once('|').ok_or("running ID TITLE|PERMILLE")?;
                let ends = far.strip_suffix('s').map(str::parse::<i64>).transpose()?;
                let permille = if ends.is_some() { None } else { Some(far.parse()?) };
                p.post_notification(running_notification(id.parse()?, title, permille, ends.map(|s| s * 1000)));
            }
            "ended" => p.take_back_notification(&running_notification(rest.parse()?, "", None, None)),
            // Whoever REST names rings: the alert of the phone's own call app says so.
            "caller" => p.post_notification(call_notification(rest)),
            "battery" => p.push_battery(battery(rest.parse()?, false)),
            "ring" => p.push(TelemetryPush::Ring { is_ringing: true }.to_push()?),
            "call" | "hang-up" => {
                p.push(
                    TelemetryPush::Call(CallState {
                        supported: true,
                        permission_granted: true,
                        enabled: true,
                        can_control: true,
                        phase: if order == "call" { CallPhase::Ringing } else { CallPhase::Idle },
                        is_incoming: order == "call",
                        since_ms: 0,
                    })
                    .to_push()?,
                );
                if order == "hang-up" {
                    p.with_state(|s| s.call_controls = None);
                    p.take_back_notification(&call_notification(""));
                }
            }
            // answered [old|two|three]: the call is up, on a phone with nothing allowed yet, or with two or three places for it.
            "answered" => {
                let is_old = rest == "old";
                let mut routes = vec![CallRoute::Earpiece, CallRoute::Speaker];
                if rest == "three" {
                    routes.insert(1, CallRoute::Bluetooth);
                }
                p.push_call(Some(CallControls {
                    can_mute: true,
                    can_hold: !is_old,
                    can_keypad: !is_old,
                    can_route: !is_old,
                    needs_allowing: is_old,
                    route: (!is_old).then_some(CallRoute::Earpiece),
                    routes: if is_old { Vec::new() } else { routes },
                    ..CallControls::default()
                }));
            }
            // contacts old|off|on: made-up people, a phone that doesn't allow it, or one with an older app.
            "contacts" => {
                let one = |name: &str, number: &str, kind: &str, is_favourite| Contact {
                    name: name.into(),
                    number: number.into(),
                    kind: kind.into(),
                    is_favourite,
                };
                let mut people = vec![
                    one("Ana Torres", "+34 600 000 001", "Mobile", true),
                    one("Ben <b>Okafor</b>", "555 0102", "Work", false),
                    one("Ben <b>Okafor</b>", "555 0103", "Mobile", false),
                    one("आशा राव", "555 0104", "", true),
                ];
                people.extend((1..=9).map(|n| one(&format!("Neighbour {n}"), &format!("555 020{n}"), "Home", false)));
                let found = match rest {
                    "old" => None,
                    "off" => Some(ContactsFound { is_allowed: false, people: Vec::new() }),
                    _ => Some(ContactsFound { is_allowed: true, people }),
                };
                p.with_state(|s| s.contacts = found);
            }
            // The call that was started from the computer is up.
            "dialled" => {
                p.push(
                    TelemetryPush::Call(CallState {
                        supported: true,
                        permission_granted: true,
                        enabled: true,
                        can_control: true,
                        phase: CallPhase::OffHook,
                        is_incoming: false,
                        since_ms: 0,
                    })
                    .to_push()?,
                );
            }
            // photo NAME BYTES: just taken with its camera. It tells of it only if it was asked to.
            "photo" => {
                let (name, bytes) = rest.split_once(' ').ok_or("photo NAME BYTES")?;
                let path = format!("/DCIM/Camera/{name}");
                let picture: Vec<u8> = [0xFF, 0xD8, 0xFF, 0xE0].into_iter().chain(std::iter::repeat(7)).take(bytes.parse()?).collect();
                p.vfs().put_file(&path, &picture)?;
                let taken = ScreenshotEvent {
                    media_id: 1,
                    vfs_path: path,
                    name: name.into(),
                    mime: "image/jpeg".into(),
                    size_bytes: picture.len() as u64,
                    width: 40,
                    height: 30,
                    taken_ms: 1_700_000_000_000,
                    preview_jpeg: vec![0xFF, 0xD8, 0xFF, 0xD9],
                };
                if p.with_state(|s| s.tells_pictures) {
                    p.push(taken.to_push()?);
                }
            }
            "slow" => p.with_state(|s| s.read_delay = Duration::from_millis(rest.parse().unwrap_or(0))),
            // Another music app: no buttons of its own, so the desktop offers a heart.
            "plain-player" => {
                let player = p.with_state(|s| {
                    s.player.as_mut().map(|v| {
                        v.buttons.clear();
                        v.clone()
                    })
                });
                p.push(TelemetryPush::Player(player.ok_or("no player")?).to_push()?);
            }
            "copy" => {
                p.with_state(|s| s.clipboard = rest.to_owned());
            }
            "drop" => p.drop_sessions(),
            "calls" => {
                let methods = p.with_state(|s| std::mem::take(&mut s.methods));
                let mut names = methods.clone();
                names.sort();
                names.dedup();
                for n in names {
                    println!("{:4} {n}", methods.iter().filter(|m| **m == n).count());
                }
            }
            "state" => p.with_state(|s| {
                println!(
                    "sessions {} wrong keys {} notifications {} dismissed {} opened {} replies {:?} actions {} clipboard {} playing {} ringing {} pictures {} rating {:?} call {:?}",
                    p.authenticated_sessions(),
                    p.auth_failures(),
                    s.notifications.len(),
                    s.dismissed.len(),
                    s.opened.len(),
                    s.replies.iter().map(|(_, t)| t.len()).collect::<Vec<_>>(),
                    s.actions.len(),
                    s.clipboard.len(),
                    s.media.is_playing,
                    s.is_ringing,
                    s.tells_pictures,
                    s.player.as_ref().map(|p| p.rating).unwrap_or_default(),
                    s.call_commands,
                );
            }),
            "quit" => break,
            _ => println!("? {order}"),
        }
        println!("ok");
    }
    Ok(())
}

/// The app's profile knows this phone, as after pairing.
fn pair(config: &Path, data: &Path, address: &str) -> Result<(), Box<dyn std::error::Error>> {
    let device = PairedDevice {
        secret: SECRET.to_vec().into(),
        peer_id: PEER.into(),
        name: NAME.into(),
        last_lan_host: None,
    };
    std::fs::create_dir_all(config)?;
    std::fs::create_dir_all(data)?;
    conduit_e2e::block_on(SecretStore::file_only(data.to_path_buf()).save_phone(&device))?;
    let entry = PhoneEntry {
        peer_id: PEER.into(),
        name: NAME.into(),
        last_lan_host: Some(address.to_owned()),
        ..PhoneEntry::default()
    };
    let settings = Settings { phones: vec![entry], active_phone: Some(PEER.into()), ..Settings::default() };
    std::fs::write(config.join("settings.json"), serde_json::to_vec_pretty(&settings)?)?;
    Ok(())
}

fn start(address: &str, secret: &[u8]) -> Result<MockPhone, Box<dyn std::error::Error>> {
    let phone = MockPhone::start_on(&format!("{address}:27777"), NAME, secret)?;
    let app = |package: &str, label: &str, category| AppEntry {
        package: package.into(),
        label: label.into(),
        version_name: "1.0".into(),
        is_system: false,
        last_update_ms: 1_700_000_000_000,
        category,
    };
    let host = address.parse()?;
    phone.with_state(|s| {
        s.clipboard = "Sample clipboard".into();
        s.battery = Some(battery(64, false));
        // Every alert has a picture, as a chat has its sender's.
        s.alert_picture = Some(include_bytes!("../../../packaging/icons/hicolor/64x64/apps/io.conduit.Conduit.png").to_vec());
        s.notifications =
            vec![chat_notification(1, "Sample sender", "First sample"), chat_notification(2, "Another", "Second sample")];
        s.media = MediaState {
            available: true,
            package: "com.example.music".into(),
            title: "Sample Song".into(),
            artist: "Sample Artist".into(),
            album: "Sample Album".into(),
            is_playing: true,
            can_next: true,
            can_prev: true,
            artwork_jpeg: None,
        };
        s.player = Some(PlayerState {
            available: true,
            package: "com.example.music".into(),
            is_advancing: true,
            position_ms: 30_000,
            duration_ms: 200_000,
            speed_milli: 1000,
            can_seek: true,
            can_set_speed: true,
            rating_kind: RatingKind::Heart,
            volume: 5,
            volume_max: 15,
            buttons: vec![PlayerButton { id: "shuffle".into(), label: "Shuffle".into(), icon: 0 }],
            ..PlayerState::default()
        });
        s.apps = Some(vec![
            app("com.example.chat", "Chat", Some(4)),
            app("com.example.music", "Music", Some(1)),
            app("com.example.race", "Race", Some(0)),
        ]);
        s.lan = Some(LanStatus { wireless_enabled: true, listening: true, port: 27777, hosts: vec![host] });
    });
    let files = phone.vfs();
    files.put_file("/Download/notes.txt", b"A sample note.\n")?;
    files.put_file("/Download/table.csv", b"a,b\n1,2\n")?;
    files.put_file("/Documents/Letters/hello.txt", b"Hello.\n")?;
    files.put_file("/Download/big.bin", &vec![7u8; 30 * 1024 * 1024])?;
    Ok(phone)
}

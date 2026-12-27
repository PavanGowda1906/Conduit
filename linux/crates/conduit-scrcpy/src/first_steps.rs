//! The guide Home shows until a phone is paired (`Helpers/FirstSteps.swift` and `PhoneMaker.swift` on the Mac): three
//! steps, and only the one that is next asks for something. Built from what the cable, the installer and the pairing
//! say. Only two functions act: [`put_app`] installs the phone app, and [`plugged_in_maker`] reads the vendor numbers the
//! kernel lists.

use crate::shell::{install_args, package_manager_outcome};
use conduit_adb::{is_usb_candidate, Adb, AdbError, Serial};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Who made what is plugged in, from its USB vendor number: known before the phone lets adb in. The way to USB
/// debugging has other names on each of them. Some also make drives and monitors, so this is only ever a hint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhoneMaker {
    Google,
    Samsung,
    Xiaomi,
    Vivo,
    Oppo,
    OnePlus,
    Motorola,
    Huawei,
    Honor,
    Sony,
    Fairphone,
}

impl PhoneMaker {
    pub fn from_usb_vendor(id: u16) -> Option<PhoneMaker> {
        Some(match id {
            0x18d1 => Self::Google,
            0x04e8 => Self::Samsung,
            0x2717 => Self::Xiaomi,
            0x2d95 => Self::Vivo,
            0x22d9 => Self::Oppo,
            0x2a70 => Self::OnePlus,
            0x22b8 => Self::Motorola,
            0x12d1 => Self::Huawei,
            0x339b => Self::Honor,
            0x0fce => Self::Sony,
            0x2ae5 => Self::Fairphone,
            _ => return None,
        })
    }

    /// Redmi and POCO are Xiaomi's, realme is OPPO's, and they carry the same number.
    pub fn name(self) -> &'static str {
        match self {
            Self::Google => "Google",
            Self::Samsung => "Samsung",
            Self::Xiaomi => "Xiaomi, Redmi or POCO",
            Self::Vivo => "vivo",
            Self::Oppo => "OPPO, realme or OnePlus",
            Self::OnePlus => "OnePlus",
            Self::Motorola => "Motorola",
            Self::Huawei => "Huawei",
            Self::Honor => "Honor",
            Self::Sony => "Sony",
            Self::Fairphone => "Fairphone",
        }
    }
}

/// What to do on the phone until adb gets in, in order.
pub fn usb_debugging(on: Option<PhoneMaker>) -> [&'static str; 3] {
    use PhoneMaker as M;
    let (number, options) = match on {
        Some(M::Samsung) => (
            "Settings › About phone › Software information: tap Build number seven times.",
            "Settings › Developer options: switch on USB debugging.",
        ),
        Some(M::Xiaomi) => (
            "Settings › About phone: tap the MIUI or HyperOS version seven times.",
            "Settings › Additional settings › Developer options: switch on USB debugging and Install via USB.",
        ),
        Some(M::Vivo) => (
            "Settings › About phone › Version information: tap Software version seven times.",
            "Settings › System › Developer options: switch on USB debugging.",
        ),
        Some(M::Oppo | M::OnePlus) => (
            "Settings › About device › Version: tap Build number seven times.",
            "Settings › System or Additional settings › Developer options: switch on USB debugging.",
        ),
        Some(M::Huawei | M::Honor) => (
            "Settings › About phone: tap Build number seven times.",
            "Settings › System & updates › Developer options: switch on USB debugging.",
        ),
        _ => (
            "Settings › About phone: tap Build number seven times.",
            "Settings › System › Developer options: switch on USB debugging.",
        ),
    };
    [number, options, "Tap Allow when the phone asks about this computer."]
}

/// The first phone maker among the devices the kernel lists. `devices` is `/sys/bus/usb/devices`; reading it wakes
/// no device.
pub fn plugged_in_maker(devices: &Path) -> Option<PhoneMaker> {
    let mut ids: Vec<PathBuf> = std::fs::read_dir(devices).ok()?.flatten().map(|e| e.path().join("idVendor")).collect();
    ids.sort();
    ids.iter()
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .filter_map(|id| u16::from_str_radix(id.trim(), 16).ok())
        .find_map(PhoneMaker::from_usb_vendor)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cable {
    NoAdb,
    /// Nothing adb can talk to. The kernel may still know who made what is plugged in.
    Nothing(Option<PhoneMaker>),
    AsksForPermission,
    /// The system keeps adb from opening it: the udev rules are missing.
    NoAccess,
    Checking,
    NeedsApp { model: String },
    Several,
    Ready,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Work {
    #[default]
    None,
    Installing,
    /// The app is on the phone; Conduit has not seen it there yet.
    Installed,
    /// Why the app did not get onto the phone.
    InstallFailed(String),
    Pairing,
    /// Why it is not paired, and that Conduit does not go on by itself.
    PairingWaits(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    PlugIn,
    App,
    Pair,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    Done,
    Now,
    Later,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    CheckAgain,
    Install,
    Pair,
    /// Show where the phone app can be downloaded.
    Download,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub step: Step,
    pub title: String,
    pub detail: String,
    /// What to do on the phone, in order.
    pub to_do: Vec<&'static str>,
    pub progress: Progress,
    pub button: Option<(Action, String)>,
    pub busy: bool,
    pub problem: bool,
}

impl Row {
    fn new(step: Step, progress: Progress, title: impl Into<String>, detail: impl Into<String>) -> Row {
        Row {
            step,
            title: title.into(),
            detail: detail.into(),
            to_do: Vec::new(),
            progress,
            button: None,
            busy: false,
            problem: false,
        }
    }

    fn now(step: Step, title: impl Into<String>, detail: impl Into<String>) -> Row {
        Row::new(step, Progress::Now, title, detail)
    }

    fn button(mut self, action: Action, label: impl Into<String>) -> Row {
        self.button = Some((action, label.into()));
        self
    }

    fn busy(mut self) -> Row {
        self.busy = true;
        self
    }

    fn problem(mut self) -> Row {
        self.problem = true;
        self
    }
}

/// `has_app`: this copy of Conduit brings the phone app.
pub fn rows(cable: &Cable, work: &Work, has_app: bool) -> [Row; 3] {
    let now = match cable {
        Cable::NoAdb | Cable::Nothing(_) | Cable::AsksForPermission | Cable::NoAccess | Cable::Several => {
            Step::PlugIn
        }
        Cable::Checking if *work == Work::Installed => Step::Pair,
        Cable::Checking => Step::PlugIn,
        Cable::NeedsApp { .. } => Step::App,
        Cable::Ready => Step::Pair,
    };
    [Step::PlugIn, Step::App, Step::Pair].map(|step| match step.cmp(&now) {
        std::cmp::Ordering::Less => quiet(step, Progress::Done),
        std::cmp::Ordering::Greater => quiet(step, Progress::Later),
        std::cmp::Ordering::Equal => match step {
            Step::PlugIn => plug_in(cable),
            Step::App => app(cable, work, has_app),
            Step::Pair => pair(work),
        },
    })
}

fn quiet(step: Step, progress: Progress) -> Row {
    let done = progress == Progress::Done;
    let (title, detail) = match step {
        Step::PlugIn => (if done { "Phone plugged in" } else { "Plug in your phone" }, ""),
        Step::App if done => ("Conduit is on the phone", ""),
        Step::App => ("Put Conduit on the phone", "One click: this computer copies the app over the cable."),
        Step::Pair => ("Pair", "By itself, over the cable. After that the cable is optional."),
    };
    Row::new(step, progress, title, detail)
}

fn plug_in(cable: &Cable) -> Row {
    const S: Step = Step::PlugIn;
    match cable {
        Cable::NoAdb => Row::now(
            S,
            "adb is missing",
            "Conduit talks to a new phone through Android's adb. Install the package android-tools (adb on Ubuntu and \
             Debian), then check again.",
        )
        .button(Action::CheckAgain, "Check again")
        .problem(),
        Cable::AsksForPermission => Row::now(
            S,
            "Look at the phone",
            "It asks “Allow USB debugging?”. Tick “Always allow from this computer” and tap Allow. No question there? \
             Unplug the phone and plug it in again.",
        ),
        Cable::NoAccess => Row::now(
            S,
            "This computer keeps adb from the phone",
            "The system's rules for phones on USB are missing. Install the package android-udev (Arch), android-tools \
             (Fedora) or android-sdk-platform-tools-common (Ubuntu and Debian), then plug the phone in again.",
        )
        .problem(),
        Cable::Several => Row::now(
            S,
            "More than one phone is plugged in",
            "Leave only the one you want to use with this computer.",
        )
        .problem(),
        Cable::Checking => Row::now(S, "Phone found", "Looking whether Conduit is on it…").busy(),
        Cable::Nothing(Some(maker)) => Row {
            to_do: usb_debugging(Some(*maker)).to_vec(),
            ..Row::now(
                S,
                "Switch on USB debugging",
                format!(
                    "Something made by {} is plugged in. If that is your phone, this is all it still needs:",
                    maker.name()
                ),
            )
        },
        Cable::Nothing(None) | Cable::NeedsApp { .. } | Cable::Ready => Row {
            to_do: usb_debugging(None).to_vec(),
            ..Row::now(
                S,
                "Plug in your phone",
                "Use a USB cable that can carry data; some only charge. The first time, the phone also needs USB \
                 debugging. Can't find a setting? Search for it in the phone's Settings.",
            )
        },
    }
}

fn app(cable: &Cable, work: &Work, has_app: bool) -> Row {
    const S: Step = Step::App;
    let model = match cable {
        Cable::NeedsApp { model } if !model.is_empty() => model.as_str(),
        _ => "your phone",
    };
    match work {
        Work::Installing => {
            Row::now(S, format!("Installing on {model}…"), "Some phones ask first: look at its screen.").busy()
        }
        // Seen again right after the install: the phone has not caught up yet.
        Work::Installed => Row::now(S, format!("Installed on {model}"), "Waiting for the phone…").busy(),
        _ if !has_app => Row::now(
            S,
            format!("Put Conduit on {model}"),
            "This copy of Conduit came without the phone app. Download it on the phone: the file Conduit-Companion of \
             the newest release.",
        )
        .button(Action::Download, "Show the code to scan"),
        Work::InstallFailed(why) => Row::now(S, format!("The app is not on {model} yet"), why.as_str())
            .button(Action::Install, "Try again")
            .problem(),
        _ => Row::now(
            S,
            format!("Put Conduit on {model}"),
            "This computer copies the app over the cable and allows it what it needs. Nothing is downloaded.",
        )
        .button(Action::Install, format!("Install on {model}")),
    }
}

fn pair(work: &Work) -> Row {
    match work {
        Work::PairingWaits(why) => Row::now(Step::Pair, "Pair", why.as_str()).button(Action::Pair, "Pair now"),
        _ => Row::now(Step::Pair, "Pairing…", "This takes a few seconds.").busy(),
    }
}

/// adb's answer to an install, in words for the guide.
pub fn install_outcome(output: &str, maker: Option<PhoneMaker>) -> Result<(), String> {
    let has = |code: &str| output.contains(code);
    if has("INSTALL_FAILED_OLDER_SDK") {
        return Err("Conduit needs Android 10 or later, and this phone has an older one.".into());
    }
    if has("INSTALL_FAILED_USER_RESTRICTED") || has("INSTALL_FAILED_ABORTED") {
        return Err(if maker == Some(PhoneMaker::Xiaomi) {
            "The phone did not allow it. Switch on Install via USB under Settings › Additional settings › Developer \
             options, try again and confirm on the phone within ten seconds."
        } else {
            "The phone did not allow it. Try again and confirm on its screen."
        }
        .into());
    }
    if has("INSTALL_FAILED_UPDATE_INCOMPATIBLE") {
        return Err("Another build of Conduit is on this phone, maybe for a second user. Uninstall it there, then try \
                    again."
            .into());
    }
    package_manager_outcome(output).map_err(|why| format!("{}.", why.trim_end_matches('.')))
}

/// Copies the phone app onto a new phone: rule 2's exception (CLAUDE.md). Only on the user's click that names the model,
/// and only while `serial` is the one Android phone on USB: adb is asked once more right before. `Err` says why not.
pub async fn put_app(adb: &Adb, serial: &str, apk: &Path, maker: Option<PhoneMaker>) -> Result<(), String> {
    const CHANGED: &str = "What is plugged in has changed. Leave only the one phone plugged in, then try again.";
    let listed = adb.devices().await.map_err(|_| CHANGED)?;
    let phones: Vec<&str> = listed.iter().filter(|e| is_usb_candidate(e)).map(|e| e.serial.as_str()).collect();
    if phones != [serial] {
        return Err(CHANGED.into());
    }
    let serial = Serial::parse(serial).map_err(|_| CHANGED)?;
    let args = install_args(&apk.to_string_lossy()).map_err(|_| "The phone app can't be read from this computer.")?;
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match adb.run(Some(&serial), &args, Duration::from_secs(300)).await {
        Ok(o) => {
            let said = format!("{}\n{}", o.stdout_text(), String::from_utf8_lossy(&o.stderr));
            install_outcome(&said, maker)
        }
        Err(AdbError::Timeout) => Err("The phone did not answer in time. Look at its screen, then try again.".into()),
        Err(_) => Err("The phone went away. Check the cable, then try again.".into()),
    }
}

/// Why pairing over the cable stopped (the reasons of `ConduitError`); `None` while Conduit tries again by itself.
pub fn pairing_problem(reason: Option<&str>, tries_again: bool) -> Option<&'static str> {
    match reason {
        Some("phone_off") => Some("Conduit is turned off on the phone. Open it there and turn it on."),
        Some("phone_paused") => Some("The phone keeps this computer away. Open Conduit there and tap Reconnect."),
        Some("unsupported") => Some("The Conduit app on the phone is too old for this. Update it, then pair."),
        _ if tries_again => None,
        _ => Some("The phone did not answer. Open Conduit on the phone, then pair."),
    }
}

/// The phone app's file name inside a package.
pub const PHONE_APP: &str = "Conduit-Companion.apk";

/// The phone app this copy brings. `told` (`CONDUIT_PHONE_APP`, set by the AppImage) is then the only place: there
/// `/usr/share` leads through a link in `/tmp`, which on a shared computer may belong to someone else, and what is found
/// here goes onto the phone.
pub fn phone_app(told: Option<PathBuf>, packages: &[&str]) -> Option<PathBuf> {
    let places = match told {
        Some(path) => vec![path],
        None => packages.iter().map(|d| Path::new(d).join(PHONE_APP)).collect(),
    };
    places.into_iter().find(|p| p.is_absolute() && std::fs::metadata(p).is_ok_and(|m| m.is_file()))
}

/// Where the packages put it.
pub const PACKAGES: [&str; 2] = ["/usr/local/share/conduit", "/usr/share/conduit"];

#[cfg(test)]
mod tests {
    use super::*;

    fn needs_app() -> Cable {
        Cable::NeedsApp { model: "SM J600G".into() }
    }

    fn every_cable() -> Vec<Cable> {
        vec![
            Cable::NoAdb,
            Cable::Nothing(None),
            Cable::Nothing(Some(PhoneMaker::Samsung)),
            Cable::AsksForPermission,
            Cable::NoAccess,
            Cable::Checking,
            needs_app(),
            Cable::Several,
            Cable::Ready,
        ]
    }

    fn now(cable: &Cable, work: &Work, has_app: bool) -> Row {
        let all = rows(cable, work, has_app);
        let mut now = all.iter().filter(|r| r.progress == Progress::Now);
        let row = now.next().expect("one step is next").clone();
        assert!(now.next().is_none(), "only one step is next: {cable:?} {work:?}");
        row
    }

    #[test]
    fn exactly_one_step_asks_and_only_that_one_has_a_button() {
        let works = [
            Work::None,
            Work::Installing,
            Work::Installed,
            Work::InstallFailed("x".into()),
            Work::Pairing,
            Work::PairingWaits("x".into()),
        ];
        for cable in every_cable() {
            for work in &works {
                for has_app in [true, false] {
                    let row = now(&cable, work, has_app);
                    for r in rows(&cable, work, has_app) {
                        assert!(r == row || (r.button.is_none() && !r.busy && r.to_do.is_empty()));
                        assert_eq!(r.progress == Progress::Done, r.step < row.step);
                    }
                    assert!(!(row.busy && row.button.is_some()), "nothing to press while it works");
                }
            }
        }
    }

    #[test]
    fn a_new_phone_goes_from_the_cable_to_paired() {
        assert_eq!(now(&Cable::Nothing(None), &Work::None, true).to_do.len(), 3);
        assert!(now(&Cable::Nothing(Some(PhoneMaker::Vivo)), &Work::None, true).to_do[0].contains("Software version"));
        assert!(now(&Cable::AsksForPermission, &Work::None, true).detail.contains("Allow USB debugging?"));
        assert_eq!(
            now(&needs_app(), &Work::None, true).button,
            Some((Action::Install, "Install on SM J600G".to_owned()))
        );
        // Never "switch on USB debugging" when it is on and the computer itself is in the way.
        let kept = now(&Cable::NoAccess, &Work::None, true);
        assert!(kept.problem && kept.to_do.is_empty() && kept.detail.contains("android-udev"));
        assert!(now(&needs_app(), &Work::Installing, true).busy);
        // Right after the install the watcher starts afresh: the guide does not jump back to the cable.
        assert_eq!(now(&Cable::Checking, &Work::Installed, true).step, Step::Pair);
        assert_eq!(now(&Cable::Checking, &Work::None, true).step, Step::PlugIn);
        assert!(now(&Cable::Ready, &Work::Pairing, true).busy);
        let waits = now(&Cable::Ready, &Work::PairingWaits("why".into()), true);
        assert_eq!((waits.detail.as_str(), waits.button.unwrap().0), ("why", Action::Pair));
    }

    #[test]
    fn nothing_is_installed_with_several_phones_or_without_the_app() {
        for cable in every_cable() {
            let action = now(&cable, &Work::None, true).button.map(|b| b.0);
            assert_eq!(action == Some(Action::Install), cable == needs_app(), "{cable:?}");
        }
        assert_eq!(now(&needs_app(), &Work::None, false).button.unwrap().0, Action::Download);
        assert_eq!(now(&needs_app(), &Work::InstallFailed("x".into()), false).button.unwrap().0, Action::Download);
        assert_eq!(now(&Cable::NoAdb, &Work::None, true).button.unwrap().0, Action::CheckAgain);
    }

    #[test]
    fn a_refused_install_says_what_to_do() {
        let ok = "Performing Streamed Install\nSuccess\n";
        assert_eq!(install_outcome(ok, None), Ok(()));
        let restricted = "adb: failed to install: Failure [INSTALL_FAILED_USER_RESTRICTED: Install canceled by user]";
        assert!(install_outcome(restricted, Some(PhoneMaker::Xiaomi)).unwrap_err().contains("Install via USB"));
        assert!(!install_outcome(restricted, Some(PhoneMaker::Samsung)).unwrap_err().contains("Install via USB"));
        assert!(install_outcome("Failure [INSTALL_FAILED_OLDER_SDK]", None).unwrap_err().contains("Android 10"));
        assert!(install_outcome("Failure [INSTALL_FAILED_UPDATE_INCOMPATIBLE: x]", None).unwrap_err().contains("Uninstall"));
        let no_answer = install_outcome("", None).unwrap_err();
        assert!(no_answer.ends_with('.') && !no_answer.ends_with(".."), "{no_answer}");
    }

    #[test]
    fn pairing_says_why_it_stopped_only_once_it_did() {
        assert_eq!(pairing_problem(None, true), None);
        assert!(pairing_problem(None, false).unwrap().contains("did not answer"));
        for r in ["phone_off", "phone_paused", "unsupported"] {
            assert_eq!(pairing_problem(Some(r), true), pairing_problem(Some(r), false));
            assert!(pairing_problem(Some(r), true).is_some());
        }
    }

    /// A pretend adb that lists `devices` and answers an install with `says`; it writes down every call.
    fn pretend_adb(tag: &str, devices: &str, says: &str) -> (PathBuf, Adb) {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("conduit-first-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("devices"), format!("List of devices attached\n{devices}")).unwrap();
        std::fs::write(dir.join("says"), says).unwrap();
        let d = dir.display();
        let script = format!(
            "#!/bin/sh\n[ -n \"$CONDUIT_TEST_PROBE\" ] && exit 0\necho \"$*\" >>'{d}/calls'\n\
             case \"$1\" in devices) cat '{d}/devices' ;; *) cat '{d}/says' ;; esac\n"
        );
        let path = dir.join("adb");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        // Another test's fork may still hold the file open for writing: wait for one clean start.
        for _ in 0..200 {
            match std::process::Command::new(&path).env("CONDUIT_TEST_PROBE", "1").status() {
                Err(e) if e.raw_os_error() == Some(26) => std::thread::sleep(Duration::from_millis(5)),
                _ => break,
            }
        }
        let adb = Adb::new(conduit_adb::AdbPath::from_path(path).unwrap());
        (dir, adb)
    }

    const PHONE: &str = "PHONE0001 device usb:1-1 product:p model:Demo_Phone device:d transport_id:1\n";
    const BOARD: &str = "BOARD0001 device usb:1-3 transport_id:3\n";

    async fn try_install(tag: &str, devices: &str, says: &str) -> (Result<(), String>, Vec<String>) {
        let (dir, adb) = pretend_adb(tag, devices, says);
        let r = put_app(&adb, "PHONE0001", Path::new("/usr/share/conduit/Conduit-Companion.apk"), None).await;
        let calls = std::fs::read_to_string(dir.join("calls")).unwrap_or_default();
        std::fs::remove_dir_all(&dir).unwrap();
        (r, calls.lines().map(str::to_owned).collect())
    }

    #[tokio::test]
    async fn the_app_goes_onto_the_one_phone_after_a_last_look() {
        let (r, calls) = try_install("one", &format!("{BOARD}{PHONE}"), "Performing Streamed Install\nSuccess\n").await;
        assert_eq!(r, Ok(()));
        assert_eq!(
            calls,
            ["devices -l", "-s PHONE0001 install --streaming -r /usr/share/conduit/Conduit-Companion.apk"]
        );
        let (r, _) = try_install("no", PHONE, "adb: failed to install x: Failure [INSTALL_FAILED_OLDER_SDK]\n").await;
        assert!(r.unwrap_err().contains("Android 10"));
    }

    /// Rule 2: another phone, two phones, a phone over the network or none: nothing is installed anywhere.
    #[tokio::test]
    async fn nothing_is_installed_once_the_cable_changed() {
        let other = PHONE.replace("PHONE0001", "PHONE0002");
        let wireless = PHONE.replace("PHONE0001", "192.168.1.5:5555");
        let asks = "PHONE0001 unauthorized usb:1-1 transport_id:1\n";
        let lists = [String::new(), other.clone(), format!("{PHONE}{other}"), wireless, asks.into(), BOARD.into()];
        for (i, list) in lists.iter().enumerate() {
            let (r, calls) = try_install(&format!("changed{i}"), list, "Success\n").await;
            assert!(r.unwrap_err().contains("has changed"), "{list}");
            assert_eq!(calls, ["devices -l"], "{list}");
        }
    }

    #[test]
    fn the_maker_is_read_from_the_kernels_list() {
        let dir = std::env::temp_dir().join(format!("conduit-usb-{}", std::process::id()));
        for (device, id) in [("1-1", "1d6b\n"), ("1-2", "04e8\n"), ("usb1", "zzzz\n")] {
            std::fs::create_dir_all(dir.join(device)).unwrap();
            std::fs::write(dir.join(device).join("idVendor"), id).unwrap();
        }
        std::fs::create_dir_all(dir.join("1-2:1.0")).unwrap(); // an interface: it has no number
        assert_eq!(plugged_in_maker(&dir), Some(PhoneMaker::Samsung));
        std::fs::remove_dir_all(dir.join("1-2")).unwrap();
        assert_eq!(plugged_in_maker(&dir), None);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(plugged_in_maker(&dir), None, "no list at all");
    }

    #[test]
    fn the_phone_app_comes_only_from_where_it_was_said_to_be() {
        let dir = std::env::temp_dir().join(format!("conduit-apk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let packages = [dir.to_str().unwrap()];
        assert_eq!(phone_app(None, &packages), None);
        let apk = dir.join(PHONE_APP);
        std::fs::write(&apk, b"x").unwrap();
        assert_eq!(phone_app(None, &packages), Some(apk.clone()));
        assert_eq!(phone_app(Some(apk.clone()), &[]), Some(apk));
        assert_eq!(phone_app(Some(dir.join("gone.apk")), &packages), None, "no falling back to another place");
        assert_eq!(phone_app(Some(PathBuf::from("Conduit-Companion.apk")), &packages), None, "never a relative path");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

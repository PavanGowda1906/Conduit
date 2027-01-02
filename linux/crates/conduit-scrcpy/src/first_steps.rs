//! The guide Home shows until a phone is paired (`Helpers/FirstSteps.swift` on the Mac): three steps, and only the one
//! that is next asks for something. Built from what the cable, the installer and the pairing say. Only three functions
//! act: [`put_app`] installs the phone app, [`switched_on`] waits for a switch on the phone, and [`plugged_in_maker`]
//! reads what the kernel lists.

pub use crate::phone_maker::{usb_debugging, PhoneMaker};
use crate::phone_maker::{refused_install, Kind};
use crate::shell::{install_args, package_manager_outcome, ShellCommand};
use conduit_adb::{is_usb_candidate, Adb, AdbError, AdbOutput, Serial};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The first phone maker among the devices the kernel lists. `devices` is `/sys/bus/usb/devices`; reading it wakes
/// no device.
pub fn plugged_in_maker(devices: &Path) -> Option<PhoneMaker> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(devices).ok()?.flatten().map(|e| e.path()).collect();
    all.sort();
    let read = |device: &Path, what: &str| std::fs::read_to_string(device.join(what)).ok().map(|s| s.trim().to_owned());
    all.iter().find_map(|device| {
        let vendor = u16::from_str_radix(&read(device, "idVendor")?, 16).ok()?;
        let names: Vec<String> = ["manufacturer", "product"].iter().filter_map(|what| read(device, what)).collect();
        PhoneMaker::from_usb(vendor, &names)
    })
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
    /// Xiaomi's "Install via USB" is off. Conduit goes on by itself once it is on. `opened`: the phone shows its
    /// Developer options.
    NeedsSwitch { opened: bool },
    Pairing,
    /// Why it is not paired, and that Conduit does not go on by itself.
    PairingWaits(String),
    /// Restarted and not opened since: Android runs none of its apps, Conduit included, before the PIN.
    WaitsForPin,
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
    ShowScreen,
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
    /// Also offers the way without a cable.
    pub other_way: bool,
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
            other_way: false,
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

    fn other_way(mut self) -> Row {
        self.other_way = true;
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
            .other_way()
            .problem(),
        Work::NeedsSwitch { opened } => Row {
            to_do: vec![
                "Switch on Install via USB. The phone may ask for a Xiaomi account and a SIM card.",
                "Switch on USB debugging (Security settings) too: it lets this computer set up the rest.",
            ],
            ..Row::now(
                S,
                format!("{model} needs your OK first"),
                format!(
                    "It keeps computers from installing apps until you allow that. {} Conduit goes on by itself as soon \
                     as the first switch is on.",
                    if *opened {
                        "Its Developer options are open on its screen now."
                    } else {
                        "On the phone, open Settings › Additional settings › Developer options."
                    }
                ),
            )
            .button(Action::Install, "Try again")
            .other_way()
        },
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
        Work::WaitsForPin => Row::now(
            Step::Pair,
            "The phone wants its PIN",
            "It was restarted, and Android opens no app before that. Type it on the phone, or show its screen here and type it \
             on this computer. Conduit then goes on by itself.",
        )
        .button(Action::ShowScreen, "Show its screen"),
        _ => Row::now(Step::Pair, "Pairing…", "This takes a few seconds.").busy(),
    }
}

/// The phone or its owner said no: [`Kind`] tells what to do about it.
pub(crate) fn was_refused(output: &str) -> bool {
    output.contains("INSTALL_FAILED_USER_RESTRICTED") || output.contains("INSTALL_FAILED_ABORTED")
}

/// adb's answer to an install, in words for the guide.
pub fn install_outcome(output: &str) -> Result<(), String> {
    let has = |code: &str| output.contains(code);
    if has("INSTALL_FAILED_OLDER_SDK") {
        return Err("Conduit needs Android 9 or later, and this phone has an older one.".into());
    }
    if has("INSTALL_FAILED_VERIFICATION") {
        return Err("Google Play Protect stopped it. Look at the phone's screen, or switch off Verify apps over USB in its \
                    Developer options, then try again."
            .into());
    }
    if has("INSTALL_FAILED_UPDATE_INCOMPATIBLE") {
        return Err("Another build of Conduit is on this phone, maybe for a second user. Uninstall it there, then try \
                    again."
            .into());
    }
    package_manager_outcome(output).map_err(|why| format!("{}.", why.trim_end_matches('.')))
}

const ASK: Duration = Duration::from_secs(10);
const OPTIONS: &str = "am start -a android.settings.APPLICATION_DEVELOPMENT_SETTINGS";

/// Still the one Android phone on USB.
async fn is_alone(adb: &Adb, serial: &Serial) -> bool {
    let listed = adb.devices().await.unwrap_or_default();
    listed.iter().filter(|e| is_usb_candidate(e)).map(|e| e.serial.as_str()).eq([serial.as_str()])
}

/// Part of the same click: who made the phone and whether its switch for this is off. Nothing else is read.
async fn kind(adb: &Adb, serial: &Serial) -> Option<Kind> {
    if !is_alone(adb, serial).await {
        return None;
    }
    let said = adb.shell(serial, &Kind::read().to_shell_line(), ASK).await.ok().filter(|o| o.success())?;
    Kind::parse(&said.stdout_text())
}

/// Copies the phone app onto a new phone: rule 2's exception (CLAUDE.md). Only on the user's click that names the model,
/// and only while `serial` is the one Android phone on USB: adb is asked once more right before. What became of it: with
/// a switch in the way the phone shows that switch, and [`switched_on`] tells when to come back.
pub async fn put_app(adb: &Adb, serial: &str, apk: &Path) -> Work {
    let failed = |why: &str| Work::InstallFailed(why.to_owned());
    let changed = || failed("What is plugged in has changed. Leave only the one phone plugged in, then try again.");
    let Ok(serial) = Serial::parse(serial) else { return changed() };
    if !is_alone(adb, &serial).await {
        return changed();
    }
    let Ok(args) = install_args(&apk.to_string_lossy()) else {
        return failed("The phone app can't be read from this computer.");
    };
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let said = match adb.run(Some(&serial), &args, Duration::from_secs(300)).await {
        Ok(o) => format!("{}\n{}", o.stdout_text(), String::from_utf8_lossy(&o.stderr)),
        Err(AdbError::Timeout) => return failed("The phone did not answer in time. Look at its screen, then try again."),
        Err(_) => return failed("The phone went away. Check the cable, then try again."),
    };
    if !was_refused(&said) {
        return install_outcome(&said).map_or_else(Work::InstallFailed, |()| Work::Installed);
    }
    let kind = kind(adb, &serial).await;
    if !kind.is_some_and(Kind::keeps_apps_out) {
        return failed(refused_install(kind.and_then(|k| k.maker)));
    }
    let shown = adb.shell(&serial, &ShellCommand::raw(OPTIONS).to_shell_line(), ASK).await;
    // `am` says "Error" for a page that does not exist, and still ends well.
    let is_open = |o: AdbOutput| o.success() && !format!("{}{}", o.stdout_text(), String::from_utf8_lossy(&o.stderr)).contains("Error");
    Work::NeedsSwitch { opened: shown.is_ok_and(is_open) }
}

/// After [`Work::NeedsSwitch`]: `true` as soon as the switch is on. Asks every `pause`, `times` times; `false` then.
pub async fn switched_on(adb: &Adb, serial: &str, pause: Duration, times: u32) -> bool {
    let Ok(serial) = Serial::parse(serial) else { return false };
    for _ in 0..times {
        tokio::time::sleep(pause).await;
        if kind(adb, &serial).await.is_some_and(|k| !k.keeps_apps_out()) {
            return true;
        }
    }
    false
}

/// The answer of [`crate::shell::user_state`]: nobody has typed the PIN since the phone started.
fn is_before_the_pin(answer: &str) -> bool {
    answer.contains("RUNNING_LOCKED")
}

/// `None`: it does not say.
pub async fn waits_for_pin(adb: &Adb, serial: &str) -> Option<bool> {
    let serial = Serial::parse(serial).ok()?;
    let said = adb.shell(&serial, &crate::shell::user_state().to_shell_line(), ASK).await.ok()?;
    said.success().then(|| is_before_the_pin(&said.stdout_text()))
}

/// For a phone whose screen is broken: the same words as on the Mac.
pub const BROKEN_TITLE: &str = "Is the phone's screen broken?";
pub const BROKEN_INTRO: &str = "Once the phone has allowed this computer, you see its screen here and use it with this computer's mouse \
                                and keyboard. Getting there depends on what still works:";
pub const BROKEN_CASES: [&str; 4] = [
    "It allowed this computer before: plug it in, there is nothing to do on the phone. If it wants its PIN, open Mirror, type it on \
     this computer and press Enter. That page may stay black; a pattern then has to be drawn blind with the mouse.",
    "You see its picture, but touch is dead: connect a USB mouse to the phone with an OTG adapter. With it, pair a Bluetooth mouse: \
     that one goes on working while the cable is in this computer. Then follow the steps above.",
    "It stays dark: some phones with USB-C show their picture on a monitor or TV through a USB-C hub. Connect a mouse to the hub too.",
    "None of this works, and it never allowed this computer: then Conduit can't get in. Android protects what is on the phone.",
];
pub const BROKEN_LATER: &str = "Android 11 and newer forget a computer after 7 days without it, and then ask on the broken screen again. \
                                Once the phone is paired, Conduit can switch that off, and open Mirror by itself: Settings › \
                                Set up your phone.";

/// After [`Work::NeedsSwitch`], once Conduit has stopped looking.
pub const SWITCH_STAYED_OFF: &str =
    "Install via USB is still off on the phone. Switch it on in its Developer options, then try again.";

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
            Work::NeedsSwitch { opened: true },
            Work::Pairing,
            Work::PairingWaits("x".into()),
            Work::WaitsForPin,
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
        assert!(now(&Cable::Nothing(Some(PhoneMaker::Vivo)), &Work::None, true).to_do[0].contains("software version"));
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
        assert_eq!(now(&Cable::Ready, &Work::WaitsForPin, true).button.unwrap().0, Action::ShowScreen);
        let said = ["RUNNING_LOCKED\n", "RUNNING_UNLOCKED\n", "Error: unknown command\n", ""].map(is_before_the_pin);
        assert_eq!(said, [true, false, false, false]);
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
    fn a_failed_install_says_what_to_do() {
        let ok = "Performing Streamed Install\nSuccess\n";
        assert_eq!(install_outcome(ok), Ok(()));
        assert!(install_outcome("Failure [INSTALL_FAILED_OLDER_SDK]").unwrap_err().contains("Android 9"));
        assert!(install_outcome("Failure [INSTALL_FAILED_VERIFICATION_FAILURE]").unwrap_err().contains("Play Protect"));
        assert!(install_outcome("Failure [INSTALL_FAILED_UPDATE_INCOMPATIBLE: x]").unwrap_err().contains("Uninstall"));
        let no_answer = install_outcome("").unwrap_err();
        assert!(no_answer.ends_with('.') && !no_answer.ends_with(".."), "{no_answer}");
    }

    #[test]
    fn a_switch_in_the_way_is_named_with_a_way_around_it() {
        for opened in [true, false] {
            let row = now(&needs_app(), &Work::NeedsSwitch { opened }, true);
            assert!(row.to_do[0].contains("Install via USB") && row.to_do[1].contains("Security settings"));
            assert_eq!(row.detail.contains("open on its screen"), opened);
            assert!(row.other_way && row.button.unwrap().0 == Action::Install);
        }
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
             case \"$*\" in devices*) cat '{d}/devices' ;; *getprop*) cat '{d}/kind' 2>/dev/null ;; *'am start'*) \
             [ ! -f '{d}/page' ] || cat '{d}/page' >&2 ;; \
             *) cat '{d}/says' ;; esac\n"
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

    async fn try_install(tag: &str, devices: &str, says: &str) -> (Work, Vec<String>) {
        let (dir, adb) = pretend_adb(tag, devices, says);
        let r = put_app(&adb, "PHONE0001", Path::new("/usr/share/conduit/Conduit-Companion.apk")).await;
        let calls = std::fs::read_to_string(dir.join("calls")).unwrap_or_default();
        std::fs::remove_dir_all(&dir).unwrap();
        (r, calls.lines().map(str::to_owned).collect())
    }

    #[tokio::test]
    async fn the_app_goes_onto_the_one_phone_after_a_last_look() {
        let (r, calls) = try_install("one", &format!("{BOARD}{PHONE}"), "Performing Streamed Install\nSuccess\n").await;
        assert_eq!(r, Work::Installed);
        assert_eq!(
            calls,
            ["devices -l", "-s PHONE0001 install --streaming -r /usr/share/conduit/Conduit-Companion.apk"]
        );
        let (r, _) = try_install("no", PHONE, "adb: failed to install x: Failure [INSTALL_FAILED_OLDER_SDK]\n").await;
        assert!(matches!(r, Work::InstallFailed(why) if why.contains("Android 9")));
    }

    /// The whole way on a Xiaomi phone whose switch is off, and what the other makers' phones get to read.
    #[tokio::test]
    async fn a_refusing_phone_is_asked_why_and_shown_its_switch() {
        const NO: &str = "adb: failed to install x: Failure [INSTALL_FAILED_USER_RESTRICTED: Install canceled by user]\n";
        let apk = Path::new("/usr/share/conduit/Conduit-Companion.apk");
        let (dir, adb) = pretend_adb("switch", PHONE, NO);
        let say = |kind: &str| std::fs::write(dir.join("kind"), kind).unwrap();
        let calls = || std::fs::read_to_string(dir.join("calls")).unwrap();
        say("Xiaomi\nV140\n\n\n\n");
        assert_eq!(put_app(&adb, "PHONE0001", apk).await, Work::NeedsSwitch { opened: true });
        assert!(calls().ends_with(&format!("-s PHONE0001 shell {OPTIONS}\n")), "{}", calls());
        let soon = Duration::from_millis(1);
        assert!(!switched_on(&adb, "PHONE0001", soon, 2).await);
        say("Xiaomi\nV140\n\n1\n\n");
        assert!(switched_on(&adb, "PHONE0001", soon, 2).await);
        // A phone without that page: the guide says the way there instead.
        std::fs::write(dir.join("page"), "Error: Activity not started, unable to resolve Intent\n").unwrap();
        say("Xiaomi\nV140\n\n\n\n");
        assert_eq!(put_app(&adb, "PHONE0001", apk).await, Work::NeedsSwitch { opened: false });
        // On, and refused all the same: nobody tapped Install. No settings are opened for that.
        let opened = calls().matches("am start").count();
        for (kind, word) in [("Xiaomi\nV140\n\n1\n\n", "ten seconds"), ("vivo\n\n\n\n\n", "password"), ("", "Install via USB")] {
            say(kind);
            assert!(matches!(put_app(&adb, "PHONE0001", apk).await, Work::InstallFailed(why) if why.contains(word)));
        }
        assert_eq!(calls().matches("am start").count(), opened);
        // Another phone took its place: that one is asked nothing.
        std::fs::write(dir.join("devices"), format!("List\n{}", PHONE.replace("0001", "0002"))).unwrap();
        let before = calls();
        assert!(!switched_on(&adb, "PHONE0001", soon, 1).await);
        assert_eq!(calls(), before + "devices -l\n");
        std::fs::remove_dir_all(&dir).unwrap();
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
            assert!(matches!(r, Work::InstallFailed(why) if why.contains("has changed")), "{list}");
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
        std::fs::write(dir.join("1-1/idVendor"), "18d1\n").unwrap();
        std::fs::write(dir.join("1-1/manufacturer"), "Nothing\n").unwrap();
        assert_eq!(plugged_in_maker(&dir), Some(PhoneMaker::Nothing), "the number alone would say Google");
        std::fs::remove_dir_all(dir.join("1-1")).unwrap();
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

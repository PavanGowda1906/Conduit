//! What Conduit needs on the phone, asked and granted over adb (port of Helpers/PhoneSetup.swift): the
//! grants Android otherwise hides in its settings, and that Restricted Settings (Android 15 and 16) blocks
//! for an app from outside the store. Each is read back before it counts. Fixed commands only; the one word
//! from the phone, its list of accessibility services, is checked first.

use super::{ShellCommand, COMPANION_PACKAGE as PACKAGE};
use std::collections::BTreeMap;
use std::future::Future;

pub const LISTENER: &str = "com.conduit.companion/com.conduit.companion.NotificationRelayService";
const LISTENER_SHORT: &str = "com.conduit.companion/.NotificationRelayService";
pub const INPUT_SERVICE: &str = "com.conduit.companion/com.conduit.companion.ConduitInputAccessibilityService";
const INPUT_SERVICE_SHORT: &str = "com.conduit.companion/.ConduitInputAccessibilityService";
/// MIUI's own app-op for "Autostart"; it has a number but no name.
const AUTOSTART_OP: &str = "10008";

/// In the order they are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Grant {
    NotificationAccess,
    AllFilesAccess,
    PostNotifications,
    BatteryUnrestricted,
    /// Xiaomi, Redmi and POCO: without it Conduit stays closed after an update or a restart.
    Autostart,
    ScreenWake,
    NearbyDevices,
    WirelessDebuggingKeeper,
    ScreenCaptureNoPrompt,
    ConduitInput,
    Camera,
}

impl Grant {
    pub const ALL: [Grant; 11] = [
        Grant::NotificationAccess,
        Grant::AllFilesAccess,
        Grant::PostNotifications,
        Grant::BatteryUnrestricted,
        Grant::Autostart,
        Grant::ScreenWake,
        Grant::NearbyDevices,
        Grant::WirelessDebuggingKeeper,
        Grant::ScreenCaptureNoPrompt,
        Grant::ConduitInput,
        Grant::Camera,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Grant::NotificationAccess => "Notification access",
            Grant::AllFilesAccess => "All Files Access",
            Grant::PostNotifications => "Notifications",
            Grant::BatteryUnrestricted => "Unrestricted battery",
            Grant::Autostart => "Start by itself",
            Grant::ScreenWake => "Wake the phone for a mirror",
            Grant::NearbyDevices => "Nearby devices (Bluetooth finder)",
            Grant::WirelessDebuggingKeeper => "Keep Wireless debugging on",
            Grant::ScreenCaptureNoPrompt => "Mirror without a tap on the phone",
            Grant::ConduitInput => "Control and type from this computer",
            Grant::Camera => "Phone camera",
        }
    }

    /// Silent screen capture, remote input and the camera: only when the user clicks to set them up.
    pub fn needs_explicit_consent(self) -> bool {
        matches!(self, Grant::ScreenCaptureNoPrompt | Grant::ConduitInput | Grant::Camera)
    }

    /// The Android version that brought it. Older ones list it for the app and never grant it.
    fn first_sdk(self) -> u32 {
        match self {
            Grant::PostNotifications => 33,
            Grant::NearbyDevices => 31,
            Grant::AllFilesAccess => 30,
            _ => 0,
        }
    }
}

/// The phone's Android, and whether it is Xiaomi's (MIUI or HyperOS).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct System {
    pub sdk: u32,
    pub xiaomi: bool,
}

impl System {
    pub fn read() -> ShellCommand {
        ShellCommand::raw("getprop ro.build.version.sdk; getprop ro.miui.ui.version.name; getprop ro.mi.os.version.name")
    }

    pub fn parse(output: &str) -> Option<System> {
        let mut lines = output.split('\n').map(str::trim);
        let sdk = lines.next()?.parse().ok()?;
        Some(System { sdk, xiaomi: lines.any(|l| !l.is_empty()) })
    }

    pub fn needs(self) -> Vec<Grant> {
        Grant::ALL.into_iter().filter(|g| g.first_sdk() <= self.sdk && (self.xiaomi || *g != Grant::Autostart)).collect()
    }
}

/// Reads whether `grant` is in place.
pub fn check(grant: Grant) -> ShellCommand {
    let op = |name| ShellCommand::words(["appops", "get", PACKAGE, name]);
    let secure = |name| ShellCommand::words(["settings", "get", "secure", name]);
    match grant {
        Grant::NotificationAccess => secure("enabled_notification_listeners"),
        Grant::ConduitInput => secure("enabled_accessibility_services"),
        Grant::AllFilesAccess => ShellCommand::words(["appops", "get", "--uid", PACKAGE, "MANAGE_EXTERNAL_STORAGE"]),
        Grant::Autostart => op(AUTOSTART_OP),
        Grant::ScreenWake => op("TURN_SCREEN_ON"),
        Grant::ScreenCaptureNoPrompt => op("PROJECT_MEDIA"),
        Grant::BatteryUnrestricted => ShellCommand::words(["dumpsys", "deviceidle", "whitelist"]),
        Grant::PostNotifications | Grant::NearbyDevices | Grant::WirelessDebuggingKeeper | Grant::Camera => {
            ShellCommand::words(["dumpsys", "package", PACKAGE])
        }
    }
}

/// Grants it. `current` is what [`check`] printed: the phone's other accessibility services stay. `None`
/// when that holds anything but component names, so nothing unexpected reaches the shell.
pub fn grant(grant: Grant, current: &str) -> Option<ShellCommand> {
    let op = |name| ShellCommand::words(["appops", "set", PACKAGE, name, "allow"]);
    let permission = |name| ShellCommand::words(["pm", "grant", PACKAGE, name]);
    Some(match grant {
        Grant::NotificationAccess => ShellCommand::words(["cmd", "notification", "allow_listener", LISTENER]),
        Grant::AllFilesAccess => ShellCommand::words(["appops", "set", "--uid", PACKAGE, "MANAGE_EXTERNAL_STORAGE", "allow"]),
        Grant::PostNotifications => permission("android.permission.POST_NOTIFICATIONS"),
        Grant::Camera => permission("android.permission.CAMERA"),
        Grant::BatteryUnrestricted => ShellCommand::words(["cmd", "deviceidle", "whitelist", "+com.conduit.companion"]),
        // Twice: MIUI allows it by default, and Android drops an entry that goes back to the default. Reading it
        // then says "No operations.", as if nothing was allowed. The second call writes it down again.
        Grant::Autostart => ShellCommand::raw(
            "appops set com.conduit.companion 10008 allow; appops set com.conduit.companion 10008 allow",
        ),
        Grant::ScreenWake => op("TURN_SCREEN_ON"),
        Grant::NearbyDevices => permission("android.permission.BLUETOOTH_ADVERTISE")
            .then(permission("android.permission.BLUETOOTH_CONNECT")),
        Grant::WirelessDebuggingKeeper => permission("android.permission.WRITE_SECURE_SETTINGS"),
        Grant::ScreenCaptureNoPrompt => op("PROJECT_MEDIA"),
        Grant::ConduitInput => {
            let list = Some(current.trim()).filter(|l| *l != "null").unwrap_or("");
            if !list.chars().all(|c| c.is_ascii_alphanumeric() || "._/$:".contains(c)) {
                return None;
            }
            let next = if list.is_empty() { INPUT_SERVICE.to_owned() } else { format!("{list}:{INPUT_SERVICE}") };
            ShellCommand::words(["settings", "put", "secure", "enabled_accessibility_services", next.as_str()])
                .then(ShellCommand::words(["settings", "put", "secure", "accessibility_enabled", "1"]))
        }
    })
}

/// Whether what [`check`] printed shows the grant in place.
pub fn is_granted(grant: Grant, output: &str) -> bool {
    let has = |s: &str| output.contains(s);
    let lists = |a: &str, b: &str| output.split([':', '\n']).map(str::trim).any(|c| c == a || c == b);
    match grant {
        Grant::NotificationAccess => lists(LISTENER, LISTENER_SHORT),
        Grant::ConduitInput => lists(INPUT_SERVICE, INPUT_SERVICE_SHORT),
        // `Uid mode: MANAGE_EXTERNAL_STORAGE: allow` (or the package line on older builds).
        Grant::AllFilesAccess => has("MANAGE_EXTERNAL_STORAGE: allow"),
        Grant::PostNotifications => has("android.permission.POST_NOTIFICATIONS: granted=true"),
        Grant::Camera => has("android.permission.CAMERA: granted=true"),
        Grant::BatteryUnrestricted => has(",com.conduit.companion,"),
        Grant::Autostart => has("(10008): allow"),
        // Before Android 14 there is no such app-op: nothing to grant.
        Grant::ScreenWake => has("TURN_SCREEN_ON: allow") || has("Unknown operation"),
        Grant::ScreenCaptureNoPrompt => has("PROJECT_MEDIA: allow"),
        Grant::WirelessDebuggingKeeper => has("android.permission.WRITE_SECURE_SETTINGS: granted=true"),
        // Before Android 12 the permissions do not exist (the beacon needs none).
        Grant::NearbyDevices => {
            !has("android.permission.BLUETOOTH_ADVERTISE")
                || (has("android.permission.BLUETOOTH_ADVERTISE: granted=true")
                    && has("android.permission.BLUETOOTH_CONNECT: granted=true"))
        }
    }
}

/// What the phone said to one command.
#[derive(Clone, Debug, Default)]
pub struct Answer {
    pub succeeded: bool,
    pub output: String,
    pub error: String,
}

/// Whether it is in place; `None` when the phone gave no answer to go by.
pub fn state(grant: Grant, a: &Answer) -> Option<bool> {
    if a.succeeded {
        return Some(is_granted(grant, &a.output));
    }
    // An app-op this Android does not have: nothing to grant there. It says so as an error.
    (a.output.contains("Unknown operation") || a.error.contains("Unknown operation")).then_some(true)
}

pub type Granted = BTreeMap<Grant, bool>;

/// One question without an answer is something left to do; only a phone that is gone ends it all.
pub fn result(asked: &[Grant], answers: &Granted, still_there: bool) -> Granted {
    if answers.len() < asked.len() && !still_there {
        return Granted::new();
    }
    asked.iter().map(|g| (*g, answers.get(g).copied().unwrap_or(false))).collect()
}

/// The one phone all of this is about. `None`: it could not be asked at all.
pub trait Phone {
    fn run(&self, command: ShellCommand) -> impl Future<Output = Option<Answer>> + Send;
}

async fn system(phone: &impl Phone) -> Option<System> {
    let a = phone.run(System::read()).await.filter(|a| a.succeeded)?;
    System::parse(&a.output)
}

async fn needed(phone: &impl Phone, wanted: Wanted) -> Vec<Grant> {
    system(phone).await.map(System::needs).unwrap_or_default().into_iter().filter(|g| wanted.has(*g)).collect()
}

/// Which grants a run is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wanted {
    /// The user clicked "Set up everything".
    Everything,
    /// By itself after a pairing over the cable: nothing that needs a click of its own.
    Automatic,
}

impl Wanted {
    fn has(self, g: Grant) -> bool {
        self == Wanted::Everything || !g.needs_explicit_consent()
    }
}

/// Reads everything this phone's Android knows. Empty when the phone is gone.
pub async fn check_all(phone: &(impl Phone + Sync)) -> Granted {
    let asked = needed(phone, Wanted::Everything).await;
    let mut answers = Granted::new();
    for g in &asked {
        if let Some(ok) = phone.run(check(*g)).await.and_then(|a| state(*g, &a)) {
            answers.insert(*g, ok);
        }
    }
    let still_there = answers.len() == asked.len() || system(phone).await.is_some();
    result(&asked, &answers, still_there)
}

/// Whether a Xiaomi phone that refused something says its switch "USB debugging (Security settings)" is off: MIUI
/// keeps some of this from adb then. Only asked when something was refused.
pub async fn is_locked(phone: &(impl Phone + Sync), after: &Granted) -> bool {
    let refused = after.iter().any(|(g, on)| !on && !g.needs_explicit_consent());
    if !refused || !after.contains_key(&Grant::Autostart) {
        return false;
    }
    let said = phone.run(ShellCommand::raw("getprop persist.security.adbinput")).await;
    said.is_some_and(|a| a.succeeded && a.output.trim() != "1")
}

/// Grants what is missing of `wanted`, then reads everything.
pub async fn grant_all(phone: &(impl Phone + Sync), wanted: Wanted) -> Granted {
    for g in needed(phone, wanted).await {
        let Some(now) = phone.run(check(g)).await.filter(|a| state(g, a) == Some(false)) else { continue };
        if let Some(command) = grant(g, &now.output) {
            phone.run(command).await;
        }
    }
    check_all(phone).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_adb::Serial;
    use std::sync::Mutex;

    fn needed(sdk: u32, xiaomi: bool) -> Vec<Grant> {
        System { sdk, xiaomi }.needs()
    }

    #[test]
    fn every_command_is_fixed() {
        for g in Grant::ALL {
            assert!(!check(g).render().is_empty());
            assert!(grant(g, "").is_some(), "{g:?}");
        }
        let line = |g| grant(g, "").map(|c| c.render()).unwrap_or_default();
        assert_eq!(line(Grant::NotificationAccess), format!("cmd notification allow_listener {LISTENER}"));
        assert_eq!(line(Grant::BatteryUnrestricted), "cmd deviceidle whitelist +com.conduit.companion");
        assert_eq!(
            line(Grant::NearbyDevices),
            "pm grant com.conduit.companion android.permission.BLUETOOTH_ADVERTISE ; \
             pm grant com.conduit.companion android.permission.BLUETOOTH_CONNECT"
        );
        assert_eq!(check(Grant::AllFilesAccess).render(), "appops get --uid com.conduit.companion MANAGE_EXTERNAL_STORAGE");
    }

    /// Never a TCP, Shizuku or mDNS serial: the type refuses them. The bridge only through its own door.
    #[test]
    fn refuses_other_serials() {
        let long = "a".repeat(65);
        for bad in ["", "192.168.1.5:5555", "127.0.0.1:40000", "adb-x._adb-tls-connect._tcp", "a b", "x;reboot", &long] {
            assert!(Serial::parse(bad).is_err(), "{bad}");
        }
        assert!(Serial::parse("TESTSERIAL01").is_ok() && Serial::parse_bridge("127.0.0.1:40000").is_ok());
        assert!(Serial::parse_bridge("192.168.1.5:5555").is_err());
    }

    #[test]
    fn reads_notification_listener_state() {
        let is = |s| is_granted(Grant::NotificationAccess, s);
        assert!(is("com.other/.L:com.conduit.companion/com.conduit.companion.NotificationRelayService\n"));
        assert!(is("com.conduit.companion/.NotificationRelayService"));
        assert!(!is("null\n") && !is("com.other/.L\n"));
    }

    #[test]
    fn reads_all_files_access_state() {
        let is = |s| is_granted(Grant::AllFilesAccess, s);
        assert!(is("Uid mode: MANAGE_EXTERNAL_STORAGE: allow\nMANAGE_EXTERNAL_STORAGE: default; time=+2m ago\n"));
        assert!(!is("Uid mode: MANAGE_EXTERNAL_STORAGE: default\n") && !is("No operations.\n"));
    }

    #[test]
    fn reads_post_notifications_state() {
        let is = |s| is_granted(Grant::PostNotifications, s);
        assert!(is("  android.permission.POST_NOTIFICATIONS: granted=true, flags=[ USER_SET ]"));
        assert!(!is("  android.permission.POST_NOTIFICATIONS: granted=false, flags=[ USER_SET ]"));
    }

    #[test]
    fn reads_the_new_grants() {
        assert!(is_granted(Grant::BatteryUnrestricted, "system,com.android.x,1000\nuser,com.conduit.companion,10259\n"));
        assert!(!is_granted(Grant::BatteryUnrestricted, "user,com.conduit.companion.other,10259\n"));
        assert!(is_granted(Grant::ScreenWake, "TURN_SCREEN_ON: allow; time=+1s ago"));
        assert!(is_granted(Grant::ScreenWake, "Error: Unknown operation string: TURN_SCREEN_ON"));
        assert!(!is_granted(Grant::ScreenWake, "TURN_SCREEN_ON: default; rejectTime=+1m ago"));
        assert!(is_granted(Grant::ScreenCaptureNoPrompt, "PROJECT_MEDIA: allow"));
        assert!(!is_granted(Grant::ScreenCaptureNoPrompt, "PROJECT_MEDIA: ignore; rejectTime=+35m ago"));
        let both = "android.permission.BLUETOOTH_ADVERTISE: granted=true\nandroid.permission.BLUETOOTH_CONNECT: granted=true";
        assert!(is_granted(Grant::NearbyDevices, both));
        assert!(!is_granted(Grant::NearbyDevices, "android.permission.BLUETOOTH_ADVERTISE: granted=false"));
        assert!(is_granted(Grant::NearbyDevices, "no bluetooth permissions on this API level"));
        assert!(is_granted(Grant::WirelessDebuggingKeeper, "android.permission.WRITE_SECURE_SETTINGS: granted=true"));
        assert!(is_granted(Grant::Camera, "android.permission.CAMERA: granted=true, flags=[ USER_SET ]"));
        assert!(!is_granted(Grant::Camera, "android.permission.CAMERA\nandroid.permission.CAMERA: granted=false"));
        assert!(is_granted(Grant::ConduitInput, &format!("com.x/.A:{INPUT_SERVICE}\n")));
        assert!(!is_granted(Grant::ConduitInput, "null\n"));
    }

    /// Android 11 (Galaxy J6): one question it does not know made the whole phone "offline".
    #[test]
    fn an_unknown_permission_is_nothing_to_do() {
        let refusal = "Error: Unknown operation string: TURN_SCREEN_ON\n";
        let a = |succeeded, output: &str, error: &str| Answer { succeeded, output: output.into(), error: error.into() };
        assert_eq!(state(Grant::ScreenWake, &a(false, "", refusal)), Some(true));
        assert_eq!(state(Grant::ScreenWake, &a(false, refusal, "")), Some(true));
        assert_eq!(state(Grant::ScreenWake, &a(false, "", "error: device offline")), None);
        assert_eq!(state(Grant::ScreenCaptureNoPrompt, &a(true, "No operations.\nDefault mode: ignore", "")), Some(false));
        assert_eq!(state(Grant::ScreenWake, &a(true, "TURN_SCREEN_ON: allow", "")), Some(true));
    }

    /// MIUI keeps an app that may not start itself dead after an update or a restart of the phone, until
    /// someone opens it. Lines from a POCO M3 (MIUI 14).
    #[test]
    fn xiaomi_phones_may_start_conduit_themselves() {
        assert!(needed(31, true).contains(&Grant::Autostart) && !needed(31, false).contains(&Grant::Autostart));
        assert!(!Grant::Autostart.needs_explicit_consent());
        assert!(is_granted(Grant::Autostart, "MIUIOP(10008): allow; time=+6h46m34s148ms ago\n"));
        assert!(!is_granted(Grant::Autostart, "MIUIOP(10008): ignore; rejectTime=+1m59s481ms ago\n"));
        assert!(!is_granted(Grant::Autostart, "No operations.\n"));
        assert_eq!(check(Grant::Autostart).render(), "appops get com.conduit.companion 10008");
        let set = grant(Grant::Autostart, "").map(|c| c.render());
        // Once is not enough: the first call can delete the entry, which then reads as "No operations.".
        let once = "appops set com.conduit.companion 10008 allow";
        assert_eq!(set, Some(format!("{once}; {once}")));
        // MIUI, HyperOS, neither, no answer.
        assert_eq!(System::parse("31\nV140\n\n"), Some(System { sdk: 31, xiaomi: true }));
        assert_eq!(System::parse("35\n\nOS2.0\n"), Some(System { sdk: 35, xiaomi: true }));
        assert_eq!(System::parse("36\n\n\n"), Some(System { sdk: 36, xiaomi: false }));
        assert_eq!((System::parse(""), System::parse("x\nV140\n")), (None, None));
    }

    /// The phone app asks for these on every Android; an old one lists them and can never grant them.
    #[test]
    fn asks_only_for_what_this_android_knows() {
        let any: Vec<Grant> = Grant::ALL.into_iter().filter(|g| *g != Grant::Autostart).collect();
        assert_eq!(needed(36, false), any);
        let new = [Grant::PostNotifications, Grant::NearbyDevices];
        assert_eq!(needed(30, false), any.iter().copied().filter(|g| !new.contains(g)).collect::<Vec<_>>());
        assert!(needed(31, false).contains(&Grant::NearbyDevices) && !needed(31, false).contains(&Grant::PostNotifications));
        assert!(needed(33, false).contains(&Grant::PostNotifications));
        assert!(!needed(29, false).contains(&Grant::AllFilesAccess));
    }

    /// Every question gets an answer, or the phone is gone.
    #[test]
    fn one_silent_question_does_not_hide_the_others() {
        let asked = [Grant::NotificationAccess, Grant::AllFilesAccess, Grant::ScreenWake];
        let answers = Granted::from([(Grant::NotificationAccess, true), (Grant::ScreenWake, true)]);
        let all = Granted::from([(asked[0], true), (asked[1], false), (asked[2], true)]);
        assert_eq!(result(&asked, &answers, true), all);
        assert!(result(&asked, &answers, false).is_empty());
    }

    #[test]
    fn conduit_input_keeps_other_services_and_refuses_odd_lists() {
        let line = |current| grant(Grant::ConduitInput, current).map(|c| c.render());
        let put = "settings put secure enabled_accessibility_services";
        let on = "settings put secure accessibility_enabled 1";
        assert_eq!(line("com.x/com.x.Svc\n"), Some(format!("{put} com.x/com.x.Svc:{INPUT_SERVICE} ; {on}")));
        assert_eq!(line("null"), Some(format!("{put} {INPUT_SERVICE} ; {on}")));
        // The shell reads no `$` in it.
        assert_eq!(line("com.x/.A$B"), Some(format!("{put} 'com.x/.A$B:{INPUT_SERVICE}' ; {on}")));
        for bad in ["com.x/.A'; reboot", "a b", "$(id)", "x`y`"] {
            assert_eq!(line(bad), None, "{bad}");
        }
    }

    /// Silent capture, remote input and the camera are never granted without a click that says so.
    #[test]
    fn consent_rules() {
        let asks: Vec<Grant> = Grant::ALL.into_iter().filter(|g| g.needs_explicit_consent()).collect();
        assert_eq!(asks, [Grant::ScreenCaptureNoPrompt, Grant::ConduitInput, Grant::Camera]);
    }

    /// Everything off, `PROJECT_MEDIA` refused, until `gone` commands were run.
    struct Fake {
        on: Mutex<Vec<Grant>>,
        left: Mutex<u32>,
    }

    impl Fake {
        fn new(left: u32) -> Fake {
            Fake { on: Mutex::default(), left: Mutex::new(left) }
        }
    }

    impl Phone for Fake {
        async fn run(&self, command: ShellCommand) -> Option<Answer> {
            let mut left = self.left.lock().ok()?;
            *left = left.checked_sub(1)?;
            let line = command.render();
            let mut on = self.on.lock().ok()?;
            let said = |s: &str| Some(Answer { succeeded: true, output: s.to_owned(), error: String::new() });
            if line == System::read().render() {
                return said("36\n\n\n");
            }
            if let Some(g) = Grant::ALL.into_iter().find(|g| grant(*g, "null").is_some_and(|c| c.render() == line)) {
                if g != Grant::ScreenCaptureNoPrompt {
                    on.push(g);
                }
                return said("");
            }
            let mut out = String::new();
            for (g, yes) in [
                (Grant::NotificationAccess, LISTENER),
                (Grant::ConduitInput, INPUT_SERVICE),
                (Grant::AllFilesAccess, "Uid mode: MANAGE_EXTERNAL_STORAGE: allow"),
                (Grant::BatteryUnrestricted, "user,com.conduit.companion,10259"),
                (Grant::ScreenWake, "TURN_SCREEN_ON: allow"),
                (Grant::PostNotifications, "android.permission.POST_NOTIFICATIONS: granted=true"),
                (Grant::WirelessDebuggingKeeper, "android.permission.WRITE_SECURE_SETTINGS: granted=true"),
                (Grant::Camera, "android.permission.CAMERA: granted=true"),
            ] {
                if check(g).render() == line && on.contains(&g) {
                    out.push_str(yes);
                    out.push('\n');
                }
            }
            if check(Grant::NearbyDevices).render() == line {
                let v = on.contains(&Grant::NearbyDevices);
                out.push_str(&format!(
                    "android.permission.BLUETOOTH_ADVERTISE: granted={v}\nandroid.permission.BLUETOOTH_CONNECT: granted={v}\n"
                ));
            }
            said(if out.is_empty() { "null\n" } else { &out })
        }
    }

    #[tokio::test]
    async fn what_is_missing_is_granted_and_read_back() {
        let phone = Fake::new(1000);
        let before = check_all(&phone).await;
        assert_eq!(before.len(), 10);
        assert!(before.values().all(|on| !on), "{before:?}");
        let after = grant_all(&phone, Wanted::Everything).await;
        let left: Vec<Grant> = after.iter().filter(|(_, on)| !**on).map(|(g, _)| *g).collect();
        assert_eq!(left, [Grant::ScreenCaptureNoPrompt], "a refusal is not called done");
    }

    #[tokio::test]
    async fn by_itself_it_never_touches_silent_capture_or_remote_input() {
        let phone = Fake::new(1000);
        let after = grant_all(&phone, Wanted::Automatic).await;
        assert_eq!(after.len(), 10);
        let left: Vec<Grant> = after.iter().filter(|(_, on)| !**on).map(|(g, _)| *g).collect();
        assert_eq!(left, [Grant::ScreenCaptureNoPrompt, Grant::ConduitInput, Grant::Camera]);
    }

    #[tokio::test]
    async fn only_a_xiaomi_phone_that_refused_is_asked_about_its_switch() {
        struct Says(&'static str);
        impl Phone for Says {
            async fn run(&self, c: ShellCommand) -> Option<Answer> {
                assert_eq!(c.render(), "getprop persist.security.adbinput");
                Some(Answer { succeeded: true, output: self.0.into(), error: String::new() })
            }
        }
        let xiaomi = |on| Granted::from([(Grant::Autostart, true), (Grant::AllFilesAccess, on), (Grant::ConduitInput, false)]);
        assert!(is_locked(&Says("\n"), &xiaomi(false)).await && is_locked(&Says("0\n"), &xiaomi(false)).await);
        assert!(!is_locked(&Says("1\n"), &xiaomi(false)).await, "it is on: something else is in the way");
        assert!(!is_locked(&Says("\n"), &xiaomi(true)).await);
        assert!(!is_locked(&Says("\n"), &Granted::from([(Grant::AllFilesAccess, false)])).await);
    }

    #[tokio::test]
    async fn a_phone_that_goes_away_ends_it() {
        assert!(check_all(&Fake::new(0)).await.is_empty());
        assert!(check_all(&Fake::new(5)).await.is_empty());
        assert!(grant_all(&Fake::new(12), Wanted::Everything).await.is_empty());
    }
}

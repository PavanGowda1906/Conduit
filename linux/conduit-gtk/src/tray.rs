//! StatusNotifierItem tray icon (the macOS menu-bar item), via `ksni`.
//!
//! Only started when a tray host owns `org.kde.StatusNotifierWatcher` (KDE, waybar's tray,
//! GNOME with AppIndicator); without one the app is a normal window that quits on close. The tray
//! runs on the hub's tokio runtime; its menu callbacks only send a [`TrayCommand`] into an
//! `async_channel` that the GLib main loop drains, so no GTK call ever happens off the main thread.
//! Status updates go the other way through a second channel.

use crate::features::choices::Choice;
use crate::scrcpy_ui::wireless::StatusInputs;
use async_channel::{Receiver, Sender};
use conduit_platform::settings::TransportModeSetting;
use ksni::TrayMethods;

/// What a tray menu entry asks the app to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCommand {
    Open,
    /// The window with Home, where what runs on the phone has its buttons.
    Home,
    Connect,
    Disconnect,
    /// Connection Mode: which links the tunnel may use.
    Mode(TransportModeSetting),
    /// Files, a link or a text, in the window's sheet.
    Send,
    Settings,
    PairCode,
    /// Asks first.
    Unpair,
    Mount,
    Mirror,
    ContinueHere,
    PcMode,
    Camera,
    /// Screen over Wi-Fi on or off, whichever the row says.
    Wireless,
    Toggle(Choice),
    Ring,
    StartRecording,
    StopRecording,
    StopScreenRecording,
    AnswerCall,
    EndCall,
    StopCallRecording,
    /// The phone controls this computer, or sees its screen: end that.
    StopRemoteControl,
    /// Switch to the phone with this [`phone_key`].
    Switch(u64),
    /// Pair another phone.
    AddPhone,
    Quit,
}

/// Identifies a phone in a menu that may be a moment older than the list of phones.
pub fn phone_key(peer_id: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    peer_id.hash(&mut h);
    h.finish()
}

/// A phone call as the tray shows it (only with call alerts on; see `features::calls`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrayCall {
    #[default]
    None,
    Ringing {
        incoming: bool,
        can_control: bool,
    },
    Ongoing {
        can_control: bool,
    },
}

/// Mirror, PC Mode or the camera: it runs, or it could.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TrayStream {
    pub on: bool,
    pub usable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrayMount {
    #[default]
    Unmounted,
    Mounting,
    Mounted,
    Unmounting,
}

/// The facts the menu shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TrayStatus {
    pub paired: bool,
    pub connected: bool,
    /// The client exists and is (re)connecting or active.
    pub client_running: bool,
    /// `Pixel · Cable · 82%`, `Reconnecting…`, `Not paired`.
    pub line: String,
    pub phone: String,
    /// Optional active camera recording line (e.g. `"Stop recording · 01:23 · 12.4 MB"`).
    pub recording_line: Option<String>,
    /// The phone's screen is being recorded.
    pub screen_recording: bool,
    /// The phone is ringing ("Ring phone"): the Ring entry reads "Stop ringing".
    pub ringing: bool,
    pub call: TrayCall,
    /// The call is being recorded.
    pub records_call: bool,
    /// Who is on the phone, if its own alert says so and it may be shown.
    pub caller: Option<String>,
    /// What runs on the phone, a line each.
    pub running: Vec<String>,
    /// The phone controls this computer, or sees its screen.
    pub controlled: bool,
    /// The other paired phones: peer id, and the label with its state (`Work · Nearby`).
    pub others: Vec<(String, String)>,
    /// The phone said its Wireless Mode is off: unplugging USB cannot move to Wi-Fi.
    pub wireless_off: bool,
    pub mode: TransportModeSetting,
    /// A phone is being paired or unpaired.
    pub pairing: bool,
    pub mount: TrayMount,
    pub mirror: TrayStream,
    /// The app that is open on the phone can move here.
    pub can_continue: bool,
    pub pc_mode: TrayStream,
    pub camera: TrayStream,
    /// The row of Screen over Wi-Fi and whether it can be used now ([`wireless_row`]).
    pub wireless: (String, bool),
    /// The choices that are on.
    pub choices: Vec<Choice>,
}

/// What a click does with Screen over Wi-Fi. Turning it off leaves port 5555 open: it is shared with Shizuku.
pub fn wireless_row(w: &StatusInputs) -> (String, bool) {
    if let Some(op) = w.busy {
        return (op.label().to_owned(), false);
    }
    let (label, can) = if w.is_armed() {
        ("Pause Screen over Wi-Fi", w.can_disarm())
    } else if w.port_may_be_open() {
        ("Close the phone's debugging port", w.can_disarm())
    } else {
        ("Turn on Screen over Wi-Fi", w.can_arm())
    };
    (label.to_owned(), can)
}

/// `Stop recording · 01:23 · 12.4 MB`.
pub fn recording_line(elapsed_s: f64, bytes: u64) -> String {
    let secs = if elapsed_s.is_finite() && elapsed_s > 0.0 { elapsed_s as u64 } else { 0 };
    let elapsed = if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, (secs / 60) % 60, secs % 60)
    } else {
        format!("{:02}:{:02}", secs / 60, secs % 60)
    };
    // Bytes as f64 for display only (exact well beyond any recording size).
    let mb = bytes as f64 / 1_000_000.0;
    let size = if mb < 1000.0 { format!("{mb:.1} MB") } else { format!("{:.2} GB", mb / 1000.0) };
    format!("Stop recording · {elapsed} · {size}")
}

/// One menu row: label, command and whether it is enabled (unit-tested).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuRow {
    pub label: String,
    pub command: Option<TrayCommand>,
    pub enabled: bool,
    pub mark: Mark,
    /// In the menu "Options".
    pub inside: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mark {
    #[default]
    None,
    /// An on/off choice with its check mark.
    Check(bool),
    /// One of the links to connect over, in a menu of their own.
    Mode(bool),
}

/// The links to connect over.
const MODES: [(TransportModeSetting, &str); 3] =
    [(TransportModeSetting::Auto, "Auto"), (TransportModeSetting::UsbOnly, "Cable"), (TransportModeSetting::WifiOnly, "Wi-Fi")];

/// The menu for `s`, in the Mac's order: a status line, what runs and can be stopped, the call (Answer /
/// Decline / End) when there is one, Open; what the phone does here; Options; Settings and Quit.
pub fn menu_rows(s: &TrayStatus) -> Vec<MenuRow> {
    let row = |label: &str, command: Option<TrayCommand>, enabled: bool| MenuRow {
        label: label.to_owned(),
        command,
        enabled,
        mark: Mark::None,
        inside: false,
    };
    let stream = |on: &str, off: &str, command: TrayCommand, t: TrayStream| {
        row(if t.on { on } else { off }, Some(command), t.on || t.usable)
    };
    let mut rows = vec![row(&s.line, None, false)];
    if s.connected && s.wireless_off {
        rows.push(row("Wi-Fi is off in Conduit on the phone: cable only", None, false));
    }
    if s.controlled {
        rows.push(row(&format!("Controlled by {}", s.phone), None, false));
        rows.push(row("Stop remote control", Some(TrayCommand::StopRemoteControl), true));
    }
    if s.screen_recording {
        rows.push(row("Stop recording the screen", Some(TrayCommand::StopScreenRecording), true));
    }
    if let Some(rec) = &s.recording_line {
        rows.push(row(rec, Some(TrayCommand::StopRecording), true));
    }
    let who = s.caller.as_ref().map(|c| format!(" · {c}")).unwrap_or_default();
    match s.call {
        TrayCall::None => {}
        TrayCall::Ringing { incoming, can_control } => {
            let calling = if who.is_empty() { "Calling…".to_owned() } else { format!("Calling{who}") };
            rows.push(row(&if incoming { format!("Incoming call{who}") } else { calling }, None, false));
            if incoming && can_control {
                rows.push(row("Answer", Some(TrayCommand::AnswerCall), true));
            }
            if can_control {
                rows.push(row(if incoming { "Decline" } else { "End call" }, Some(TrayCommand::EndCall), true));
            }
        }
        TrayCall::Ongoing { can_control } => {
            rows.push(row(&format!("On a call{who}"), None, false));
            if s.records_call {
                rows.push(row("Stop call recording", Some(TrayCommand::StopCallRecording), true));
            }
            if can_control {
                rows.push(row("End call", Some(TrayCommand::EndCall), true));
            }
        }
    }
    if s.connected {
        rows.extend(s.running.iter().map(|line| row(line, Some(TrayCommand::Home), true)));
    }
    rows.extend([
        row("Open Conduit", Some(TrayCommand::Open), true),
        stream("Close phone screen", "Phone screen", TrayCommand::Mirror, s.mirror),
        row(conduit_scrcpy::continue_here::TITLE, Some(TrayCommand::ContinueHere), s.can_continue),
        stream("Close PC Mode", "PC Mode", TrayCommand::PcMode, s.pc_mode),
        stream("Close phone camera", "Phone camera", TrayCommand::Camera, s.camera),
        row("Send to phone…", Some(TrayCommand::Send), s.connected),
        row(if s.ringing { "Stop ringing" } else { "Ring phone" }, Some(TrayCommand::Ring), s.connected),
    ]);
    rows.extend(options(s, row).into_iter().map(|r| MenuRow { inside: true, ..r }));
    rows.push(row("Settings…", Some(TrayCommand::Settings), true));
    rows.push(row("Quit Conduit", Some(TrayCommand::Quit), true));
    rows
}

/// The link and the phones, what is needed less often, the choices.
fn options(s: &TrayStatus, row: impl Fn(&str, Option<TrayCommand>, bool) -> MenuRow) -> Vec<MenuRow> {
    let mut rows = vec![if s.client_running && s.paired {
        row("Disconnect", Some(TrayCommand::Disconnect), true)
    } else {
        row("Connect", Some(TrayCommand::Connect), s.paired)
    }];
    rows.extend(MODES.map(|(mode, label)| MenuRow {
        mark: Mark::Mode(mode == s.mode),
        ..row(label, Some(TrayCommand::Mode(mode)), true)
    }));
    for (peer, label) in &s.others {
        rows.push(row(&format!("Switch to {label}"), Some(TrayCommand::Switch(phone_key(peer))), true));
    }
    let (mount, mount_ready) = match s.mount {
        TrayMount::Unmounted => ("Show in Files", s.connected),
        TrayMount::Mounting => ("Opening…", false),
        TrayMount::Mounted => ("Hide from Files", true),
        TrayMount::Unmounting => ("Hiding…", false),
    };
    rows.extend([
        row("Pair a phone…", Some(TrayCommand::AddPhone), true),
        row(if s.pairing { "Pairing…" } else { "Pair with a code…" }, Some(TrayCommand::PairCode), !s.pairing),
        row("Unpair…", Some(TrayCommand::Unpair), s.paired && !s.pairing),
        row(mount, Some(TrayCommand::Mount), mount_ready),
        row("Record the phone camera", Some(TrayCommand::StartRecording), s.connected && s.recording_line.is_none()),
        row(&s.wireless.0, Some(TrayCommand::Wireless), s.wireless.1),
    ]);
    rows.extend(Choice::ALL.map(|c| MenuRow {
        mark: Mark::Check(s.choices.contains(&c)),
        ..row(c.title(), Some(TrayCommand::Toggle(c)), true)
    }));
    rows
}

/// The symbolic icon for a menu row (matches the window's section icons).
pub fn row_icon(command: Option<TrayCommand>, connected: bool) -> &'static str {
    use crate::ui::Section;
    match command {
        None if connected => "phone-symbolic",
        None => "phone-disabled-symbolic",
        Some(TrayCommand::Open) => Section::Home.icon(),
        Some(TrayCommand::Home) => "document-open-recent-symbolic",
        Some(TrayCommand::Connect) => "network-transmit-receive-symbolic",
        Some(TrayCommand::Disconnect) => "network-offline-symbolic",
        // Drawn as a choice or a check mark, without an icon.
        Some(TrayCommand::Mode(_) | TrayCommand::Toggle(_)) => "emblem-system-symbolic",
        Some(TrayCommand::PairCode) => "dialog-password-symbolic",
        Some(TrayCommand::Unpair) => "user-trash-symbolic",
        Some(TrayCommand::Mount) => "folder-remote-symbolic",
        Some(TrayCommand::Mirror) => Section::Mirror.icon(),
        Some(TrayCommand::ContinueHere) => "go-next-symbolic",
        Some(TrayCommand::PcMode) => "video-display-symbolic",
        Some(TrayCommand::Camera) => "camera-web-symbolic",
        Some(TrayCommand::Wireless) => "network-wireless-symbolic",
        Some(TrayCommand::Ring) => "audio-volume-high-symbolic",
        Some(TrayCommand::StartRecording | TrayCommand::StopRecording | TrayCommand::StopScreenRecording) => {
            "media-record-symbolic"
        }
        Some(TrayCommand::AnswerCall) => "call-start-symbolic",
        Some(TrayCommand::EndCall) => "call-stop-symbolic",
        Some(TrayCommand::StopCallRecording) => "media-playback-stop-symbolic",
        Some(TrayCommand::StopRemoteControl) => "process-stop-symbolic",
        Some(TrayCommand::Switch(_)) => "phone-symbolic",
        Some(TrayCommand::AddPhone) => "list-add-symbolic",
        Some(TrayCommand::Send) => "document-send-symbolic",
        Some(TrayCommand::Settings) => "preferences-system-symbolic",
        Some(TrayCommand::Quit) => "application-exit-symbolic",
    }
}

/// A line goes above this row: what the phone does here, Settings and Quit; inside Options the rest and the choices.
fn starts_a_part(c: Option<TrayCommand>) -> bool {
    matches!(c, Some(TrayCommand::Open | TrayCommand::Mirror | TrayCommand::Mount | TrayCommand::Settings))
        || c == Choice::ALL.first().map(|c| TrayCommand::Toggle(*c))
}

struct ConduitTray {
    status: TrayStatus,
    tx: Sender<TrayCommand>,
}

impl ksni::Tray for ConduitTray {
    fn id(&self) -> String {
        "io.conduit.Conduit".into()
    }

    fn title(&self) -> String {
        "Conduit".into()
    }

    fn icon_name(&self) -> String {
        if self.status.connected {
            "phone-symbolic".into()
        } else {
            "phone-disabled-symbolic".into()
        }
    }

    /// Seen without opening the menu: somebody else controls this computer.
    fn status(&self) -> ksni::Status {
        if self.status.controlled {
            ksni::Status::NeedsAttention
        } else {
            ksni::Status::Active
        }
    }

    fn attention_icon_name(&self) -> String {
        "video-display-symbolic".into()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: if self.status.paired && !self.status.phone.is_empty() {
                format!("Conduit · {}", self.status.phone)
            } else {
                "Conduit".into()
            },
            description: if self.status.controlled {
                format!("Controlled by {}", self.status.phone)
            } else {
                self.status.line.clone()
            },
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.tx.try_send(TrayCommand::Open);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        let send = |t: &mut Self, c: Option<TrayCommand>| {
            if let Some(c) = c {
                let _ = t.tx.try_send(c);
            }
        };
        let rows = menu_rows(&self.status);
        let modes: Vec<MenuRow> = rows.iter().filter(|r| matches!(r.mark, Mark::Mode(_))).cloned().collect();
        let (mut all, mut options): (Vec<ksni::MenuItem<Self>>, Vec<ksni::MenuItem<Self>>) = Default::default();
        for r in rows {
            if !r.inside && !options.is_empty() {
                all.push(ksni::MenuItem::Separator);
                let submenu = std::mem::take(&mut options);
                all.push(ksni::menu::SubMenu { label: "Options".to_owned(), submenu, ..Default::default() }.into());
            }
            let items = if r.inside { &mut options } else { &mut all };
            if starts_a_part(r.command) {
                items.push(ksni::MenuItem::Separator);
            }
            let cmd = r.command;
            match r.mark {
                Mark::None => {}
                Mark::Check(checked) => {
                    let activate = Box::new(move |t: &mut Self| send(t, cmd));
                    items.push(ksni::menu::CheckmarkItem { label: r.label, checked, activate, ..Default::default() }.into());
                    continue;
                }
                // The first one brings the whole menu.
                Mark::Mode(_) if modes.first() == Some(&r) => {
                    let commands: Vec<Option<TrayCommand>> = modes.iter().map(|m| m.command).collect();
                    let group = ksni::menu::RadioGroup {
                        selected: modes.iter().position(|m| m.mark == Mark::Mode(true)).unwrap_or(0),
                        select: Box::new(move |t: &mut Self, i| send(t, commands.get(i).copied().flatten())),
                        options: modes
                            .iter()
                            .map(|m| ksni::menu::RadioItem { label: m.label.clone(), ..Default::default() })
                            .collect(),
                    };
                    let label = "Connect over".to_owned();
                    items.push(ksni::menu::SubMenu { label, submenu: vec![group.into()], ..Default::default() }.into());
                    continue;
                }
                Mark::Mode(_) => continue,
            }
            items.push(
                ksni::menu::StandardItem {
                    label: r.label,
                    enabled: r.enabled,
                    icon_name: row_icon(cmd, self.status.connected).into(),
                    activate: Box::new(move |t: &mut Self| send(t, cmd)),
                    ..Default::default()
                }
                .into(),
            );
        }
        all
    }
}

/// A running tray: send status updates, receive commands.
pub struct TrayHandle {
    status_tx: Sender<TrayStatus>,
    pub commands: Receiver<TrayCommand>,
    /// The last status sent, so an unchanged one is not pushed over D-Bus again.
    last: std::cell::RefCell<Option<TrayStatus>>,
}

impl TrayHandle {
    pub fn update(&self, s: TrayStatus) {
        if self.last.borrow().as_ref() == Some(&s) {
            return;
        }
        *self.last.borrow_mut() = Some(s.clone());
        let _ = self.status_tx.try_send(s);
    }
}

/// Starts the tray on `rt`. A registration failure (no watcher after all) is logged and closes the
/// command channel, which the app treats as "no tray".
pub fn spawn(rt: &tokio::runtime::Handle, initial: TrayStatus) -> TrayHandle {
    let (cmd_tx, cmd_rx) = async_channel::unbounded();
    let (status_tx, status_rx) = async_channel::unbounded::<TrayStatus>();
    rt.spawn(async move {
        let tray = ConduitTray { status: initial, tx: cmd_tx };
        let handle = match tray.spawn().await {
            Ok(h) => h,
            Err(e) => {
                log::warn!("tray unavailable: {e}");
                return;
            }
        };
        while let Ok(s) = status_rx.recv().await {
            // Coalesce a burst into the latest status.
            let mut latest = s;
            while let Ok(next) = status_rx.try_recv() {
                latest = next;
            }
            handle
                .update(move |t: &mut ConduitTray| {
                    t.status = latest;
                })
                .await;
        }
        handle.shutdown().await;
    });
    TrayHandle { status_tx, commands: cmd_rx, last: std::cell::RefCell::new(None) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(rows: &[MenuRow], c: TrayCommand) -> Option<MenuRow> {
        rows.iter().find(|r| r.command == Some(c)).cloned()
    }

    fn enabled(rows: &[MenuRow], c: TrayCommand) -> bool {
        find(rows, c).is_some_and(|r| r.enabled)
    }

    #[test]
    fn the_menu_is_in_the_macs_order() {
        let s = TrayStatus { paired: true, wireless: ("Turn on Screen over Wi-Fi".into(), true), ..Default::default() };
        let (inside, outside): (Vec<_>, Vec<_>) = menu_rows(&s).into_iter().skip(1).partition(|r| r.inside);
        let labels = |rows: Vec<MenuRow>| rows.into_iter().map(|r| r.label).collect::<Vec<_>>();
        assert_eq!(
            labels(outside),
            [
                "Open Conduit", "Phone screen", "Continue here", "PC Mode", "Phone camera", "Send to phone…", "Ring phone", "Settings…",
                "Quit Conduit",
            ]
        );
        assert_eq!(
            labels(inside),
            [
                "Connect", "Auto", "Cable", "Wi-Fi", "Pair a phone…", "Pair with a code…", "Unpair…", "Show in Files",
                "Record the phone camera", "Turn on Screen over Wi-Fi", "Shared clipboard", "Photos and screenshots",
                "Copy photos and screenshots by itself", "Floating alerts", "Hide sensitive apps",
            ]
        );
    }

    #[test]
    fn choices_and_the_connection_mode_show_what_is_on() {
        let s = TrayStatus { mode: TransportModeSetting::WifiOnly, choices: vec![Choice::AutoCopy], ..Default::default() };
        let rows = menu_rows(&s);
        let on: Vec<&str> = rows.iter().filter(|r| matches!(r.mark, Mark::Check(true) | Mark::Mode(true))).map(|r| r.label.as_str()).collect();
        assert_eq!(on, ["Wi-Fi", "Copy photos and screenshots by itself"]);
        assert!(enabled(&rows, TrayCommand::Toggle(Choice::HideSensitive)), "also without a phone");
    }

    #[test]
    fn a_controlled_computer_says_so_and_can_stop_it() {
        let s = TrayStatus { paired: true, connected: true, phone: "Pixel".into(), controlled: true, ..Default::default() };
        let rows = menu_rows(&s);
        assert_eq!(rows[1].label, "Controlled by Pixel");
        assert_eq!((rows[2].command, rows[2].enabled), (Some(TrayCommand::StopRemoteControl), true));
        assert_eq!(find(&menu_rows(&TrayStatus { controlled: false, ..s }), TrayCommand::StopRemoteControl), None);
    }

    #[test]
    fn what_runs_can_be_stopped() {
        let idle = TrayStatus { paired: true, connected: true, ..Default::default() };
        let rows = menu_rows(&idle);
        assert!(enabled(&rows, TrayCommand::Mount));
        assert!(!enabled(&rows, TrayCommand::PcMode), "no route for it");
        assert!(!enabled(&rows, TrayCommand::ContinueHere));
        assert!(enabled(&menu_rows(&TrayStatus { can_continue: true, ..idle.clone() }), TrayCommand::ContinueHere));
        let on = TrayStream { on: true, usable: false };
        // The phone went away, and they still run here.
        let s = TrayStatus { mirror: on, pc_mode: on, camera: on, mount: TrayMount::Mounted, connected: false, ..idle.clone() };
        let rows = menu_rows(&s);
        for (c, label) in [
            (TrayCommand::Mirror, "Close phone screen"),
            (TrayCommand::PcMode, "Close PC Mode"),
            (TrayCommand::Camera, "Close phone camera"),
            (TrayCommand::Mount, "Hide from Files"),
        ] {
            assert_eq!(find(&rows, c).map(|r| (r.label, r.enabled)), Some((label.to_owned(), true)));
        }
        for (mount, label) in [(TrayMount::Mounting, "Opening…"), (TrayMount::Unmounting, "Hiding…")] {
            let rows = menu_rows(&TrayStatus { mount, ..idle.clone() });
            assert_eq!(find(&rows, TrayCommand::Mount).map(|r| (r.label, r.enabled)), Some((label.to_owned(), false)));
        }
    }

    #[test]
    fn a_screen_recording_is_seen_and_ended_from_here() {
        let s = TrayStatus { paired: true, controlled: true, screen_recording: true, ..Default::default() };
        let rows = menu_rows(&s);
        // Under the status line and what controls this computer, also while the phone is away.
        assert_eq!((rows[3].label.as_str(), rows[3].command), ("Stop recording the screen", Some(TrayCommand::StopScreenRecording)));
        assert!(rows[3].enabled && rows[4].command == Some(TrayCommand::Open));
        assert!(find(&menu_rows(&TrayStatus::default()), TrayCommand::StopScreenRecording).is_none());
    }

    #[test]
    fn pairing_waits_for_the_one_that_runs() {
        let s = TrayStatus { paired: true, pairing: true, ..Default::default() };
        let rows = menu_rows(&s);
        assert_eq!(find(&rows, TrayCommand::PairCode).map(|r| (r.label, r.enabled)), Some(("Pairing…".to_owned(), false)));
        assert!(!enabled(&rows, TrayCommand::Unpair));
        assert!(enabled(&menu_rows(&TrayStatus { pairing: false, ..s }), TrayCommand::Unpair));
        assert!(!enabled(&menu_rows(&TrayStatus::default()), TrayCommand::Unpair));
    }

    #[test]
    fn the_phone_says_its_wireless_mode_is_off() {
        let s = TrayStatus { connected: true, wireless_off: true, ..Default::default() };
        assert_eq!(menu_rows(&s)[1].label, "Wi-Fi is off in Conduit on the phone: cable only");
        // Known from an earlier connection: nothing to say now.
        assert_eq!(menu_rows(&TrayStatus { connected: false, ..s })[1].command, Some(TrayCommand::Open));
    }

    #[test]
    fn the_screen_over_wifi_says_what_the_click_does() {
        let on = StatusInputs {
            tunnel_active: true,
            supported: true,
            peer_known: true,
            usb_attached: true,
            ..StatusInputs::default()
        };
        assert_eq!(wireless_row(&on), ("Turn on Screen over Wi-Fi".to_owned(), true));
        let air = StatusInputs { usb_attached: false, wifi_adb: true, ..on.clone() };
        assert_eq!(wireless_row(&air), ("Turn on Screen over Wi-Fi".to_owned(), true));
        let none = StatusInputs { usb_attached: false, ..on.clone() };
        assert!(!wireless_row(&none).1);
        let again = StatusInputs { enabled: true, remembered_port: true, ..on.clone() };
        assert_eq!(wireless_row(&again).0, "Turn on Screen over Wi-Fi");
        let armed = StatusInputs { enabled: true, armed_port: Some(5555), ..none.clone() };
        assert_eq!(wireless_row(&armed), ("Pause Screen over Wi-Fi".to_owned(), true), "without the cable too");
        let open = StatusInputs { remembered_port: true, port_is_ours: true, ..on.clone() };
        assert_eq!(wireless_row(&open), ("Close the phone's debugging port".to_owned(), true));
    }

    #[test]
    fn menu_follows_connection() {
        let off = TrayStatus { paired: false, line: "Not paired".into(), ..Default::default() };
        let rows = menu_rows(&off);
        assert_eq!(rows[0].label, "Not paired");
        assert!(!rows[0].enabled && rows[0].command.is_none());
        assert!(find(&rows, TrayCommand::Connect).is_some_and(|r| !r.enabled), "nothing to connect to before pairing");
        assert!(!enabled(&rows, TrayCommand::Mirror) && !enabled(&rows, TrayCommand::Ring));

        let on = TrayStatus { paired: true, connected: true, client_running: true, ..Default::default() };
        let rows = menu_rows(&on);
        assert!(enabled(&rows, TrayCommand::Disconnect));
        assert_eq!(find(&rows, TrayCommand::Ring).map(|r| (r.label, r.enabled)), Some(("Ring phone".to_owned(), true)));
        assert!(find(&rows, TrayCommand::StartRecording).is_some_and(|r| r.enabled));
        assert!(find(&rows, TrayCommand::AddPhone).is_some_and(|r| r.enabled));
        assert_eq!(rows.last().and_then(|r| r.command), Some(TrayCommand::Quit));

        let ringing = TrayStatus { ringing: true, recording_line: Some(recording_line(83.0, 12_400_000)), ..on.clone() };
        let rows = menu_rows(&ringing);
        assert_eq!(find(&rows, TrayCommand::Ring).map(|r| r.label), Some("Stop ringing".to_owned()));
        assert!(!enabled(&rows, TrayCommand::StartRecording), "one at a time");
        assert_eq!(
            find(&rows, TrayCommand::StopRecording).map(|r| r.label),
            Some("Stop recording · 01:23 · 12.4 MB".to_owned())
        );
    }

    #[test]
    fn other_phones_are_one_click_away() {
        let s = TrayStatus {
            paired: true,
            others: vec![("b".into(), "Work · Nearby".into()), ("c".into(), "Tablet · Last seen 2 h ago".into())],
            ..Default::default()
        };
        let rows = menu_rows(&s);
        let i = rows.iter().position(|r| r.label == "Switch to Work · Nearby").expect("the first phone");
        assert!(rows[i].enabled, "also while the active phone is away");
        assert_eq!(rows[i + 1].command, Some(TrayCommand::Switch(phone_key("c"))));
        assert_eq!(rows[i + 2].command, Some(TrayCommand::AddPhone));
    }

    #[test]
    fn calls_show_their_controls() {
        let base = TrayStatus { paired: true, connected: true, client_running: true, ..Default::default() };
        let incoming = TrayStatus { call: TrayCall::Ringing { incoming: true, can_control: true }, ..base.clone() };
        let labels: Vec<String> = menu_rows(&incoming).into_iter().map(|r| r.label).collect();
        assert_eq!(&labels[1..4], ["Incoming call", "Answer", "Decline"]);
        let named = TrayStatus { caller: Some("Ana".into()), ..incoming };
        assert_eq!(menu_rows(&named)[1].label, "Incoming call · Ana");
        let ongoing = TrayStatus { call: TrayCall::Ongoing { can_control: false }, ..base.clone() };
        let rows = menu_rows(&ongoing);
        assert_eq!(rows[1].label, "On a call");
        assert!(rows.iter().all(|r| r.command != Some(TrayCommand::EndCall)), "no End without control");
        assert!(rows.iter().all(|r| r.command != Some(TrayCommand::StopCallRecording)));
        let rows = menu_rows(&TrayStatus { records_call: true, ..ongoing });
        assert!(rows.iter().any(|r| r.enabled && r.command == Some(TrayCommand::StopCallRecording)));
        assert_eq!(menu_rows(&base)[1].command, Some(TrayCommand::Open));
    }

    #[test]
    fn what_runs_on_the_phone_leads_to_home() {
        let s = TrayStatus { paired: true, connected: true, running: vec!["Tea · until 14:32".into(), "big.zip · 34%".into()], ..Default::default() };
        let rows = menu_rows(&s);
        assert_eq!([&rows[1].label, &rows[2].label], ["Tea · until 14:32", "big.zip · 34%"]);
        assert!(rows[1].enabled && rows[1].command == Some(TrayCommand::Home) && rows[3].command == Some(TrayCommand::Open));
        // What was known when the phone went away is not running here.
        assert_eq!(find(&menu_rows(&TrayStatus { connected: false, ..s }), TrayCommand::Home), None);
    }

    #[test]
    fn recording_line_formats_time_and_size() {
        assert_eq!(recording_line(0.0, 0), "Stop recording · 00:00 · 0.0 MB");
        assert_eq!(recording_line(3725.4, 2_340_000_000), "Stop recording · 1:02:05 · 2.34 GB");
        assert_eq!(recording_line(f64::NAN, 0), "Stop recording · 00:00 · 0.0 MB");
    }

    #[test]
    fn every_row_has_a_symbolic_icon() {
        for c in [
            None,
            Some(TrayCommand::Open),
            Some(TrayCommand::Home),
            Some(TrayCommand::Connect),
            Some(TrayCommand::Disconnect),
            Some(TrayCommand::Mode(TransportModeSetting::Auto)),
            Some(TrayCommand::PairCode),
            Some(TrayCommand::Unpair),
            Some(TrayCommand::Mount),
            Some(TrayCommand::Mirror),
            Some(TrayCommand::ContinueHere),
            Some(TrayCommand::PcMode),
            Some(TrayCommand::Camera),
            Some(TrayCommand::Wireless),
            Some(TrayCommand::Toggle(Choice::AutoCopy)),
            Some(TrayCommand::Ring),
            Some(TrayCommand::StartRecording),
            Some(TrayCommand::StopRecording),
            Some(TrayCommand::StopScreenRecording),
            Some(TrayCommand::AnswerCall),
            Some(TrayCommand::EndCall),
            Some(TrayCommand::Switch(1)),
            Some(TrayCommand::Send),
            Some(TrayCommand::Settings),
            Some(TrayCommand::Quit),
        ] {
            assert!(row_icon(c, false).ends_with("-symbolic"));
        }
        assert_eq!(row_icon(None, true), "phone-symbolic");
    }
}

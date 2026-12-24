//! StatusNotifierItem tray icon (the macOS menu-bar item), via `ksni`.
//!
//! Only started when a tray host owns `org.kde.StatusNotifierWatcher` (KDE, waybar's tray,
//! GNOME with AppIndicator); without one the app is a normal window that quits on close. The tray
//! runs on the hub's tokio runtime; its menu callbacks only send a [`TrayCommand`] into an
//! `async_channel` that the GLib main loop drains, so no GTK call ever happens off the main thread.
//! Status updates go the other way through a second channel.

use async_channel::{Receiver, Sender};
use ksni::TrayMethods;

/// What a tray menu entry asks the app to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCommand {
    Open,
    Connect,
    Disconnect,
    Mirror,
    Ring,
    StartRecording,
    StopRecording,
    AnswerCall,
    EndCall,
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

/// The facts the menu shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TrayStatus {
    pub paired: bool,
    pub connected: bool,
    /// The client exists and is (re)connecting or active.
    pub client_running: bool,
    /// `Connected · USB · 3 ms`, `Reconnecting…`, `Not paired`.
    pub line: String,
    pub phone: String,
    /// Optional active camera recording line (e.g. `"Stop Camera Recording · 01:23 · 12.4 MB"`).
    pub recording_line: Option<String>,
    /// The phone is ringing ("Ring phone"): the Ring entry reads "Stop Ringing Phone".
    pub ringing: bool,
    pub call: TrayCall,
    /// The other paired phones: peer id, and the label with its state (`Work · Nearby`).
    pub others: Vec<(String, String)>,
}

/// `Stop Camera Recording · 01:23 · 12.4 MB` (the macOS menu-bar wording).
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
    format!("Stop Camera Recording · {elapsed} · {size}")
}

/// One menu row: label, command and whether it is enabled (unit-tested).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuRow {
    pub label: String,
    pub command: Option<TrayCommand>,
    pub enabled: bool,
}

/// The menu for `s`: a status line, the call (Answer / Decline / End) when there is one, Open,
/// Connect/Disconnect, Mirror, Ring / Stop Ringing, camera recording, the other phones, Quit.
pub fn menu_rows(s: &TrayStatus) -> Vec<MenuRow> {
    let row = |label: &str, command: Option<TrayCommand>, enabled: bool| MenuRow {
        label: label.to_owned(),
        command,
        enabled,
    };
    let toggle = if s.client_running && s.paired {
        row("Disconnect", Some(TrayCommand::Disconnect), true)
    } else {
        row("Connect", Some(TrayCommand::Connect), s.paired)
    };
    let mut rows = vec![row(&s.line, None, false)];
    match s.call {
        TrayCall::None => {}
        TrayCall::Ringing { incoming, can_control } => {
            rows.push(row(if incoming { "Incoming call" } else { "Calling…" }, None, false));
            if incoming && can_control {
                rows.push(row("Answer Call", Some(TrayCommand::AnswerCall), true));
            }
            if can_control {
                rows.push(row(if incoming { "Decline Call" } else { "End Call" }, Some(TrayCommand::EndCall), true));
            }
        }
        TrayCall::Ongoing { can_control } => {
            rows.push(row("On a call", None, false));
            if can_control {
                rows.push(row("End Call", Some(TrayCommand::EndCall), true));
            }
        }
    }
    rows.extend([
        row("Open Conduit", Some(TrayCommand::Open), true),
        toggle,
        row("Mirror Phone", Some(TrayCommand::Mirror), s.connected),
        row(if s.ringing { "Stop Ringing Phone" } else { "Ring Phone" }, Some(TrayCommand::Ring), s.connected),
    ]);
    match &s.recording_line {
        Some(rec) => rows.push(row(rec, Some(TrayCommand::StopRecording), true)),
        None => rows.push(row("Record Phone Camera", Some(TrayCommand::StartRecording), s.connected)),
    }
    for (peer, label) in &s.others {
        rows.push(row(&format!("Switch to {label}"), Some(TrayCommand::Switch(phone_key(peer))), true));
    }
    rows.push(row("Add a Phone…", Some(TrayCommand::AddPhone), true));
    rows.push(row("Quit Conduit", Some(TrayCommand::Quit), true));
    rows
}

/// The symbolic icon for a menu row (matches the window's section icons).
pub fn row_icon(command: Option<TrayCommand>, connected: bool) -> &'static str {
    use crate::ui::Section;
    match command {
        None if connected => "phone-symbolic",
        None => "phone-disabled-symbolic",
        Some(TrayCommand::Open) => Section::Home.icon(),
        Some(TrayCommand::Connect) => "network-transmit-receive-symbolic",
        Some(TrayCommand::Disconnect) => "network-offline-symbolic",
        Some(TrayCommand::Mirror) => Section::Mirror.icon(),
        Some(TrayCommand::Ring) => "audio-volume-high-symbolic",
        Some(TrayCommand::StartRecording) | Some(TrayCommand::StopRecording) => "media-record-symbolic",
        Some(TrayCommand::AnswerCall) => "call-start-symbolic",
        Some(TrayCommand::EndCall) => "call-stop-symbolic",
        Some(TrayCommand::Switch(_)) => "phone-symbolic",
        Some(TrayCommand::AddPhone) => "list-add-symbolic",
        Some(TrayCommand::Quit) => "application-exit-symbolic",
    }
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

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: if self.status.paired && !self.status.phone.is_empty() {
                format!("Conduit · {}", self.status.phone)
            } else {
                "Conduit".into()
            },
            description: self.status.line.clone(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.tx.try_send(TrayCommand::Open);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        let mut items: Vec<ksni::MenuItem<Self>> = Vec::new();
        let mut phones = false;
        for r in menu_rows(&self.status) {
            // Separators before the app entries, before the other phones and before Quit.
            let first_phone = matches!(r.command, Some(TrayCommand::Switch(_) | TrayCommand::AddPhone)) && !std::mem::replace(&mut phones, true);
            if first_phone || matches!(r.command, Some(TrayCommand::Open | TrayCommand::Quit)) {
                items.push(ksni::MenuItem::Separator);
            }
            let cmd = r.command;
            items.push(
                ksni::menu::StandardItem {
                    label: r.label,
                    enabled: r.enabled,
                    icon_name: row_icon(cmd, self.status.connected).into(),
                    activate: Box::new(move |t: &mut Self| {
                        if let Some(c) = cmd {
                            let _ = t.tx.try_send(c);
                        }
                    }),
                    ..Default::default()
                }
                .into(),
            );
        }
        items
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

    #[test]
    fn menu_follows_connection() {
        let off = TrayStatus { paired: false, line: "Not paired".into(), ..Default::default() };
        let rows = menu_rows(&off);
        let find = |rows: &[MenuRow], c: TrayCommand| rows.iter().find(|r| r.command == Some(c)).cloned();
        assert_eq!(rows[0].label, "Not paired");
        assert!(!rows[0].enabled && rows[0].command.is_none());
        assert_eq!(rows[2].command, Some(TrayCommand::Connect));
        assert!(!rows[2].enabled, "nothing to connect to before pairing");
        assert!(!rows[3].enabled && !rows[4].enabled);

        let on = TrayStatus { paired: true, connected: true, client_running: true, ..Default::default() };
        let rows = menu_rows(&on);
        assert_eq!(rows[2].command, Some(TrayCommand::Disconnect));
        assert!(rows[3].enabled && rows[4].enabled);
        assert_eq!(rows[4].label, "Ring Phone");
        assert!(find(&rows, TrayCommand::StartRecording).is_some_and(|r| r.enabled));
        assert!(find(&rows, TrayCommand::AddPhone).is_some_and(|r| r.enabled));
        assert_eq!(rows.last().and_then(|r| r.command), Some(TrayCommand::Quit));

        let ringing = TrayStatus { ringing: true, recording_line: Some(recording_line(83.0, 12_400_000)), ..on.clone() };
        let rows = menu_rows(&ringing);
        assert_eq!(find(&rows, TrayCommand::Ring).map(|r| r.label), Some("Stop Ringing Phone".to_owned()));
        assert!(find(&rows, TrayCommand::StartRecording).is_none());
        assert_eq!(
            find(&rows, TrayCommand::StopRecording).map(|r| r.label),
            Some("Stop Camera Recording · 01:23 · 12.4 MB".to_owned())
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
        let n = rows.len();
        assert_eq!(rows[n - 4].label, "Switch to Work · Nearby");
        assert_eq!(rows[n - 3].command, Some(TrayCommand::Switch(phone_key("c"))));
        assert_eq!(rows[n - 2].command, Some(TrayCommand::AddPhone));
        assert!(rows[n - 4].enabled, "also while the active phone is away");
    }

    #[test]
    fn calls_show_their_controls() {
        let base = TrayStatus { paired: true, connected: true, client_running: true, ..Default::default() };
        let incoming = TrayStatus { call: TrayCall::Ringing { incoming: true, can_control: true }, ..base.clone() };
        let labels: Vec<String> = menu_rows(&incoming).into_iter().map(|r| r.label).collect();
        assert_eq!(&labels[1..4], ["Incoming call", "Answer Call", "Decline Call"]);
        let ongoing = TrayStatus { call: TrayCall::Ongoing { can_control: false }, ..base.clone() };
        let rows = menu_rows(&ongoing);
        assert_eq!(rows[1].label, "On a call");
        assert!(rows.iter().all(|r| r.command != Some(TrayCommand::EndCall)), "no End without control");
        assert_eq!(menu_rows(&base)[1].command, Some(TrayCommand::Open));
    }

    #[test]
    fn recording_line_formats_time_and_size() {
        assert_eq!(recording_line(0.0, 0), "Stop Camera Recording · 00:00 · 0.0 MB");
        assert_eq!(recording_line(3725.4, 2_340_000_000), "Stop Camera Recording · 1:02:05 · 2.34 GB");
        assert_eq!(recording_line(f64::NAN, 0), "Stop Camera Recording · 00:00 · 0.0 MB");
    }

    #[test]
    fn every_row_has_a_symbolic_icon() {
        for c in [
            None,
            Some(TrayCommand::Open),
            Some(TrayCommand::Connect),
            Some(TrayCommand::Disconnect),
            Some(TrayCommand::Mirror),
            Some(TrayCommand::Ring),
            Some(TrayCommand::StartRecording),
            Some(TrayCommand::StopRecording),
            Some(TrayCommand::AnswerCall),
            Some(TrayCommand::EndCall),
            Some(TrayCommand::Switch(1)),
            Some(TrayCommand::Quit),
        ] {
            assert!(row_icon(c, false).ends_with("-symbolic"));
        }
        assert_eq!(row_icon(None, true), "phone-symbolic");
    }
}

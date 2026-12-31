//! "Search Everything" (Ctrl+K): the commands of [`search`] in the window's [`CommandBar`], with what
//! each of them does here and whether it can right now (port of `CommandCenter.swift` and of
//! `ShortcutCoordinator.canPerform`).

mod help;
pub mod search;

use crate::design::widgets::command::{CommandBar, Found, Line};
use crate::features::mount::MountStatus;
use crate::scrcpy_ui;
use crate::shortcuts::{self, ShortcutAction};
use crate::state::PairingActivity;
use crate::ui::{call_sheet, home, pairing, phones, recent_clips, send_sheet, settings, whats_new, Ctx, Section};
use crate::session;
use gtk::prelude::*;
use search::{Act, OtherPhone, SearchCommand, Situation};
use std::rc::Rc;

/// What [`can_perform`] goes by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Able {
    pub mirroring: bool,
    pub camera_running: bool,
    pub pc_mode_active: bool,
    /// Record or Stop Recording does something.
    pub recording: bool,
    /// The phone's screen is being recorded.
    pub screen_recording: bool,
    /// The phone's screen or camera can be shown: the encrypted link or an adb route.
    pub video: bool,
    /// Commands reach the phone over adb (the cable, or armed Wireless scrcpy).
    pub adb: bool,
    pub connected: bool,
    pub mounted: bool,
    /// It is being mounted or removed.
    pub mount_busy: bool,
}

/// Whether `action` does something right now.
pub fn can_perform(action: ShortcutAction, now: &Able) -> bool {
    use ShortcutAction::*;
    match action {
        ToggleMirror => now.mirroring || now.video,
        ToggleCamera => now.camera_running || now.video,
        ToggleCameraRecording => now.recording,
        ToggleScreenRecording => now.screen_recording || now.mirroring || now.video,
        TogglePcMode => now.pc_mode_active || now.adb,
        ToggleMount => !now.mount_busy && (now.mounted || now.connected),
        TakeScreenshot | TogglePhoneScreenOff | ToggleWifi | ToggleMobileData | ToggleBluetooth | ToggleDoNotDisturb
        | CycleRinger | ToggleLocation => now.adb,
        MirrorFullscreen | MirrorStats => now.mirroring || now.camera_running,
        MirrorKeyboardCapture => now.mirroring,
        _ => true,
    }
}

/// The app as it is now. Reads only what is known already; asks neither the phone nor a file.
fn look(ctx: &Ctx) -> (Situation, Able) {
    let mount = crate::features::start(ctx).mount.status();
    let mut now = ctx.state.with(|d| Situation {
        connected: d.is_active(),
        ringing: d.is_ringing(),
        has_paired_phone: d.is_paired(),
        pairing: d.pairing != PairingActivity::Idle,
        other_phones: d
            .other_phones()
            .map(|p| OtherPhone {
                peer_id: p.peer_id.clone(),
                name: p.name.clone(),
                shortcut: d.phones.iter().position(|o| o.peer_id == p.peer_id).and_then(ShortcutAction::phone),
            })
            .collect(),
        ..Situation::default()
    });
    now.mirroring = home::mirror_on();
    now.camera_running = home::camera_on();
    now.mounted = matches!(mount, MountStatus::Mounted(_));
    now.clipboard_sync = ctx.settings.borrow().clipboard_autosync;
    let scrcpy = scrcpy_ui::existing();
    now.pc_mode_active = scrcpy.as_ref().is_some_and(|s| s.pcmode.is_active());
    now.adb_waits = home::adb_waits(ctx);
    now.keeps_apps = !crate::features::start(ctx).app_windows.moves_apps();
    let video = now.has_paired_phone && (now.connected || home::adb_available(ctx));
    now.can_continue_here = now.has_paired_phone && scrcpy.as_ref().is_some_and(|s| s.scrcpy_blocker().is_none());
    let able = Able {
        mirroring: now.mirroring,
        camera_running: now.camera_running,
        pc_mode_active: now.pc_mode_active,
        recording: scrcpy.as_ref().is_some_and(|s| s.camera.is_recording() || (video && s.camera.can_record())),
        screen_recording: crate::mirror::is_recording_screen(),
        video,
        adb: now.has_paired_phone && scrcpy.as_ref().is_some_and(|s| s.blocker().is_none()),
        connected: now.connected,
        mounted: now.mounted,
        mount_busy: matches!(mount, MountStatus::Mounting | MountStatus::Unmounting),
    };
    (now, able)
}

/// Fills `bar`: it lists the commands as they are at the moment it opens.
pub fn install(ctx: &Ctx, bar: &CommandBar) {
    let ctx2 = ctx.clone();
    bar.set_source(move || {
        let (now, able) = look(&ctx2);
        let list = search::commands(&now, |a| can_perform(a, &able), |a| shortcuts::combo(a).map(|c| c.display()));
        let ctx = ctx2.clone();
        Rc::new(move |query: &str| {
            let call = search::call_line(query, &list);
            let mut found = search::results(query, &list);
            let guessed = found.is_empty() && call.is_none();
            if guessed {
                found = search::closest(query, &list);
            }
            Found { lines: found.into_iter().chain(&call).map(|c| line(&ctx, c, &now)).collect(), guessed }
        })
    });
    add_scenes(ctx);
}

fn line(ctx: &Ctx, c: &SearchCommand, now: &Situation) -> Line {
    let (ctx, act) = (ctx.clone(), c.act.clone());
    Line {
        symbol: c.icon.to_owned(),
        title: c.title.clone(),
        subtitle: if c.enabled { c.subtitle.clone() } else { search::reason(c, now).to_owned() },
        keys: c.keys.clone(),
        enabled: c.enabled,
        run: Rc::new(move || run(&ctx, &act)),
    }
}

fn run(ctx: &Ctx, act: &Act) {
    match act {
        Act::Shortcut(a) => {
            if let Some(c) = shortcuts::coordinator() {
                c.perform(*a);
            }
        }
        Act::Settings(part) => settings::show_category(ctx, part.id()),
        Act::Phone(peer) => phones::switch(ctx, peer),
        Act::Connect => session::toggle_connection(ctx),
        Act::PairQr => pairing::present_qr(ctx),
        Act::PairCode => pairing::present_code(ctx),
        Act::Ring => session::toggle_ring(ctx),
        Act::SendToPhone => send_sheet::present(ctx),
        Act::ContinueHere => crate::features::start(ctx).app_windows.continue_here(),
        Act::CallNumber => call_sheet::present(ctx, None),
        Act::Call(number) => call_sheet::present(ctx, Some(number.clone())),
        Act::RecentClips => recent_clips::present(ctx, &crate::features::start(ctx).clipboard),
        Act::WhatsNew => whats_new::present(ctx),
        Act::Help => help::present(ctx),
        Act::Quit => ctx.app.activate_action("quit", None),
    }
}

/// The search over Home, for the design pictures: as it opens, and with something typed.
fn add_scenes(ctx: &Ctx) {
    use crate::design::snapshot;
    for (name, query) in [("search", ""), ("search-mirror", "mirror"), ("search-settings", "sett"), ("search-closest", "camra")] {
        let ctx = ctx.clone();
        snapshot::scene(Section::Home, name, move || {
            let Some(w) = ctx.window() else { return };
            let _ = WidgetExt::activate_action(&w, "win.open-commands", None);
            if let Some(e) = gtk::prelude::GtkWindowExt::focus(&w).and_then(|f| f.ancestor(gtk::SearchEntry::static_type())) {
                if let Some(e) = e.downcast_ref::<gtk::SearchEntry>() {
                    e.set_text(query);
                }
            }
        });
    }
    let ctx = ctx.clone();
    snapshot::scene(Section::Home, "after-search", move || {
        if let Some(w) = ctx.window() {
            let _ = WidgetExt::activate_action(&w, "win.close-commands", None);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use ShortcutAction::*;

    #[test]
    fn nothing_that_needs_the_phone_runs_without_it() {
        let none = Able::default();
        for a in [
            ToggleMirror, ToggleCamera, ToggleCameraRecording, ToggleScreenRecording, TogglePcMode, ToggleMount, TakeScreenshot,
            TogglePhoneScreenOff, ToggleWifi, ToggleMobileData, ToggleBluetooth, ToggleDoNotDisturb, CycleRinger, ToggleLocation, MirrorFullscreen,
            MirrorStats, MirrorKeyboardCapture,
        ] {
            assert!(!can_perform(a, &none), "{}", a.id());
        }
        for a in [ShowHome, OpenSettings, RefreshView, ToggleClipboardSync, PhoneSwitcher] {
            assert!(can_perform(a, &none), "{}", a.id());
        }
    }

    #[test]
    fn what_runs_can_always_be_stopped() {
        let on = Able { mirroring: true, camera_running: true, pc_mode_active: true, mounted: true, recording: true, ..Able::default() };
        assert!(can_perform(ToggleScreenRecording, &Able { screen_recording: true, ..Able::default() }));
        for a in [ToggleMirror, ToggleCamera, ToggleCameraRecording, TogglePcMode, ToggleMount] {
            assert!(can_perform(a, &on), "{}", a.id());
        }
        assert!(!can_perform(ToggleMount, &Able { mount_busy: true, connected: true, ..on }));
    }

    #[test]
    fn the_link_alone_shows_the_phone_but_runs_no_adb_command() {
        let link = Able { video: true, connected: true, ..Able::default() };
        assert!(can_perform(ToggleMirror, &link) && can_perform(ToggleCamera, &link) && can_perform(ToggleMount, &link));
        assert!(!can_perform(TogglePcMode, &link) && !can_perform(TakeScreenshot, &link));
        let adb = Able { adb: true, video: true, ..Able::default() };
        assert!(can_perform(TogglePcMode, &adb) && can_perform(ToggleWifi, &adb) && !can_perform(ToggleMount, &adb));
    }
}

//! What every catalogued shortcut does: the action -> feature table and its wiring (port of the
//! handler half of `ShortcutCoordinator.swift`).
//!
//! [`route`] is the table, pure and exhaustive: each action is a coordinator built-in
//! (navigation, Open Settings, Show / Hide Window) or a feature handler registered here.
//! [`install`] registers a handler for every [`Route::Feature`] action and keeps the
//! coordinator's active global scope in step with the Mirror and PC Mode sessions.
//!
//! Phone commands go through the scrcpy controller's [`PhoneQuickActions`] and PC Mode's public
//! API, so every one targets the paired phone only (USB serial, else the verified bridge serial)
//! with the vetted shell builders. Screenshots go to the clipboard in memory only; their bytes
//! are never logged and are wiped when they are not used.

use std::rc::Rc;
use std::sync::Arc;

use conduit_adb::Serial;
use conduit_scrcpy::quick::{PhoneQuickActions, QuickMessage};
use conduit_scrcpy::shell::NavigationKey;
use conduit_scrcpy::system::SystemToggle;
use conduit_scrcpy::tasks::PhoneTask;
use conduit_scrcpy::tile::{TileLayout, TileSnap};
use conduit_scrcpy::SessionKey;
use gtk::prelude::*;

use super::catalog::{ShortcutAction, ShortcutScope};
use super::coordinator::ShortcutCoordinator;
use super::cycle;
use crate::features::mount::MountStatus;
use crate::mirror::{Control, StageMode};
use crate::pcmode::Panel;
use crate::scrcpy_ui::{self, tasks::error_text, Scrcpy};
use crate::ui::{Ctx, SurfaceCommand};

/// Who performs an action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// The coordinator itself (`coordinator::is_builtin`).
    BuiltIn,
    /// A handler registered by [`install`].
    Feature,
}

/// The action -> handler table.
pub fn route(action: ShortcutAction) -> Route {
    use ShortcutAction::*;
    match action {
        ShowHome | ShowFiles | ShowApps | ShowAlerts | ShowMirror | ShowActivity | ShowSettings | OpenSettings | ToggleWindow => {
            Route::BuiltIn
        }
        FocusSearch | OpenCommands | RefreshView => Route::Feature,
        ToggleMirror | ToggleCamera | ToggleCameraRecording | ToggleScreenRecording | TogglePcMode | ToggleClipboardSync
        | ToggleMount | TakeScreenshot | TogglePhoneScreenOff | ToggleWifi | ToggleMobileData | ToggleBluetooth
        | ToggleDoNotDisturb | CycleRinger | ToggleLocation => Route::Feature,
        // Run by whoever connected the surface (`Ctx::connect_surface`), else an honest message.
        MirrorFullscreen | MirrorStats | MirrorKeyboardCapture | PhoneSwitcher | Phone1 | Phone2 | Phone3
        | Phone4 | Phone5 | Phone6 | Phone7 | Phone8 | Phone9 => Route::Feature,
        MirrorBack | MirrorHome | MirrorRecents | MirrorVolumeUp | MirrorVolumeDown | MirrorScreenOff
        | MirrorScreenshot | MirrorRotate | MirrorGameMode | MirrorStop => Route::Feature,
        PcSnapLeft | PcSnapRight | PcMonocle | PcLayout1 | PcLayout2 | PcLayout3 | PcLayout4 | PcLayout5
        | PcFocusNext | PcFocusPrevious | PcCloseWindow | PcToggleAppDrawer | PcMinimizeWindow | PcBack
        | PcHome | PcOverview | PcQuickSettings | PcNotifications | PcScreenshot | PcScreenOff | PcStop
        | PcShortcutList | PcVolumeUp | PcVolumeDown | PcMute | PcBrightnessUp | PcBrightnessDown => Route::Feature,
    }
}

/// The surface command an action runs, for the actions `Ctx::connect_surface` feeds.
pub fn surface_command(action: ShortcutAction) -> Option<SurfaceCommand> {
    Some(match action {
        ShortcutAction::MirrorFullscreen => SurfaceCommand::MirrorFullscreen,
        ShortcutAction::MirrorStats => SurfaceCommand::MirrorStats,
        ShortcutAction::MirrorKeyboardCapture => SurfaceCommand::MirrorKeyboardCapture,
        ShortcutAction::PhoneSwitcher => SurfaceCommand::PhoneSwitcher,
        a => SurfaceCommand::Phone(a.phone_number()?),
    })
}

/// The global scope that is live: PC Mode wins over Mirror (its taskbar is the focused surface).
pub fn scope_for(pc_mode_active: bool, mirror_running: bool) -> Option<ShortcutScope> {
    if pc_mode_active {
        Some(ShortcutScope::PcMode)
    } else if mirror_running {
        Some(ShortcutScope::MirrorMode)
    } else {
        None
    }
}

/// The focused PC Mode window: the visible one on top of the z-order.
pub fn focused_window(windows: &[PhoneTask]) -> Option<&PhoneTask> {
    windows.iter().filter(|w| w.is_visible).min_by_key(|w| w.z_order)
}

/// The window Focus Next / Previous moves to, in creation order (see [`cycle`]).
pub fn cycle_target(windows: &[PhoneTask], forward: bool) -> Option<&PhoneTask> {
    let ids: Vec<u32> = windows.iter().filter(|w| w.is_visible).map(|w| w.task_id).collect();
    let focused = focused_window(windows).map(|w| w.task_id);
    let id = if forward { cycle::next(&ids, focused) } else { cycle::previous(&ids, focused) }?;
    windows.iter().find(|w| w.task_id == id)
}

/// Registers a handler for every [`Route::Feature`] action, creates the scrcpy controller (so
/// `app.mirror-toggle` and the session events exist before the Mirror page is opened), and
/// follows the Mirror / PC Mode sessions with [`ShortcutCoordinator::set_active_scope`].
pub fn install(ctx: &Ctx, coord: &Rc<ShortcutCoordinator>) {
    for action in ShortcutAction::ALL {
        if route(action) == Route::Feature {
            let ctx = ctx.clone();
            coord.on_action(action, move || perform(&ctx, action));
        }
    }

    let scrcpy = scrcpy_ui::get(ctx);
    let weak_coord = Rc::downgrade(coord);
    let weak_scrcpy = Rc::downgrade(&scrcpy);
    let sync = move || {
        if let (Some(c), Some(s)) = (weak_coord.upgrade(), weak_scrcpy.upgrade()) {
            c.set_active_scope(scope_for(s.pcmode.is_active(), s.mirror_running()));
        }
    };
    sync();
    scrcpy.changed.add(sync);
}

/// Runs a [`Route::Feature`] action.
fn perform(ctx: &Ctx, action: ShortcutAction) {
    use ShortcutAction::*;
    if let Some(cmd) = surface_command(action) {
        // A stream in its own window owns full screen there.
        let other = ctx.app.active_window().filter(|w| ctx.window().is_none_or(|m| *w != m));
        if let (SurfaceCommand::MirrorFullscreen, Some(w)) = (cmd, other) {
            w.set_fullscreened(!w.is_fullscreen());
            return;
        }
        ctx.run_surface(cmd);
        return;
    }
    match action {
        FocusSearch => crate::ui::page_keys::focus_search(ctx),
        OpenCommands => open_commands(ctx),
        RefreshView => crate::ui::page_keys::refresh(ctx),
        ToggleMirror => scrcpy_ui::get(ctx).toggle_mirror(),
        ToggleCamera => scrcpy_ui::get(ctx).camera.toggle(),
        ToggleCameraRecording => scrcpy_ui::get(ctx).camera.toggle_recording(),
        ToggleScreenRecording => crate::mirror::toggle_screen_recording(ctx),
        TogglePcMode => toggle_pc_mode(ctx),
        ToggleClipboardSync => toggle_clipboard_sync(ctx),
        ToggleMount => toggle_mount(ctx),
        MirrorScreenshot if mirror_button(ctx, Control::Screenshot) => {}
        TakeScreenshot | MirrorScreenshot => phone_screenshot(ctx),
        TogglePhoneScreenOff | MirrorScreenOff => phone_screen_off(ctx),
        ToggleWifi => system_toggle(ctx, SystemToggle::Wifi),
        ToggleMobileData => system_toggle(ctx, SystemToggle::MobileData),
        ToggleBluetooth => system_toggle(ctx, SystemToggle::Bluetooth),
        ToggleDoNotDisturb => system_toggle(ctx, SystemToggle::DoNotDisturb),
        ToggleLocation => system_toggle(ctx, SystemToggle::Location),
        CycleRinger => cycle_ringer(ctx),
        MirrorBack if mirror_button(ctx, Control::Back) => {}
        MirrorHome if mirror_button(ctx, Control::Home) => {}
        MirrorRecents if mirror_button(ctx, Control::Recents) => {}
        MirrorVolumeUp if mirror_button(ctx, Control::VolumeUp) => {}
        MirrorVolumeDown if mirror_button(ctx, Control::VolumeDown) => {}
        MirrorBack => phone_key(ctx, NavigationKey::Back),
        MirrorHome => phone_key(ctx, NavigationKey::Home),
        MirrorRecents => phone_key(ctx, NavigationKey::AppSwitch),
        MirrorVolumeUp => phone_volume(ctx, true),
        MirrorVolumeDown => phone_volume(ctx, false),
        MirrorRotate => mirror_control(ctx, Control::Rotate),
        MirrorGameMode => mirror_control(ctx, Control::GameMode),
        MirrorStop => {
            let s = scrcpy_ui::get(ctx);
            if s.is_running(&SessionKey::Screen) {
                s.stop(SessionKey::Screen);
            }
            crate::mirror::stop_screen();
        }
        PcSnapLeft => with_focused(ctx, |p, w| p.snap(w, TileSnap::Left)),
        PcSnapRight => with_focused(ctx, |p, w| p.snap(w, TileSnap::Right)),
        PcMonocle => with_focused(ctx, |p, w| {
            if p.is_maximized(w) {
                p.restore_size(w);
            } else {
                p.maximize(w);
            }
        }),
        PcLayout1 | PcLayout2 | PcLayout3 | PcLayout4 | PcLayout5 => {
            let layout = action.pc_layout_index().and_then(|i| TileLayout::ALL.get(i).copied());
            if let (Some(layout), Some(s)) = (layout, pc_running(ctx)) {
                s.pcmode.set_layout(Some(layout));
            }
        }
        PcFocusNext | PcFocusPrevious => {
            if let Some(s) = pc_running(ctx) {
                let windows = s.pcmode.windows();
                if let Some(w) = cycle_target(&windows, action == PcFocusNext) {
                    s.pcmode.focus(w);
                }
            }
        }
        PcCloseWindow => with_focused(ctx, |p, w| p.close(w)),
        PcMinimizeWindow => with_focused(ctx, |p, w| p.minimize(w)),
        // The drawer is a private menu of the taskbar; bringing the taskbar forward is the
        // closest public call (see the module notes).
        PcToggleAppDrawer => {
            if let Some(s) = pc_running(ctx) {
                s.pcmode.open_app_drawer();
            }
        }
        PcBack => {
            if let Some(s) = pc_running(ctx) {
                s.pcmode.back();
            }
        }
        PcHome => {
            if let Some(s) = pc_running(ctx) {
                s.pcmode.show_desktop();
            }
        }
        PcOverview => pc_overview(ctx),
        PcQuickSettings | PcNotifications => {
            if let Some(s) = pc_running(ctx) {
                let panel = if action == PcQuickSettings { Panel::Quick } else { Panel::Notifications };
                s.pcmode.toggle_panel(panel, action.title());
            }
        }
        PcShortcutList | PcVolumeUp | PcVolumeDown | PcMute | PcBrightnessUp | PcBrightnessDown => {
            if let (Some(s), Some(c)) = (pc_running(ctx), crate::pcmode::of_action(action)) {
                s.pcmode.run_in_window(c, action.title());
            }
        }
        PcScreenshot => {
            if let Some(s) = pc_running(ctx) {
                s.pcmode.screenshot();
            }
        }
        PcScreenOff => {
            if let Some(s) = pc_running(ctx) {
                s.pcmode.toggle_screen_off();
            }
        }
        PcStop => {
            if let Some(s) = scrcpy_ui::existing() {
                s.pcmode.stop();
            }
        }
        _ => ctx.toasts.tell(&format!("{} is not available yet", action.title())),
    }
}

// ---- App ---------------------------------------------------------------------------------------

/// Search Everything: opens the window with the search, or closes the search.
fn open_commands(ctx: &Ctx) {
    if ctx.window().is_none() {
        ctx.app.activate();
    }
    let Some(w) = ctx.window() else { return };
    w.present();
    let _ = WidgetExt::activate_action(&w, "win.toggle-commands", None);
}

pub fn toggle_pc_mode(ctx: &Ctx) {
    let s = scrcpy_ui::get(ctx);
    let was_active = s.pcmode.is_active();
    s.pcmode.toggle();
    // A refused start sets the PC Mode card's error; say it here, as that page may be closed.
    if !was_active && !s.pcmode.is_active() {
        if let Some(e) = s.pcmode.last_error() {
            ctx.toasts.tell(&e);
        }
    }
}

/// Same switch as Settings: the saved setting plus the running client.
fn toggle_clipboard_sync(ctx: &Ctx) {
    let on = !ctx.settings.borrow().clipboard_autosync;
    ctx.update_settings(move |s| s.clipboard_autosync = on);
    ctx.hub.set_clipboard_autosync(on);
    ctx.toasts.tell(if on { "Clipboard sync on" } else { "Clipboard sync paused" });
}

pub fn toggle_mount(ctx: &Ctx) {
    let mount = Rc::clone(&crate::features::start(ctx).mount);
    match mount.status() {
        MountStatus::Mounted(_) => {
            mount.unmount_by_user();
            ctx.toasts.tell("Phone files unmounted");
        }
        MountStatus::Unmounted => {
            mount.mount();
            match mount.error() {
                Some(e) if mount.status() == MountStatus::Unmounted => ctx.toasts.tell(&e),
                _ => ctx.toasts.tell("Mounting phone files…"),
            }
        }
        MountStatus::Mounting | MountStatus::Unmounting => {}
    }
}

// ---- Mirror ------------------------------------------------------------------------------------

/// Presses the button in Conduit's own mirror, which may show another display than the phone's own (Flex Display).
/// False: it does not run, so the phone's own screen is meant.
fn mirror_button(ctx: &Ctx, control: Control) -> bool {
    match crate::mirror::press_on_mirror(control) {
        Some(Ok(())) => true,
        Some(Err(why)) => {
            ctx.toasts.tell(&format!("{} is unavailable. {why}", control.title(StageMode::Screen, false)));
            true
        }
        None => false,
    }
}

/// What the button of the same name beside the phone's picture does, or why it can't.
fn mirror_control(ctx: &Ctx, control: Control) {
    if let Err(why) = crate::mirror::press(control) {
        let name = if control == Control::Rotate { "Rotate" } else { "Game Mode" };
        ctx.toasts.tell(&format!("{name} is unavailable. {why}"));
    }
}

// ---- Phone quick actions -----------------------------------------------------------------------

/// The quick-action runner and the paired phone's serial (USB, else the verified bridge), or a
/// toast saying why there is none.
fn quick_target(ctx: &Ctx) -> Option<(Rc<Scrcpy>, Arc<PhoneQuickActions>, Serial)> {
    let s = scrcpy_ui::get(ctx);
    if let Some(why) = s.blocker() {
        ctx.toasts.tell(&why);
        return None;
    }
    let serial = s.stream_target()?;
    let q = s.quick()?;
    Some((s, q, serial))
}

fn show(ctx: &Ctx, r: Result<QuickMessage, String>) {
    match r {
        Ok(m) if m.detail.is_empty() => ctx.toasts.tell(&m.title),
        Ok(m) => ctx.toasts.tell(&format!("{}. {}", m.title, m.detail)),
        Err(e) => ctx.toasts.tell(&e),
    }
}

fn phone_key(ctx: &Ctx, key: NavigationKey) {
    let Some((_, q, serial)) = quick_target(ctx) else { return };
    let c = ctx.clone();
    ctx.hub.spawn(async move { q.send_key(&serial, key, 0).await }, move |r| {
        if let Err(e) = r {
            c.toasts.tell(&format!("{} did not reach the phone: {}", key.title(), error_text(&e)));
        }
    });
}

fn phone_volume(ctx: &Ctx, up: bool) {
    let Some((_, q, serial)) = quick_target(ctx) else { return };
    let c = ctx.clone();
    ctx.hub.spawn(
        async move {
            q.volume(&serial, up).await?;
            q.media_volume(&serial).await
        },
        move |r| match r {
            Ok(Some(v)) => c.toasts.tell(&format!("Media volume {} of {}", v.level, v.max)),
            Ok(None) => {}
            Err(e) => c.toasts.tell(&format!("Volume did not reach the phone: {}", error_text(&e))),
        },
    );
}

fn phone_screen_off(ctx: &Ctx) {
    // The full view switches the panel itself and restores it at its end.
    if !crate::mirror::toggle_screen_off() {
        switch_screen_by_command(ctx);
    }
}

/// The phone's display by its power command: without the full view, or when it went off that way.
pub(crate) fn switch_screen_by_command(ctx: &Ctx) {
    let Some((s, q, serial)) = quick_target(ctx) else { return };
    let mirroring = s.mirror_running();
    let c = ctx.clone();
    ctx.hub.spawn(async move { q.toggle_screen_off(&serial, mirroring).await }, move |r| {
        show(&c, r.map_err(|e| format!("Could not change the phone screen: {}", error_text(&e))));
    });
}

/// The picture arrived, but this computer's clipboard did not take it.
pub const NOT_COPIED: &str = "The screenshot could not be copied";

/// A PNG of the phone's own screen, copied to this computer's clipboard (memory only).
fn phone_screenshot(ctx: &Ctx) {
    let Some((_, q, serial)) = quick_target(ctx) else { return };
    let c = ctx.clone();
    ctx.hub.spawn(async move { q.screenshot(&serial, None).await }, move |r| match r {
        Ok(Some(mut png)) => {
            let Ok(picture) = gtk::gdk::Texture::from_bytes(&gtk::glib::Bytes::from(&png[..])) else {
                png.fill(0);
                c.toasts.tell("The phone did not return a usable image");
                return;
            };
            let (f, bytes) = (crate::features::start(&c), png.len());
            let handoff = Rc::clone(&f.handoff);
            // Through the clipboard sync so its echo guard keeps Auto-Sync from sending it back.
            f.clipboard.copy_image_then("image/png", png, move |there| {
                if there {
                    handoff.record_screen_copy(&picture, bytes);
                }
                c.toasts.tell(if there { "Screenshot copied" } else { NOT_COPIED });
            });
        }
        Ok(None) => {}
        Err(e) => c.toasts.tell(&format!("Could not capture the phone screen: {}", error_text(&e))),
    });
}

/// Flips a Quick Settings toggle. The Wi-Fi rule (never cut the link Conduit or this computer
/// depends on) is applied by `PhoneQuickActions::toggle_system`.
fn system_toggle(ctx: &Ctx, toggle: SystemToggle) {
    let Some((s, q, serial)) = quick_target(ctx) else { return };
    let link = s.pcmode.link_context(&serial);
    let c = ctx.clone();
    ctx.hub.spawn(async move { q.toggle_system(&serial, toggle, link).await }, move |r| {
        show(&c, r.map_err(|e| format!("Could not change {}: {}", toggle.title(), error_text(&e))));
    });
}

fn cycle_ringer(ctx: &Ctx) {
    let Some((_, q, serial)) = quick_target(ctx) else { return };
    let c = ctx.clone();
    ctx.hub.spawn(async move { q.cycle_ringer(&serial).await }, move |r| {
        show(&c, r.map_err(|e| format!("Could not change the ringer: {}", error_text(&e))));
    });
}

// ---- PC Mode -----------------------------------------------------------------------------------

/// The scrcpy controller while PC Mode's display is up (never creates one).
fn pc_running(_ctx: &Ctx) -> Option<Rc<Scrcpy>> {
    scrcpy_ui::existing().filter(|s| s.pcmode.display().is_some())
}

fn with_focused(ctx: &Ctx, f: impl FnOnce(&crate::scrcpy_ui::pcmode::PcMode, &PhoneTask)) {
    let Some(s) = pc_running(ctx) else { return };
    let windows = s.pcmode.windows();
    if let Some(w) = focused_window(&windows) {
        f(&s.pcmode, w);
    }
}

/// Recents on the PC Mode display.
fn pc_overview(ctx: &Ctx) {
    let Some(s) = pc_running(ctx) else { return };
    let (Some(q), Some(serial), Some(d)) = (s.quick(), s.pcmode.session_serial(), s.pcmode.display()) else {
        return;
    };
    let c = ctx.clone();
    ctx.hub.spawn(async move { q.send_key(&serial, NavigationKey::AppSwitch, d.display_id).await }, move |r| {
        if let Err(e) = r {
            c.toasts.tell(&format!("Overview did not reach the phone: {}", error_text(&e)));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcuts::catalog::PC_LAYOUT_LABELS;
    use crate::shortcuts::coordinator;
    use conduit_scrcpy::tasks::PixelRect;

    #[test]
    fn every_action_has_a_route_and_builtins_match_the_coordinator() {
        for a in ShortcutAction::ALL {
            match route(a) {
                Route::BuiltIn => assert!(coordinator::is_builtin(a), "{} is not a coordinator built-in", a.id()),
                Route::Feature => assert!(!coordinator::is_builtin(a), "{} would shadow a built-in", a.id()),
            }
        }
    }

    #[test]
    fn requested_features_are_wired() {
        use ShortcutAction::*;
        for a in [
            FocusSearch, RefreshView, ToggleMirror, MirrorBack, MirrorHome, MirrorRecents, MirrorStop, PcSnapLeft,
            PcSnapRight, PcMonocle, PcLayout1, PcLayout5, PcFocusNext, PcFocusPrevious, PcCloseWindow,
            PcToggleAppDrawer, ToggleCamera, ToggleCameraRecording, ToggleScreenRecording, ToggleMount, ToggleClipboardSync, CycleRinger,
            OpenCommands, MirrorRotate, MirrorGameMode, PcQuickSettings, PcNotifications,
        ] {
            assert_eq!(route(a), Route::Feature, "{}", a.id());
        }
    }

    #[test]
    fn surface_actions_map_to_their_commands() {
        assert_eq!(surface_command(ShortcutAction::Phone7), Some(SurfaceCommand::Phone(7)));
        assert_eq!(surface_command(ShortcutAction::PhoneSwitcher), Some(SurfaceCommand::PhoneSwitcher));
        assert_eq!(surface_command(ShortcutAction::ToggleMirror), None);
        for a in ShortcutAction::in_scope(ShortcutScope::Phones) {
            assert!(surface_command(a).is_some(), "{}", a.id());
        }
    }

    #[test]
    fn layout_shortcuts_match_the_tile_engine() {
        assert_eq!(TileLayout::ALL.len(), PC_LAYOUT_LABELS.len());
        for (i, layout) in TileLayout::ALL.iter().enumerate() {
            assert_eq!(layout.short_label(), PC_LAYOUT_LABELS[i]);
            let a = ShortcutAction::pc_layout(i).expect("layout action");
            assert_eq!(a.pc_layout_index().and_then(|j| TileLayout::ALL.get(j)), Some(layout));
        }
    }

    #[test]
    fn pc_mode_wins_the_global_scope() {
        assert_eq!(scope_for(false, false), None);
        assert_eq!(scope_for(false, true), Some(ShortcutScope::MirrorMode));
        assert_eq!(scope_for(true, false), Some(ShortcutScope::PcMode));
        assert_eq!(scope_for(true, true), Some(ShortcutScope::PcMode));
    }

    fn task(id: u32, z: u32, visible: bool) -> PhoneTask {
        PhoneTask {
            task_id: id,
            root_task_id: id,
            display_id: 7,
            component: "com.example/.Main".into(),
            bounds: PixelRect::new(0, 0, 100, 100).expect("rect"),
            is_visible: visible,
            z_order: z,
            windowing_mode: None,
            root_activity_type: None,
        }
    }

    #[test]
    fn focus_follows_the_z_order_and_cycles_by_task_id() {
        let ws = [task(30, 2, true), task(10, 1, true), task(20, 0, true), task(40, 3, false)];
        assert_eq!(focused_window(&ws).map(|w| w.task_id), Some(20));
        assert_eq!(cycle_target(&ws, true).map(|w| w.task_id), Some(30));
        assert_eq!(cycle_target(&ws, false).map(|w| w.task_id), Some(10));
        // Hidden windows are never focused or cycled to.
        let hidden = [task(1, 0, false)];
        assert!(focused_window(&hidden).is_none());
        assert!(cycle_target(&hidden, true).is_none());
        assert!(cycle_target(&[], false).is_none());
    }
}

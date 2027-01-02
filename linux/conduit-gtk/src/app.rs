//! The `adw::Application` (`io.conduit.Conduit`): single instance, `--hidden` background start,
//! startup wiring, the tray, and quit. Ports `AppDelegate.swift`.
//!
//! Startup order: load settings → build the hub, state, toasts and `Ctx` → drain hub events on
//! the main loop → probe capabilities (tray host, notification daemon, ...) → read the pairing
//! and connect. A second launch activates the running instance and shows its window.
//!
//! Background mode exists only with a tray host: `--hidden` (or "Start in the background")
//! keeps the window closed until the tray is clicked. Without a tray the window always opens
//! and closing it quits, so Conduit never runs invisibly with no way back.
//!
//! `CONDUIT_TRACE_STARTUP` (any value) prints `conduit-trace: first-window ms=<n>` to stderr
//! once, when the main window is first mapped, counted from the start of [`run`].

use crate::client::ClientHub;
use crate::session;
use crate::state::{state_label, AppState, Changes, PairingActivity, StateData};
use crate::toasts::Toasts;
use crate::features::calls::CallView;
use crate::features::choices::{self, Choice};
use crate::features::mount::MountStatus;
use crate::features::running::MOST_SHOWN;
use crate::shortcuts::handlers;
use crate::tray::{self, TrayCall, TrayCommand, TrayHandle, TrayMount, TrayStatus, TrayStream};
use crate::ui::{self, Ctx, Section};
use conduit_platform::caps::Capabilities;
use gtk::{gio, glib, prelude::*};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub const APP_ID: &str = "io.conduit.Conduit";

/// Set to print the startup trace line (see the module docs).
pub const TRACE_STARTUP_ENV: &str = "CONDUIT_TRACE_STARTUP";

/// When [`run`] began: the first thing `main` does after the logger.
static PROCESS_START: OnceLock<Instant> = OnceLock::new();
/// The first-window line was printed.
static FIRST_WINDOW_TRACED: AtomicBool = AtomicBool::new(false);

/// `conduit-trace: first-window ms=<n>`.
fn first_window_line(elapsed: Duration) -> String {
    format!("conduit-trace: first-window ms={}", elapsed.as_millis())
}

/// Prints the first-window line once per process, when tracing is on.
fn trace_first_window() {
    if std::env::var_os(TRACE_STARTUP_ENV).is_none() || FIRST_WINDOW_TRACED.swap(true, Ordering::SeqCst) {
        return;
    }
    let start = PROCESS_START.get_or_init(Instant::now);
    eprintln!("{}", first_window_line(start.elapsed()));
}

/// Per-process app controller, created in `startup`.
struct Controller {
    ctx: Ctx,
    window: RefCell<Option<adw::ApplicationWindow>>,
    tray: RefCell<Option<TrayHandle>>,
    /// Keeps the app alive with no visible window (tray mode, or while capabilities load).
    hold: RefCell<Option<gio::ApplicationHoldGuard>>,
    /// A hidden start is waiting for the capability probe to say whether a tray exists.
    pending_hidden: Cell<bool>,
    caps_known: Cell<bool>,
    /// Running for a phone app only, and whether that one's window was there.
    for_app: Cell<bool>,
    had_app: Cell<bool>,
}

thread_local! {
    static CONTROLLER: RefCell<Option<Rc<Controller>>> = const { RefCell::new(None) };
}

fn controller() -> Option<Rc<Controller>> {
    CONTROLLER.with(|c| c.borrow().clone())
}

/// `--open-app=<package>`, from the entries of [`crate::features::phone_apps`].
const OPEN_APP: &str = "open-app";

pub fn run() -> glib::ExitCode {
    let _ = PROCESS_START.get_or_init(Instant::now);
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();
    app.add_main_option(
        "hidden",
        glib::Char::from(b'h'),
        glib::OptionFlags::NONE,
        glib::OptionArg::None,
        "Start in the background (needs a tray host; otherwise the window opens)",
        None,
    );

    app.add_main_option(
        OPEN_APP,
        glib::Char::from(0),
        glib::OptionFlags::NONE,
        glib::OptionArg::String,
        "Open an app of the phone in its own window, without Conduit's",
        Some("PACKAGE"),
    );

    app.connect_startup(startup);
    app.connect_activate(|app| {
        if let Some(c) = controller() {
            c.present(app);
        }
    });
    app.connect_command_line(|app, cmd| {
        let hidden = cmd.options_dict().contains("hidden");
        if let Some(c) = controller() {
            // A phone app in the app menu: that one is wanted, not Conduit's window.
            if let Some(package) = cmd.options_dict().lookup::<String>(OPEN_APP).ok().flatten() {
                if c.window.borrow().is_none() {
                    c.start_for_app(app);
                }
                crate::features::start(&c.ctx).phone_apps.open(&package);
                return glib::ExitCode::SUCCESS;
            }
            // The first launch may start hidden; any later launch is the user asking for the window.
            let first = c.window.borrow().is_none();
            let start_hidden = first && (hidden || c.ctx.settings.borrow().start_hidden);
            if start_hidden {
                c.start_hidden(app);
            } else {
                c.present(app);
            }
        }
        glib::ExitCode::SUCCESS
    });
    app.connect_shutdown(|_| {
        crate::features::forget_clips();
        crate::features::end_remote_control();
        if let Some(f) = crate::features::existing() {
            f.notifications.tell_cleared_now();
        }
        if let Some(c) = CONTROLLER.with(|c| c.borrow_mut().take()) {
            // What still has to happen on the phone goes through the client (and its ADB bridge).
            if let Some(s) = crate::scrcpy_ui::existing() {
                s.shutdown_now();
            }
            c.ctx.hub.shutdown();
        }
    });
    app.run()
}

/// The POSIX numbers of the signals that ask a program to end.
const HANGUP: i32 = 1;
const INTERRUPT: i32 = 2;
const TERMINATE: i32 = 15;

/// Whether the process was started with `signal` ignored (`nohup`), from `/proc/self/status`.
fn is_ignored(status: &str, signal: i32) -> bool {
    let mask = status.lines().find_map(|l| l.strip_prefix("SigIgn:")).and_then(|m| u64::from_str_radix(m.trim(), 16).ok());
    mask.is_some_and(|m| m & (1 << (signal - 1)) != 0)
}

/// Logging out, `kill` and Ctrl+C in a terminal quit Conduit like its menu does, so PC Mode puts the
/// phone's settings back. A second signal doesn't wait for PC Mode to close its desktop.
pub(crate) fn quit_on_signals(app: &impl IsA<gio::Application>) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let asked = Rc::new(Cell::new(false));
    for signal in [HANGUP, INTERRUPT, TERMINATE].into_iter().filter(|s| !is_ignored(&status, *s)) {
        let (app, asked) = (app.as_ref().downgrade(), Rc::clone(&asked));
        glib::unix_signal_add_local(signal, move || {
            if let Some(app) = app.upgrade() {
                if asked.replace(true) {
                    app.quit();
                } else {
                    log::info!("asked to quit by signal {signal}");
                    app.activate_action("quit", None);
                }
            }
            glib::ControlFlow::Continue
        });
    }
}

fn startup(app: &adw::Application) {
    ui::widgets::install_css();
    let hub = match ClientHub::new() {
        Ok(h) => h,
        Err(e) => {
            log::error!("cannot start the background runtime: {e}");
            app.quit();
            return;
        }
    };
    // A small JSON file read once, before any window exists.
    let settings = Rc::new(RefCell::new(crate::features::open_at_login::load_settings()));
    let state = AppState::new();
    hub.spawn_blocking(ui::settings::refresh_autostart, |()| {});
    let toasts = Toasts::new(app, Rc::clone(&hub), Rc::clone(&settings));
    let ctx = Ctx::new(app, hub, state, settings, toasts);
    crate::features::open_at_login::apply_at_start(&ctx);

    let c = Rc::new(Controller {
        ctx: ctx.clone(),
        window: RefCell::new(None),
        tray: RefCell::new(None),
        hold: RefCell::new(Some(app.hold())),
        pending_hidden: Cell::new(false),
        caps_known: Cell::new(false),
        for_app: Cell::new(false),
        had_app: Cell::new(false),
    });
    CONTROLLER.with(|slot| *slot.borrow_mut() = Some(Rc::clone(&c)));

    // App-level actions.
    let quit = gio::ActionEntry::builder("quit")
        .activate(|_: &adw::Application, _, _| {
            if let Some(c) = controller() {
                let ctx = c.ctx.clone();
                // PC Mode puts the phone back first, while everything still runs.
                crate::scrcpy_ui::leave_pc_mode_then(move || session::shutdown(&ctx));
            }
        })
        .build();
    let connect = gio::ActionEntry::builder("toggle-connection")
        .activate(|_: &adw::Application, _, _| {
            if let Some(c) = controller() {
                session::toggle_connection(&c.ctx);
            }
        })
        .build();
    let ring = gio::ActionEntry::builder("ring")
        .activate(|_: &adw::Application, _, _| {
            if let Some(c) = controller() {
                session::toggle_ring(&c.ctx);
            }
        })
        .build();
    let pair = gio::ActionEntry::builder("pair-qr")
        .activate(|app: &adw::Application, _, _| {
            if let Some(c) = controller() {
                c.present(app);
                ui::pairing::present_qr(&c.ctx);
            }
        })
        .build();
    app.add_action_entries([quit, connect, ring, pair]);
    app.set_accels_for_action("app.quit", &["<Control>q"]);
    quit_on_signals(app);

    // Core events → state, side effects, then feature subscribers, in order on the main loop.
    if let Some(rx) = ctx.hub.take_receiver() {
        let ctx = ctx.clone();
        glib::spawn_future_local(async move {
            while let Ok(ev) = rx.recv().await {
                session::handle_event(&ctx, &ev);
                ctx.hub.dispatch(&ev);
            }
        });
    }

    probe_capabilities(&c);
    session::start(&ctx);
    // Alerts store, clipboard Auto-Sync, handoff and the FUSE mount run without their pages.
    crate::features::start(&ctx);
    // L4: saved theme (style + CSS + phone palette feed) and keyboard shortcuts (in-app
    // accelerators plus the GlobalShortcuts portal when the desktop offers it).
    crate::theme::install(&ctx);
    #[cfg(feature = "demo")]
    crate::mirror::demo::run(&ctx);
    crate::design::install(&ctx);
    crate::ui::mac::motion::install(&ctx);
    // Also creates the scrcpy controller, so `app.mirror-toggle` (Toggle Mirror, the tray's
    // Mirror) works before the Mirror page is opened, and follows the Mirror / PC Mode sessions
    // to switch the global shortcut scope.
    crate::shortcuts::install(&ctx);
}

/// Probes the desktop (D-Bus names, binaries, devices) on the hub runtime, then starts the tray
/// and the notification client when their hosts exist.
fn probe_capabilities(c: &Rc<Controller>) {
    let weak = Rc::downgrade(c);
    let (adb, scrcpy) = {
        let s = c.ctx.settings.borrow();
        let path = |v: &Option<String>| v.as_deref().map(str::trim).filter(|p| !p.is_empty()).map(std::path::PathBuf::from);
        (path(&s.adb_path), path(&s.scrcpy_path))
    };
    let probe = async move { Capabilities::probe_with(adb.as_deref(), scrcpy.as_deref()).await };
    c.ctx.hub.spawn(probe, move |caps: Capabilities| {
        let Some(c) = weak.upgrade() else { return };
        let tray_host = caps.tray_host;
        let daemon = caps.notification_daemon;
        c.ctx.state.update(Changes::CAPS, move |d| {
            d.caps = Some(caps);
            d.settle_keyring();
        });
        if tray_host {
            c.start_tray();
        }
        if daemon {
            let ctx = c.ctx.clone();
            c.ctx.toasts.connect_daemon(move |ok| {
                ctx.state.update(Changes::CAPS, move |d| d.notifier_active = ok);
            });
        }
        c.caps_known.set(true);
        c.settle_visibility();
        c.after_app();
    });
}

impl Controller {
    fn window(&self, app: &adw::Application) -> adw::ApplicationWindow {
        if let Some(w) = self.window.borrow().as_ref() {
            return w.clone();
        }
        let w = ui::window::build(&self.ctx);
        w.set_application(Some(app));
        ui::whats_new::offer(&self.ctx, &w);
        if std::env::var_os(TRACE_STARTUP_ENV).is_some() {
            w.connect_map(|_| trace_first_window());
        }
        *self.window.borrow_mut() = Some(w.clone());
        w
    }

    fn present(&self, app: &adw::Application) {
        self.pending_hidden.set(false);
        self.for_app.set(false);
        let window = self.window(app);
        let opens = !window.is_visible();
        window.present();
        self.settle_visibility();
        if opens {
            crate::mirror::at_open::app_opened(&self.ctx);
        }
        crate::mirror::broken::watch(&self.ctx);
    }

    /// Started by a click on a phone app: only that is wanted. Without a tray nothing could bring Conduit's window back or
    /// end it, so Conduit ends with the app's window then ([`Controller::after_app`]).
    fn start_for_app(self: &Rc<Self>, app: &adw::Application) {
        let _ = self.window(app);
        self.for_app.set(true);
        crate::mirror::broken::watch(&self.ctx);
        let f = crate::features::start(&self.ctx);
        for changed in [&f.app_windows.changed, &f.phone_apps.changed] {
            let weak = Rc::downgrade(self);
            changed.add(move || {
                let Some(c) = weak.upgrade().filter(|c| c.for_app.get()) else { return };
                let had = crate::features::existing().is_some_and(|f| f.app_windows.open_count() > 0);
                c.had_app.set(c.had_app.get() || had);
                // A moment later: between the click and the window nothing is open or opening for an instant.
                let weak = Rc::downgrade(&c);
                glib::timeout_add_local_once(std::time::Duration::from_secs(1), move || {
                    if let Some(c) = weak.upgrade() {
                        c.after_app();
                    }
                });
            });
        }
    }

    fn after_app(&self) {
        if !self.for_app.get() || !self.caps_known.get() {
            return;
        }
        let Some(f) = crate::features::existing() else { return };
        if !f.app_windows.is_idle() || !f.phone_apps.is_idle() {
            return;
        }
        self.for_app.set(false);
        if self.ctx.state.with(|d| d.tray_active) {
            return;
        }
        if self.had_app.get() {
            self.ctx.app.activate_action("quit", None);
        } else {
            // It did not open: the window shows what is missing.
            self.present(&self.ctx.app);
        }
    }

    fn start_hidden(&self, app: &adw::Application) {
        // Build the window now so toasts and dialogs have a parent, but keep it closed.
        let _ = self.window(app);
        self.pending_hidden.set(true);
        self.settle_visibility();
        crate::mirror::at_open::app_opened(&self.ctx);
        crate::mirror::broken::watch(&self.ctx);
    }

    /// Once capabilities are known: a hidden start without a tray opens the window after all, and
    /// the hold is kept only while a tray can bring the window back.
    fn settle_visibility(&self) {
        if !self.caps_known.get() {
            return;
        }
        let tray = self.ctx.state.with(|d| d.tray_active);
        if self.pending_hidden.get() && !tray {
            self.pending_hidden.set(false);
            if let Some(w) = self.window.borrow().as_ref() {
                w.present();
            }
        }
        if !tray && self.window.borrow().as_ref().is_some_and(|w| w.is_visible()) {
            self.hold.borrow_mut().take();
        }
    }

    fn start_tray(self: &Rc<Self>) {
        let status = self.ctx.state.with(tray_status_from);
        let handle = tray::spawn(&self.ctx.hub.runtime(), status);
        let commands = handle.commands.clone();
        *self.tray.borrow_mut() = Some(handle);
        self.push_tray();
        if self.hold.borrow().is_none() {
            *self.hold.borrow_mut() = Some(self.ctx.app.hold());
        }
        self.ctx.state.update(Changes::CAPS, |d| d.tray_active = true);

        let weak = Rc::downgrade(self);
        self.ctx.state.listen(move |_d: &StateData, ch: Changes| {
            let shown = Changes::SESSION | Changes::PAIRING | Changes::LATENCY | Changes::TELEMETRY | Changes::PHONES;
            if !ch.contains(shown | Changes::SETTINGS | Changes::PHONE_INFO | Changes::USB) {
                return;
            }
            if let Some(c) = weak.upgrade() {
                c.push_tray();
            }
        });
        // Camera recording (ticks once a second while recording) and call changes.
        let weak = Rc::downgrade(self);
        crate::scrcpy_ui::get(&self.ctx).changed.add(move || {
            if let Some(c) = weak.upgrade() {
                c.push_tray();
            }
        });
        let weak = Rc::downgrade(self);
        let push = move || {
            if let Some(c) = weak.upgrade() {
                c.push_tray();
            }
        };
        let f = crate::features::start(&self.ctx);
        f.notifications.changed.add(push.clone());
        f.calls.observers.add(push.clone());
        f.remote_pc.observers.add(push.clone());
        f.mount.changed.add(push);

        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Ok(cmd) = commands.recv().await {
                let Some(c) = weak.upgrade() else { return };
                c.on_tray(cmd);
            }
            // The tray failed to register or went away: fall back to a normal window app.
            if let Some(c) = weak.upgrade() {
                c.tray.borrow_mut().take();
                c.ctx.state.update(Changes::CAPS, |d| d.tray_active = false);
                let app = c.ctx.app.clone();
                c.present(&app);
            }
        });
    }

    /// Sends the current status (state, camera recording, call) to the tray, if there is one.
    fn push_tray(&self) {
        let tray = self.tray.borrow();
        let Some(t) = tray.as_ref() else { return };
        let mut status = self.ctx.state.with(tray_status_from);
        let f = crate::features::start(&self.ctx);
        // The screen and the camera need the encrypted link or an adb route.
        let video = status.paired && (status.connected || ui::home::adb_available(&self.ctx));
        status.mirror = TrayStream { on: ui::home::mirror_on(), usable: video };
        status.camera = TrayStream { on: ui::home::camera_on(), usable: video };
        if let Some(s) = crate::scrcpy_ui::existing() {
            status.recording_line = s.camera.take_progress().map(|(secs, bytes)| tray::recording_line(secs, bytes));
            status.pc_mode = TrayStream { on: s.pcmode.is_busy(), usable: status.paired && s.blocker().is_none() };
            status.can_continue = status.paired && s.scrcpy_blocker().is_none();
            status.wireless = tray::wireless_row(&s.wireless.status());
        }
        status.mount = match f.mount.status() {
            MountStatus::Unmounted => TrayMount::Unmounted,
            MountStatus::Mounting => TrayMount::Mounting,
            MountStatus::Mounted(_) => TrayMount::Mounted,
            MountStatus::Unmounting => TrayMount::Unmounting,
        };
        {
            let s = self.ctx.settings.borrow();
            status.choices = Choice::ALL.into_iter().filter(|c| c.is_on(&s)).collect();
        }
        status.call = match f.calls.view() {
            CallView::Idle => TrayCall::None,
            CallView::Ringing { incoming, can_control } => TrayCall::Ringing { incoming, can_control },
            CallView::Ongoing { can_control, .. } => TrayCall::Ongoing { can_control },
        };
        status.records_call = f.calls.sound.standing().is_recording();
        status.caller = f.calls.card().and_then(|c| c.caller);
        if !crate::features::transfers::is_private() {
            // Without the apps whose alerts the user has silenced here.
            let (muted, all) = (f.notifications.muted(), f.notifications.running());
            let loud = all.iter().filter(|r| !muted.contains(&r.package));
            status.running = loud.take(MOST_SHOWN).map(|r| r.menu_title(ui::home::clock)).collect();
        }
        status.controlled = f.remote_pc.is_controlling();
        status.screen_recording = crate::mirror::is_recording_screen();
        t.update(status);
    }

    fn on_tray(&self, cmd: TrayCommand) {
        let app = self.ctx.app.clone();
        match cmd {
            TrayCommand::Open => self.present(&app),
            TrayCommand::Home => {
                self.present(&app);
                self.ctx.navigate(Section::Home);
            }
            TrayCommand::Connect | TrayCommand::Disconnect => session::toggle_connection(&self.ctx),
            TrayCommand::Mode(mode) => session::set_transport_mode(&self.ctx, session::mode_from_setting(mode)),
            TrayCommand::PairCode => {
                self.present(&app);
                ui::pairing::present_code(&self.ctx);
            }
            TrayCommand::Send => {
                self.present(&app);
                ui::send_sheet::present(&self.ctx);
            }
            TrayCommand::Settings => {
                self.present(&app);
                self.ctx.navigate(Section::Settings);
            }
            TrayCommand::Unpair => {
                let peer = self.ctx.state.with(|d| d.active_phone().map(|p| p.peer_id.clone()));
                if let Some(peer) = peer {
                    self.present(&app);
                    ui::pairing::confirm_unpair(&self.ctx, &peer);
                }
            }
            TrayCommand::Mount => handlers::toggle_mount(&self.ctx),
            TrayCommand::ContinueHere => crate::features::start(&self.ctx).app_windows.continue_here(),
            TrayCommand::PcMode => handlers::toggle_pc_mode(&self.ctx),
            TrayCommand::Camera => crate::scrcpy_ui::get(&self.ctx).camera.toggle(),
            TrayCommand::Wireless => {
                let w = Rc::clone(&crate::scrcpy_ui::get(&self.ctx).wireless);
                let st = w.status();
                if st.is_armed() || st.port_may_be_open() {
                    w.disarm(false);
                } else {
                    w.arm();
                }
            }
            TrayCommand::Toggle(c) => choices::toggle(&self.ctx, c),
            TrayCommand::Ring => session::toggle_ring(&self.ctx),
            TrayCommand::Mirror => {
                // The mirror feature may register `app.mirror-toggle`; otherwise open its section.
                if app.lookup_action("mirror-toggle").is_some() {
                    app.activate_action("mirror-toggle", None);
                } else {
                    self.present(&app);
                    self.ctx.navigate(Section::Mirror);
                }
            }
            TrayCommand::StartRecording => {
                crate::scrcpy_ui::get(&self.ctx).camera.record_from_tray();
            }
            TrayCommand::StopRecording => {
                crate::scrcpy_ui::get(&self.ctx).camera.stop_recording();
            }
            TrayCommand::StopScreenRecording => {
                // It may have ended since the menu was drawn.
                if crate::mirror::is_recording_screen() {
                    crate::mirror::toggle_screen_recording(&self.ctx);
                }
            }
            TrayCommand::AnswerCall => crate::features::start(&self.ctx).calls.answer(),
            TrayCommand::EndCall => crate::features::start(&self.ctx).calls.end(),
            TrayCommand::StopCallRecording => crate::features::start(&self.ctx).calls.sound.stop_recording(None),
            TrayCommand::StopRemoteControl => crate::features::start(&self.ctx).remote_pc.stop_here(),
            TrayCommand::Switch(key) => ui::phones::switch_by_key(&self.ctx, key),
            TrayCommand::AddPhone => {
                self.present(&app);
                ui::pairing::present_qr(&self.ctx);
            }
            TrayCommand::Quit => self.ctx.app.activate_action("quit", None),
        }
    }
}

/// The tray's view of the state.
fn tray_status_from(d: &StateData) -> TrayStatus {
    let line = match &d.paired {
        Some(None) => "Not paired".to_owned(),
        None => "Starting…".to_owned(),
        Some(Some(_)) if d.is_active() => {
            let battery = d.telemetry.as_ref().map(|t| format!("{}%", t.battery.level_pct.min(100)));
            let parts = [Some(d.phone_name()), Some(ui::settings::way(d).to_owned()), battery];
            parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
        }
        Some(Some(_)) if !d.client_alive => "Not connected".to_owned(),
        Some(Some(_)) => state_label(d.session.state).to_owned(),
    };
    TrayStatus {
        paired: d.is_paired(),
        connected: d.is_active(),
        client_running: d.client_alive && d.session.state != conduit_ffi::ConnState::Disconnected,
        line,
        phone: d.phone_name(),
        recording_line: None,
        ringing: d.is_ringing(),
        call: TrayCall::None,
        records_call: false,
        others: ui::phones::tray_entries(d),
        wireless_off: d.phone_lan.as_ref().is_some_and(|l| !l.wireless_enabled),
        mode: session::mode_to_setting(d.transport_mode),
        pairing: d.pairing != PairingActivity::Idle,
        ..TrayStatus::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signal_ignored_from_the_start_stays_ignored() {
        let nohup = "Name:\tconduit\nSigBlk:\t0000000000000000\nSigIgn:\t0000000000001001\nSigCgt:\t0000000180004000\n";
        assert!(is_ignored(nohup, HANGUP) && !is_ignored(nohup, INTERRUPT) && !is_ignored(nohup, TERMINATE));
        assert!(!is_ignored("", HANGUP));
    }
    use crate::state::PairedSummary;
    use conduit_ffi::{ActiveRoute, ConnState};

    #[test]
    fn tray_status_reflects_state() {
        let mut d = StateData::default();
        assert_eq!(tray_status_from(&d).line, "Starting…");
        d.paired = Some(None);
        let s = tray_status_from(&d);
        assert!(!s.paired && !s.connected);
        assert_eq!(s.line, "Not paired");
        d.paired = Some(Some(PairedSummary { peer_id: "p".into(), name: "Phone".into(), last_lan_host: None }));
        d.client_alive = true;
        d.session.state = ConnState::Active;
        d.session.route = ActiveRoute::Usb;
        d.latency_ms = Some(3);
        let s = tray_status_from(&d);
        assert!(s.paired && s.connected && s.client_running);
        assert_eq!(s.line, "Phone · Cable");
        assert!(!s.wireless_off, "the phone has not said");
        // The battery comes last, and only while the phone is connected.
        d.telemetry = Some(crate::state::tests::telemetry());
        assert_eq!(tray_status_from(&d).line, "Phone · Cable · 50%");
        d.session.state = ConnState::Reconnecting;
        assert!(!tray_status_from(&d).line.contains('%'));
        d.session.state = ConnState::Active;
        let lan = |on| conduit_ffi::PhoneLanStatus { wireless_enabled: on, listening: on, port: 27777, hosts: vec![] };
        d.phone_lan = Some(lan(false));
        assert!(tray_status_from(&d).wireless_off);
        d.phone_lan = Some(lan(true));
        d.pairing = PairingActivity::Unpairing;
        let s = tray_status_from(&d);
        assert!(s.pairing && !s.wireless_off);
    }

    #[test]
    fn first_window_trace_line_is_stable() {
        assert_eq!(first_window_line(Duration::from_micros(412_900)), "conduit-trace: first-window ms=412");
        assert_eq!(first_window_line(Duration::ZERO), "conduit-trace: first-window ms=0");
    }
}

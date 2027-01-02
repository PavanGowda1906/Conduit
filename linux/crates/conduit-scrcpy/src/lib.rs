//! scrcpy sessions, vetted phone shell commands, PC Mode and camera for Conduit on Linux.
//!
//! This crate ports the macOS app's `Scrcpy/*`, `ScrcpySessionManager`, `Helpers/{PhoneShellCommand,
//! PhoneTasks, TileEngine, PcModeCore, DesktopDisplayPlanner, CameraRecording, PhoneSystemControls,
//! PhoneAppCommands, ScrcpyOutput, WirelessScrcpyHelpers}`, `FreeformSettingsGuard`,
//! `PhoneQuickActions` and `PhoneScreenPower` (see docs/linux/PLAN.md, section 5).
//!
//! Layout:
//!
//! | module | what it holds |
//! |---|---|
//! | [`names`] | Android package / component grammar, adb and `ro.serialno` serial checks |
//! | [`config`] | presets and typed options for Mirror, PC Mode, App Windows and Camera |
//! | [`command`] | config -> scrcpy argv (`Vec<String>`; never a shell string) |
//! | [`output`] | scrcpy stdout/stderr line scanner, log summary, `New display` parser |
//! | [`session`] | one scrcpy process per [`session::SessionKey`], SIGINT -> SIGTERM -> SIGKILL stop |
//! | [`shell`] | the only place phone `sh` command lines are built ([`conduit_adb::ShellLine`]) |
//! | [`phone`] | running a vetted command on the paired phone and checking its refusal lines |
//! | [`tasks`] | `cmd activity stack list` / `dumpsys` parsers, [`tasks::PixelRect`] |
//! | [`tile`] | PC Mode tiling layouts and resize bookkeeping |
//! | [`tile_tracker`] | desktop (Hyprland) window tiling and drag-to-Floating detection |
//! | [`pcmode`] | PC Mode phases, settings journal model, saved options, display planner |
//! | [`pcmode_session`] | one PC Mode session from start to restored settings, over any [`pcmode_session::DesktopDisplay`] |
//! | [`pcmode_rate`] | the stream's bit rate and its congestion control |
//! | [`pcmode_watch`] | the pace of the window list reads and the desktop repair |
//! | [`pcmode_queue`] | window actions, one at a time in click order |
//! | [`phone_tiler`] | tiling the windows on the PC Mode display |
//! | [`first_steps`] | the guide until a phone is paired: its steps, words and the phone app's place |
//! | [`guard`] | the freeform settings guard: journal file, apply and restore on the phone |
//! | [`keyboard_layout`] | the layout the phone uses for the attached keyboard |
//! | [`system`] | Quick Settings toggles model and parser |
//! | [`panel`] | the phone's panel while a mirror runs: asked for, confirmed, lit again |
//! | [`double_tap`] | what a double-tap on the phone's home screen means meanwhile |
//! | [`front`] | whether the phone shows its home screen, something else, or sleeps |
//! | [`line_process`] | a long-running helper, line by line, that ends when its input closes |
//! | [`screen_power`] | the one lane for every wake, relight and display power command |
//! | [`quick`] | Back / Home / Recents, volume, screenshot, screen off, toggles |
//! | [`wireless`] | Wireless scrcpy arm / disarm helpers (port 5555, shared with Shizuku) |
//! | [`camera`] | v4l2loopback discovery and recording file naming |
//!
//! Hard rules honoured here (CLAUDE.md): every process is spawned with an argument vector; phone
//! shell strings come only from [`shell`]; every device command carries `-s <serial>` through
//! [`conduit_adb::Adb`]; nothing logs phone content (only lengths, counts, statuses); port 5555
//! is shared with Shizuku and never closed; no `unwrap`/`expect` outside tests.

pub mod camera;
pub mod command;
pub mod config;
pub mod contact_search;
pub mod continue_here;
pub mod dial;
pub mod double_tap;
pub mod encoder;
pub mod error;
pub mod first_steps;
pub mod phone_app_update;
pub mod phone_maker;
pub mod front;
pub mod guard;
pub mod keyboard_layout;
pub mod line_process;
pub mod names;
pub mod needs;
pub mod output;
pub mod panel;
pub mod pcmode;
pub mod pcmode_queue;
pub mod pcmode_rate;
pub mod pcmode_session;
pub mod pcmode_watch;
pub mod phone;
pub mod phone_tiler;
pub mod quick;
pub mod screen_power;
pub mod session;
pub mod shell;
pub mod system;
pub mod tasks;
pub mod tile;
pub mod tile_tracker;
pub mod wireless;

pub use command::arguments;
pub use config::{
    AppWindowOptions, CameraOptions, ConfigError, DesktopOptions, MirrorOptions, Preset,
    RecordOptions, ScrcpyConfig, ScrcpyMode,
};
pub use error::PhoneError;
pub use session::{SessionError, SessionEvent, SessionKey, SessionManager, StopOutcome};
pub use shell::ShellCommand;
pub use tasks::PixelRect;

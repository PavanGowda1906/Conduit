//! A native client for the scrcpy server: the phone's screen, sound and input as plain Rust calls, so
//! mirroring and PC Mode can live inside Conduit's own window instead of an external scrcpy window.
//!
//! ```ignore
//! let install = ServerInstall::discover("scrcpy").await?;      // Unsupported -> open the scrcpy window
//! let options = SessionOptions::mirror(&prefs).tuned_for(&serial);
//! let session = MirrorSession::connect(&adb, &serial, &install, options, sink).await?;
//! let control = session.control();                              // Clone + Send, never blocks
//! if let Some(p) = control.position(0.5, 0.5) { control.mouse_move(p, 0); }
//! session.stop().await;                                         // or drop it
//! ```
//!
//! | module | what it holds |
//! |---|---|
//! | [`ServerInstall`] | installed version, the gate on verified protocol versions, the server file |
//! | [`SessionOptions`] | main display or virtual display, quality, sound, power |
//! | [`MirrorSession`] | launch, tunnel, pumps, cleanup |
//! | [`MirrorSink`] | what a consumer implements: codec, size, packets, clipboard, display, end |
//! | [`MirrorControl`] | input and commands with coalesced motion |
//! | [`control`] | the messages on the wire |
//! | [`call_sound`] | the sound of a running call, both ways |
//! | [`keys`] | GDK keys to Android key codes and HID usages |
//! | [`testing`] | a fake phone (feature `testing`) that streams a file |
//!
//! The scrcpy server is Apache-2.0 software by Genymobile, taken from the installed scrcpy package. This
//! client is written from the protocol as releases 4.0 to 5.1 implement it.
//!
//! Hard rules honoured here (CLAUDE.md): every adb call goes through [`conduit_adb`] with `-s <serial>`;
//! typed text, clipboard and key reports are zeroized and never logged; no `unwrap` outside tests.

pub mod call_sound;
pub mod control;
mod demux;
mod encoder;
mod error;
mod hid;
mod install;
mod jar;
pub mod keys;
mod media;
mod options;
mod queue;
mod session;
mod sink;
pub mod true_mouse;
pub mod twin;
#[cfg(feature = "testing")]
pub mod testing;

pub use conduit_scrcpy::config::{ImePolicy, RotationLock};
pub use conduit_scrcpy::output::VirtualDisplayInfo;
pub use control::{ControlMessage, CopyKey, KeyAction, PointerId, Position, TouchAction};
pub use demux::{AudioCodec, AudioPacket, VideoCodec, VideoPacket, VideoSize};
pub use encoder::{blames_the_encoder, find_software_encoder, is_valid_encoder};
pub use error::{EndReason, MirrorError};
pub use hid::{gamepad, GamepadState, MAX_GAMEPADS};
pub use install::{is_supported_version, ServerInstall};
pub use media::ConfigMerger;
pub use options::{AudioChoice, CameraSource, NewDisplay, SessionOptions, VideoSource};
pub use queue::MirrorControl;
pub use session::{MirrorSession, MirrorStats};
pub use sink::MirrorSink;

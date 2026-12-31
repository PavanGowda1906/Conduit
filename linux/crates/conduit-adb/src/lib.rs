//! adb for Conduit on Linux: locating the binary, selecting the paired phone's USB serial safely, and running
//! adb with argument vectors and timeouts. See docs/linux/PLAN.md and CLAUDE.md rules 2, 3 and 7.
//!
//! Public API contract (other crates code against it; keep it stable):
//!
//! ```ignore
//! pub struct AdbPath(PathBuf);                    // AdbPath::discover() -> Option<AdbPath> ($CONDUIT_ADB, PATH, ~/Android/Sdk/platform-tools, /opt/android-sdk/platform-tools)
//! pub struct Serial(String);                      // validated: Serial::parse(&str) -> Result<Serial, AdbError>; as_str(); Serial::bridge(port) for 127.0.0.1:<port>; Serial::wifi_adb(&str) for the phone's own Wireless debugging entry (cable-free arming only)
//! pub struct DeviceEntry { serial, state, usb: Option<String>, model: Option<String>, product, device, transport_id: Option<u64> }
//! pub fn parse_devices_l(output: &str) -> Vec<DeviceEntry>;
//! pub fn is_usb_candidate(e: &DeviceEntry) -> bool;   // state=="device", usb+model present, not host:port, not 127.0.0.1:, not mDNS, never :5555
//! pub struct Adb { path: AdbPath }                // Clone; all methods take &self
//! impl Adb {
//!     pub fn new(path: AdbPath) -> Adb;
//!     pub async fn run(&self, serial: Option<&Serial>, args: &[&str], timeout: Duration) -> Result<AdbOutput, AdbError>; // always -s when Some
//!     pub async fn devices(&self) -> Result<Vec<DeviceEntry>, AdbError>;
//!     pub async fn resolve_phone(&self) -> Result<Serial, AdbError>; // env override or exactly one candidate with the companion installed; else AdbError::NoPhone / AmbiguousPhone
//!     pub async fn shell(&self, serial: &Serial, cmd: &conduit_adb::ShellLine, timeout: Duration) -> Result<AdbOutput, AdbError>;
//!     pub fn spawn(&self, serial: &Serial, args: &[&str]) -> Result<tokio::process::Child, AdbError>; // long-lived (exec-out, logcat)
//! }
//! pub struct ShellLine(String);                   // only built by conduit-scrcpy::shell vetted builders (`#[doc(hidden)] ShellLine::vetted(String)`)
//! pub struct AdbOutput { pub status: i32, pub stdout: Vec<u8>, pub stderr: Vec<u8> }   // keeps every chunk of output
//! pub struct Scid(u32);                        // one native mirror session; Adb::{push_mirror_server, open_mirror_tunnel, spawn_mirror_server, close_mirror_tunnel, clean_mirror_server}
//! pub enum AdbError { NotFound, NoPhone, AmbiguousPhone(usize), InvalidSerial, Timeout, Spawn(String), Failed { status: i32, stderr: String }, Refused(&'static str) }
//! pub const COMPANION_PACKAGE: &str = "com.conduit.companion";
//! ```
//!
//! Notes on the implementation:
//! - [`Adb::run`] returns `Ok` for any exit status; [`AdbOutput::check`] turns a non-zero one into
//!   [`AdbError::Failed`].
//! - Guards in [`Adb::run`] / [`Adb::spawn`] refuse ([`AdbError::Refused`]) device commands without a serial,
//!   selectors inside the arguments, anything naming port 5555 except `tcpip 5555` (the only port it takes), and shell
//!   arguments that aren't plain words (use [`Adb::shell`] with a vetted [`ShellLine`]).
//! - `ANDROID_SERIAL` is removed from every adb child's environment: the serial is always explicit.
//! - Output is kept in memory only; `Debug` for [`AdbOutput`] and [`ShellLine`] prints sizes, not content.

mod adb;
mod call_helper;
mod devices;
mod error;
mod held;
mod mirror_server;
mod mouse_helper;
mod path;
mod process;
#[cfg(test)]
mod test_support;

pub use adb::{Adb, AdbOutput, ShellLine};
pub use devices::{announced_serial_no, is_usb_candidate, parse_devices_l, DeviceEntry, Serial, COMPANION_PACKAGE};
pub use error::AdbError;
pub use mirror_server::Scid;
pub use mouse_helper::HelperProgram;
pub use path::AdbPath;

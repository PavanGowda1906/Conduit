//! What only Windows has: Hello, "Send to" in Explorer, and the checks for Settings > About.

use super::shell::ShellSignal;
use super::types::BridgeError;
use conduit_host::shell::{explorer, launch};
use conduit_host::{doctor, hello};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelloState {
    Ready,
    NotSetUp,
    Unavailable,
}

pub async fn hello_state() -> Result<HelloState, BridgeError> {
    blocking(|| match hello::state() {
        hello::Hello::Ready => HelloState::Ready,
        hello::Hello::NotSetUp => HelloState::NotSetUp,
        hello::Hello::Unavailable => HelloState::Unavailable,
    })
    .await
}

/// Windows asks the user. `None` when it can't.
pub async fn hello_ask(why: String) -> Result<Option<bool>, BridgeError> {
    blocking(move || match hello::ask(explorer::main_window(), &why) {
        hello::Answer::Yes => Some(true),
        hello::Answer::No => Some(false),
        hello::Answer::Unavailable => None,
    })
    .await
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, BridgeError> {
    crate::core::runtime()?.spawn_blocking(f).await.map_err(|_| BridgeError::platform("task failed"))
}

pub async fn send_to_enabled() -> Result<bool, BridgeError> {
    blocking(explorer::send_to_enabled).await
}

/// Whether it is now as asked.
pub async fn set_send_to(on: bool) -> Result<bool, BridgeError> {
    blocking(move || explorer::set_send_to(on)).await
}

/// What this start of Conduit was asked to do, by the same rules as a second start.
#[flutter_rust_bridge::frb(sync)]
pub fn launch_signals(args: Vec<String>) -> Vec<ShellSignal> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    launch::signals(&args).into_iter().map(super::shell::signal).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PcCheckState {
    Ok,
    Warn,
    Fail,
}

/// Never holds a serial, address, name or path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PcCheck {
    pub id: String,
    pub label: String,
    pub state: PcCheckState,
    pub detail: String,
}

pub async fn pc_checks() -> Result<Vec<PcCheck>, BridgeError> {
    let checks = crate::core::runtime()?.spawn(doctor::run()).await.map_err(|_| BridgeError::platform("task failed"))?;
    Ok(checks
        .into_iter()
        .map(|c| PcCheck {
            id: c.id.into(),
            label: c.label.into(),
            state: match c.state {
                doctor::State::Ok => PcCheckState::Ok,
                doctor::State::Warn => PcCheckState::Warn,
                doctor::State::Fail => PcCheckState::Fail,
            },
            detail: c.detail,
        })
        .collect())
}

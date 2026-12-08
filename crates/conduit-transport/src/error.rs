use conduit_protocol::ProtocolError;
use thiserror::Error;

#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum TransportError {
    #[error("protocol error: {0}")]
    Protocol(#[from] ProtocolError),
    #[error("i/o error: {0:?}")]
    Io(std::io::ErrorKind),
    #[error("adb hook failed: {0}")]
    /// R-18: the hook's own kind (no phone, adb status, spawn failure), not its text.
    Hook(crate::hooks::HookError),
    #[error("operation timed out")]
    Timeout,
    #[error("connection closed by peer")]
    Closed,
    #[error("not connected")]
    NotConnected,
    #[error("connection lost before the request completed")]
    Aborted,
    #[error("phone answered with status {0}")]
    Remote(u16),
    /// Android refused a background clipboard read (`403 focus_required`); the Conduit app must
    /// be in the foreground on the phone.
    #[error("clipboard read needs the Conduit app in the foreground on the phone")]
    FocusRequired,
    /// The phone's user turned Conduit off (seen over USB before starting the service).
    #[error("Conduit is turned off on the phone")]
    PhoneOff,
    /// The phone's user disconnected this Mac; it reconnects once they tap Reconnect.
    #[error("the phone paused connections from this Mac")]
    PhonePaused,
}

impl From<std::io::Error> for TransportError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.kind())
    }
}

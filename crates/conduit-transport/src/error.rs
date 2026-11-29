use conduit_protocol::ProtocolError;
use thiserror::Error;

#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum TransportError {
    #[error("protocol error: {0}")]
    Protocol(#[from] ProtocolError),
    #[error("i/o error: {0:?}")]
    Io(std::io::ErrorKind),
    #[error("adb hook failed: {0}")]
    Hook(String),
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
}

impl From<std::io::Error> for TransportError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.kind())
    }
}

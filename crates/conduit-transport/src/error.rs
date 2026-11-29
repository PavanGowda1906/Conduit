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
}

impl From<std::io::Error> for TransportError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.kind())
    }
}

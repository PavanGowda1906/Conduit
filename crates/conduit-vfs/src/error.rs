use conduit_protocol::rpc::{
    STATUS_BAD_REQUEST, STATUS_CONFLICT, STATUS_FORBIDDEN, STATUS_INSUFFICIENT_STORAGE,
    STATUS_NOT_FOUND, STATUS_RANGE_NOT_SATISFIABLE, STATUS_UNAVAILABLE,
};
use conduit_protocol::ProtocolError;
use conduit_transport::TransportError;
use thiserror::Error;

#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum VfsError {
    #[error("invalid path")]
    InvalidPath,
    #[error("path escapes the phone storage jail")]
    OutsideJail,
    #[error("path is a protected root and cannot be deleted or renamed")]
    ProtectedRoot,
    #[error("not found")]
    NotFound,
    /// Storage permission missing on the phone, or the phone rejected the path.
    #[error("access denied by the phone")]
    Forbidden,
    /// Already exists, not a directory, directory not empty, size mismatch...
    #[error("conflicts with the current state")]
    Conflict,
    #[error("requested range not satisfiable")]
    RangeNotSatisfiable,
    #[error("not enough free space")]
    InsufficientStorage,
    #[error("phone not connected")]
    Unavailable,
    #[error("timed out")]
    Timeout,
    #[error("phone answered with status {0}")]
    Remote(u16),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("local i/o error: {0}")]
    Io(String),
    #[error("too large")]
    TooLarge,
}

impl VfsError {
    pub fn from_status(status: u16) -> Self {
        match status {
            STATUS_BAD_REQUEST => Self::InvalidPath,
            STATUS_FORBIDDEN => Self::Forbidden,
            STATUS_NOT_FOUND => Self::NotFound,
            STATUS_CONFLICT => Self::Conflict,
            STATUS_RANGE_NOT_SATISFIABLE => Self::RangeNotSatisfiable,
            STATUS_UNAVAILABLE => Self::Unavailable,
            STATUS_INSUFFICIENT_STORAGE => Self::InsufficientStorage,
            other => Self::Remote(other),
        }
    }
}

impl From<TransportError> for VfsError {
    fn from(e: TransportError) -> Self {
        match e {
            TransportError::NotConnected | TransportError::Aborted | TransportError::Closed => Self::Unavailable,
            TransportError::Timeout => Self::Timeout,
            TransportError::Remote(s) => Self::from_status(s),
            TransportError::Protocol(p) => Self::Protocol(p.to_string()),
            other => Self::Protocol(other.to_string()),
        }
    }
}

impl From<ProtocolError> for VfsError {
    fn from(e: ProtocolError) -> Self {
        Self::Protocol(e.to_string())
    }
}

impl From<std::io::Error> for VfsError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.kind().to_string())
    }
}

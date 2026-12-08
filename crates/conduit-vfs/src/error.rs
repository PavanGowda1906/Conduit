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
    /// R-18: the protocol kind is kept, not flattened to text.
    #[error(transparent)]
    Protocol(ProtocolError),
    /// R-18: the local error kind, so callers can tell a full disk from a denied path.
    #[error("local i/o error: {0}")]
    Io(std::io::ErrorKind),
    /// A transport failure with no file-level meaning of its own (a hook error, the phone's user
    /// paused or turned off Conduit, a local socket error).
    #[error(transparent)]
    Transport(TransportError),
    #[error("too large")]
    TooLarge,
}

impl VfsError {
    /// The phone's user paused this Mac or turned Conduit off: the phone is unavailable by
    /// choice, which is not a gateway failure.
    pub fn is_phone_refusal(&self) -> bool {
        matches!(self, Self::Transport(TransportError::PhonePaused | TransportError::PhoneOff))
    }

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
            TransportError::Protocol(p) => Self::Protocol(p),
            other => Self::Transport(other),
        }
    }
}

impl From<ProtocolError> for VfsError {
    fn from(e: ProtocolError) -> Self {
        Self::Protocol(e)
    }
}

impl From<std::io::Error> for VfsError {
    fn from(e: std::io::Error) -> Self {
        match e.kind() {
            // A full Mac disk is the same answer as a full phone: 507, "not enough free space".
            std::io::ErrorKind::StorageFull => Self::InsufficientStorage,
            kind => Self::Io(kind),
        }
    }
}

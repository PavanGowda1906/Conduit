use thiserror::Error;

#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum ProtocolError {
    #[error("bad magic 0x{0:04x}")]
    BadMagic(u16),
    #[error("unknown frame kind {0}")]
    UnknownKind(u8),
    #[error("payload of {0} bytes exceeds the maximum")]
    PayloadTooLarge(usize),
    #[error("truncated payload")]
    Truncated,
    #[error("malformed payload: {0}")]
    Malformed(&'static str),
    #[error("unexpected frame kind during handshake")]
    UnexpectedFrame,
    #[error("unsupported protocol version {0}")]
    UnsupportedVersion(u8),
    #[error("unknown session role {0}")]
    InvalidSessionRole(u8),
    #[error("unknown stream op {0}")]
    InvalidStreamOp(u8),
    #[error("peer speaks an incompatible protocol version (Protocol v3 with PFS is required)")]
    ProtocolMismatch,
    #[error("authentication failed")]
    AuthFailed,
    #[error("the phone paused connections from this Mac")]
    PeerPaused,
    #[error("pairing responder public key fingerprint mismatch")]
    FingerprintMismatch,
    #[error("invalid pairing URI: {0}")]
    InvalidPairingUri(&'static str),
    #[error("frame encryption failed")]
    EncryptFailed,
    #[error("frame authentication failed")]
    DecryptFailed,
    #[error("post-auth frame is missing FLAG_ENCRYPTED")]
    MissingEncryption,
    #[error("AEAD nonce counter exhausted")]
    NonceExhausted,
    #[error("peer rejected authentication (code {0})")]
    PeerRejected(u8),
    #[error("random source unavailable")]
    Random,
}

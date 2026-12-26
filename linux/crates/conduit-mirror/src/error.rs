//! Why a session could not start, and why a running one ended.

use conduit_adb::AdbError;

/// [`crate::MirrorSession::connect`] failed. Everything it had set up on the phone is taken away again.
#[derive(Debug, thiserror::Error)]
pub enum MirrorError {
    /// No scrcpy on this computer, or it did not answer `--version`.
    #[error("scrcpy was not found; install the scrcpy package")]
    ScrcpyMissing,
    /// scrcpy is installed but its `scrcpy-server` file is not where the package puts it.
    #[error("scrcpy is installed without its server file")]
    ServerJarMissing,
    /// This scrcpy speaks a protocol the engine was not checked against. Use the scrcpy window instead.
    #[error("scrcpy {version} is not supported by the built-in viewer")]
    Unsupported { version: String },
    /// The server file belongs to another scrcpy version than the program (a partial update).
    #[error("scrcpy and its server file have different versions; reinstall scrcpy")]
    VersionMismatch,
    /// An option is out of range. Nothing was sent to the phone.
    #[error("invalid mirror option: {0}")]
    InvalidOption(&'static str),
    #[error(transparent)]
    Adb(#[from] AdbError),
    /// The server ended before the picture started. `summary` is its own last error line, if any: show it if
    /// you like, but don't log it (or this error's text), it is phone output.
    #[error("the phone could not start mirroring{}", summary.as_deref().map(|s| format!(": {s}")).unwrap_or_default())]
    ServerExited { summary: Option<String> },
    #[error("the phone did not answer in time")]
    Timeout,
    /// Its video chip does not work and Android's own encoder is not there either.
    #[error("this phone cannot make a video of its screen")]
    NoEncoder,
    /// The caller gave up (the `connect` future was dropped or the runtime shut down).
    #[error("cancelled")]
    Cancelled,
    #[error("connection to the phone failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("unexpected answer from the phone: {0}")]
    Protocol(&'static str),
}

impl MirrorError {
    /// The engine can't be used with this installation, but the external scrcpy window still may work.
    pub fn should_use_external_window(&self) -> bool {
        matches!(self, MirrorError::Unsupported { .. } | MirrorError::ServerJarMissing)
    }
}

/// Why a running session ended. Delivered once through [`crate::MirrorSink::ended`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EndReason {
    /// [`crate::MirrorSession::stop`] was called or the session was dropped.
    Stopped,
    /// The cable was pulled, Wi-Fi went away or the phone stopped answering.
    Disconnected,
    /// The server on the phone gave up. Holds its last error line when it printed one: phone output,
    /// to show but not to log.
    ServerFailed(Option<String>),
    /// The phone's video chip does not work. Start again with [`crate::SessionOptions::software_encoder`].
    EncoderFailed,
    /// The phone has no encoder for compressed sound, which ends the server. Start again with
    /// [`crate::AudioCodec::RawS16Le`].
    SoundEncoderMissing,
    /// The stream could not be understood.
    Protocol(&'static str),
    /// The consumer's video or audio callback panicked.
    SinkFailed,
}

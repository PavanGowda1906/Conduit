//! Errors for operations that talk to the phone (PC Mode guard, quick actions, wireless arming).
//!
//! Messages carry statuses and the phone's own refusal line (system output such as
//! `Error: Unknown display`), never notification, clipboard or file content.

use conduit_adb::AdbError;

use crate::shell::ShellError;

#[derive(Debug, thiserror::Error)]
pub enum PhoneError {
    #[error(transparent)]
    Adb(#[from] AdbError),
    #[error(transparent)]
    Shell(#[from] ShellError),
    /// The phone's shell refused the command (first refusal line, at most 160 characters).
    #[error("the phone refused: {0}")]
    Refused(String),
    /// adb ran but exited non-zero.
    #[error("adb exited with status {0}")]
    Status(i32),
    #[error("the phone reported an unexpected window setting; PC Mode left it alone")]
    UnexpectedValue,
    #[error("the phone did not apply the PC Mode window settings")]
    NotApplied,
    #[error("could not identify the phone")]
    UnknownPhone,
    #[error("the phone's answer was too large")]
    TooLarge,
    #[error("{0}")]
    Failed(String),
    #[error("journal file: {0}")]
    Io(#[from] std::io::Error),
}

impl PhoneError {
    /// The phone's Android does not have this command.
    pub fn is_unknown_command(&self) -> bool {
        matches!(self, PhoneError::Refused(why) if why.starts_with("Unknown command"))
    }
}

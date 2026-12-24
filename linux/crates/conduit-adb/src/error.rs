//! The one error type of this crate. Messages carry adb's own error text at most (never command output from
//! the phone's apps), capped so a runaway stderr can't flood a log or a toast.

use thiserror::Error;

/// Longest stderr excerpt kept in [`AdbError::Failed`].
pub(crate) const STDERR_EXCERPT: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AdbError {
    /// No adb binary was found (`$CONDUIT_ADB`, `PATH`, the Android SDK locations).
    #[error("adb was not found; install android-tools (Arch, Fedora) or adb (Debian, Ubuntu)")]
    NotFound,
    /// No USB phone with the Conduit companion is attached and authorized.
    #[error("no phone: connect the phone over USB, allow USB debugging and install the Conduit companion")]
    NoPhone,
    /// Several attached phones qualify; Conduit never guesses between them.
    #[error("{0} phones qualify; set CONDUIT_PHONE_SERIAL to pick one")]
    AmbiguousPhone(usize),
    /// A serial failed validation (syntax, not listed as a USB phone, or companion missing for an override).
    #[error("invalid or unusable adb serial")]
    InvalidSerial,
    /// The command ran past its deadline and was killed.
    #[error("adb timed out")]
    Timeout,
    /// adb could not be started (or its pipes failed).
    #[error("could not run adb: {0}")]
    Spawn(String),
    /// adb exited non-zero. Only produced by [`crate::AdbOutput::check`].
    #[error("adb exited with status {status}: {stderr}")]
    Failed { status: i32, stderr: String },
    /// The arguments were refused before spawning (a device command without `-s`, a selector smuggled into
    /// the arguments, port 5555, or an unvetted shell argument).
    #[error("adb command refused: {0}")]
    Refused(&'static str),
}

/// The first [`STDERR_EXCERPT`] bytes of `stderr` as text, cut on a character boundary.
pub(crate) fn stderr_excerpt(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let text = text.trim();
    if text.len() <= STDERR_EXCERPT {
        return text.to_owned();
    }
    let mut end = STDERR_EXCERPT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excerpt_is_capped_on_a_char_boundary() {
        let long = "é".repeat(600);
        let e = stderr_excerpt(long.as_bytes());
        assert!(e.len() <= STDERR_EXCERPT + "…".len());
        assert!(e.ends_with('…'));
        assert_eq!(stderr_excerpt(b"  error: closed\n"), "error: closed");
    }
}

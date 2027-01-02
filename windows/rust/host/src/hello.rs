//! Windows Hello: asks whoever sits at this PC for their PIN, face or fingerprint. Windows shows the question and only tells
//! whether it was them.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hello {
    Ready,
    /// No PIN, face or fingerprint was set up.
    NotSetUp,
    /// Turned off by a policy, in use, or no answer.
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Yes,
    /// Cancelled, or not recognised.
    No,
    Unavailable,
}

#[cfg(windows)]
mod imp {
    use super::{Answer, Hello};
    use windows::core::{factory, HSTRING};
    use windows::Security::Credentials::UI::{UserConsentVerificationResult as R, UserConsentVerifier, UserConsentVerifierAvailability as A};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::WinRT::IUserConsentVerifierInterop;

    /// Blocks.
    pub fn state() -> Hello {
        match UserConsentVerifier::CheckAvailabilityAsync().and_then(|o| o.join()) {
            Ok(A::Available) => Hello::Ready,
            Ok(A::NotConfiguredForUser | A::DeviceNotPresent) => Hello::NotSetUp,
            _ => Hello::Unavailable,
        }
    }

    /// Blocks until the user answered.
    pub fn ask(window: Option<isize>, why: &str) -> Answer {
        let why = HSTRING::from(why);
        let asked = match window {
            Some(w) => factory::<UserConsentVerifier, IUserConsentVerifierInterop>().and_then(|f| {
                // SAFETY: a window of this process; a dead one only makes the call fail.
                unsafe { f.RequestVerificationForWindowAsync(HWND(w as *mut _), &why) }
            }),
            None => UserConsentVerifier::RequestVerificationAsync(&why),
        };
        match asked.and_then(|o| o.join()) {
            Ok(R::Verified) => Answer::Yes,
            Ok(R::Canceled | R::RetriesExhausted) => Answer::No,
            _ => Answer::Unavailable,
        }
    }
}

#[cfg(windows)]
pub use imp::{ask, state};

#[cfg(not(windows))]
pub fn state() -> Hello {
    Hello::Unavailable
}
#[cfg(not(windows))]
pub fn ask(_: Option<isize>, _: &str) -> Answer {
    Answer::Unavailable
}

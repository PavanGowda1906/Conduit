//! Sensitive-app policy: which notifications have their content hidden on the Mac.

use super::otp::extract_otp;
use conduit_protocol::NotificationRecord;

/// Known banking / payment / wallet / authenticator / password-manager packages.
const SENSITIVE_PACKAGES: &[&str] = &[
    "com.google.android.apps.authenticator2",
    "com.azure.authenticator",
    "com.authy.authy",
    "com.okta.android.auth",
    "com.duosecurity.duomobile",
    "com.lastpass.lpandroid",
    "com.x8bit.bitwarden",
    "com.agilebits.onepassword",
    "com.dashlane",
    "keepass2android.keepass2android",
    "com.kunzisoft.keepass.free",
    "com.google.android.apps.walletnfcrel",
    "com.samsung.android.spay",
    "com.paypal.android.p2pmobile",
    "com.venmo",
    "com.squareup.cash",
    "com.coinbase.android",
    "com.binance.dev",
    "io.metamask",
    "com.wallet.crypto.trustapp",
    "net.one97.paytm",
    "com.phonepe.app",
    "com.google.android.apps.nbu.paisa.user",
    "in.org.npci.upiapp",
    "com.revolut.revolut",
    "com.transferwise.android",
];

/// Package-name fragments that mark a whole category (e.g. `com.chase.sig.android` is not listed,
/// but most banks carry "bank" somewhere in the package).
const SENSITIVE_FRAGMENTS: &[&str] =
    &["bank", "wallet", "authenticator", "password", "passwd", "vault", "keepass", "bitwarden", "1password"];

pub fn is_sensitive_package(package: &str) -> bool {
    let p = package.to_ascii_lowercase();
    SENSITIVE_PACKAGES.contains(&p.as_str()) || SENSITIVE_FRAGMENTS.iter().any(|f| p.contains(f))
}

/// What the Mac may show for a record.
#[derive(Clone, PartialEq, Eq)]
pub struct Presentation {
    pub redacted: bool,
    pub title: String,
    pub text: String,
    pub otp: Option<String>,
}

impl std::fmt::Debug for Presentation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Presentation").field("redacted", &self.redacted).finish_non_exhaustive()
    }
}

/// Records the phone marks sensitive are always redacted. Known sensitive apps are redacted while
/// `hide_sensitive_apps` is on. Redacted records expose neither content nor a one-time code.
pub fn present(record: &NotificationRecord, hide_sensitive_apps: bool) -> Presentation {
    let redacted = record.is_sensitive || (hide_sensitive_apps && is_sensitive_package(&record.package));
    if redacted {
        return Presentation { redacted, title: String::new(), text: String::new(), otp: None };
    }
    Presentation {
        redacted,
        title: record.title.clone(),
        text: record.text.clone(),
        otp: extract_otp(&record.title, &record.text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(pkg: &str, sensitive: bool) -> NotificationRecord {
        NotificationRecord {
            key: "k".into(),
            package: pkg.into(),
            app_label: "App".into(),
            id: 1,
            tag: None,
            post_time_ms: 0,
            is_ongoing: false,
            is_sensitive: sensitive,
            is_media: false,
            is_silent: false,
            is_alerting: false,
            is_call: false,
            live: None,
            title: "Alert".into(),
            text: "Your verification code is 482913".into(),
            actions: vec![],
        }
    }

    #[test]
    fn classifies_packages() {
        for p in [
            "com.google.android.apps.authenticator2",
            "com.x8bit.bitwarden",
            "com.chase.bank.mobile",
            "com.example.MyWallet",
            "net.one97.paytm",
            "com.sbi.lotusintouch.bank",
        ] {
            assert!(is_sensitive_package(p), "{p}");
        }
        for p in ["com.whatsapp", "com.google.android.apps.messaging", "org.telegram.messenger"] {
            assert!(!is_sensitive_package(p), "{p}");
        }
    }

    #[test]
    fn redacts_sensitive_apps_when_enabled() {
        let p = present(&rec("com.x8bit.bitwarden", false), true);
        assert!(p.redacted);
        assert!(p.title.is_empty() && p.text.is_empty() && p.otp.is_none());
        let p = present(&rec("com.x8bit.bitwarden", false), false);
        assert!(!p.redacted);
        assert_eq!(p.otp.as_deref(), Some("482913"));
    }

    #[test]
    fn phone_marked_sensitive_is_always_redacted() {
        for hide in [true, false] {
            let p = present(&rec("com.whatsapp", true), hide);
            assert!(p.redacted && p.text.is_empty() && p.otp.is_none());
        }
    }

    #[test]
    fn ordinary_apps_show_content_and_otp() {
        let p = present(&rec("com.google.android.apps.messaging", false), true);
        assert!(!p.redacted);
        assert_eq!(p.title, "Alert");
        assert_eq!(p.otp.as_deref(), Some("482913"));
        assert!(!format!("{p:?}").contains("482913"));
    }
}

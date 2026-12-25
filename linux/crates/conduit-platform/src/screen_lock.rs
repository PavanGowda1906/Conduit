//! Tells when the screen locks (or the computer goes to sleep), so secrets held in memory can go.
//!
//! Three sources, whichever the desktop has: logind's `Lock` signal and `LockedHint` property
//! (`loginctl lock-session`, GNOME, KDE, hypridle, swayidle), logind's `PrepareForSleep(true)`, and
//! the screen savers' `ActiveChanged(true)` on the session bus. A locker started by hand that tells
//! nobody cannot be seen; callers must not rely on this alone.

use futures_util::StreamExt;
use tokio::sync::mpsc;
use zbus::message::Type;
use zbus::{Connection, MatchRule, Message, MessageStream};
use zvariant::Value;

const SESSION: &str = "org.freedesktop.login1.Session";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const SAVERS: [&str; 3] = ["org.freedesktop.ScreenSaver", "org.gnome.ScreenSaver", "org.cinnamon.ScreenSaver"];

/// One message per lock (a lock may be reported by several sources). Runs on the current tokio
/// runtime until the receiver is dropped.
pub fn watch() -> mpsc::UnboundedReceiver<()> {
    let (tx, rx) = mpsc::unbounded_channel();
    for system in [true, false] {
        let tx = tx.clone();
        tokio::spawn(async move {
            tokio::select! {
                _ = tx.closed() => {}
                r = follow(system, &tx) => if let Err(e) = r {
                    log::info!("screen lock signals are not available on the {} bus: {e}", if system { "system" } else { "session" });
                }
            }
        });
    }
    rx
}

fn rules(system: bool) -> Result<Vec<MatchRule<'static>>, zbus::Error> {
    let signal = || MatchRule::builder().msg_type(Type::Signal);
    if !system {
        return SAVERS.iter().map(|i| Ok(signal().interface(*i)?.member("ActiveChanged")?.build())).collect();
    }
    Ok(vec![
        signal().interface(SESSION)?.member("Lock")?.build(),
        signal().interface(MANAGER)?.member("PrepareForSleep")?.build(),
        signal().interface(PROPERTIES)?.member("PropertiesChanged")?.arg(0, SESSION)?.build(),
    ])
}

async fn follow(system: bool, tx: &mpsc::UnboundedSender<()>) -> zbus::Result<()> {
    let conn = if system { Connection::system().await? } else { Connection::session().await? };
    let mut streams = futures_util::stream::SelectAll::new();
    for rule in rules(system)? {
        streams.push(MessageStream::for_match_rule(rule, &conn, None).await?);
    }
    while let Some(msg) = streams.next().await {
        if msg.is_ok_and(|m| is_lock(&m)) && tx.send(()).is_err() {
            return Ok(());
        }
    }
    Err(zbus::Error::Failure("the bus closed".into()))
}

/// Whether a signal of [`rules`] says "locked now".
fn is_lock(msg: &Message) -> bool {
    let header = msg.header();
    match header.member().map(|m| m.as_str()) {
        Some("Lock") => true,
        Some("PrepareForSleep" | "ActiveChanged") => matches!(msg.body().deserialize::<bool>(), Ok(true)),
        Some("PropertiesChanged") => {
            let body = msg.body();
            let changed: Result<(&str, std::collections::HashMap<&str, Value<'_>>, Vec<&str>), _> = body.deserialize();
            changed.is_ok_and(|(iface, props, _)| iface == SESSION && matches!(props.get("LockedHint"), Some(Value::Bool(true))))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn signal<B: serde::Serialize + zvariant::DynamicType>(iface: &str, member: &str, body: &B) -> Message {
        Message::signal("/x", iface, member).expect("signal").build(body).expect("body")
    }

    #[test]
    fn only_locking_counts() {
        assert!(is_lock(&signal(SESSION, "Lock", &())));
        assert!(!is_lock(&signal(SESSION, "Unlock", &())));
        assert!(is_lock(&signal(MANAGER, "PrepareForSleep", &true)));
        assert!(!is_lock(&signal(MANAGER, "PrepareForSleep", &false)));
        assert!(is_lock(&signal(SAVERS[0], "ActiveChanged", &true)));
        assert!(!is_lock(&signal(SAVERS[0], "ActiveChanged", &false)));
    }

    #[test]
    fn the_locked_hint_counts_when_it_turns_on() {
        let props = |name: &'static str, v: bool| (SESSION, HashMap::from([(name, Value::Bool(v))]), Vec::<&str>::new());
        assert!(is_lock(&signal(PROPERTIES, "PropertiesChanged", &props("LockedHint", true))));
        assert!(!is_lock(&signal(PROPERTIES, "PropertiesChanged", &props("LockedHint", false))));
        assert!(!is_lock(&signal(PROPERTIES, "PropertiesChanged", &props("IdleHint", true))));
    }

    #[test]
    fn the_rules_are_valid() {
        assert_eq!(rules(true).expect("rules").len(), 3);
        assert_eq!(rules(false).expect("rules").len(), 3);
    }
}

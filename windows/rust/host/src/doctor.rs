//! What can be checked on this PC without the phone. Details are words and numbers made here: no serial, address, network
//! name, user name or path can get in, so the text can be given to anybody.

use crate::{adb, creds, hello, prefs, scrcpy};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Ok,
    Warn,
    Fail,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub id: &'static str,
    pub label: &'static str,
    pub state: State,
    pub detail: String,
}

fn check(id: &'static str, label: &'static str, state: State, detail: impl Into<String>) -> Check {
    Check { id, label, state, detail: detail.into() }
}

/// "37.0.0" from adb's own words; its other lines name the folder it runs from.
fn adb_version(text: &str) -> Option<String> {
    let v = text.lines().find_map(|l| l.strip_prefix("Version "))?;
    let v: String = v.chars().take_while(|c| c.is_ascii_digit() || *c == '.').take(20).collect();
    (!v.is_empty()).then_some(v)
}

fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

async fn adb_checks(out: &mut Vec<Check>) {
    let Some(exe) = adb::locate_adb() else {
        out.push(check("adb", "adb", State::Fail, "not found"));
        return;
    };
    match adb::host(&exe, &["version"], Duration::from_secs(5)).await {
        Ok(text) => out.push(check("adb", "adb", State::Ok, adb_version(&text).unwrap_or_else(|| "found".into()))),
        _ => out.push(check("adb", "adb", State::Fail, "does not start")),
    }
    out.push(match adb::list_phones(&exe).await {
        Ok(p) => check("cable", "Phones on the cable", if p.is_empty() { State::Warn } else { State::Ok }, count(p.len(), "phone", "phones")),
        Err(_) => check("cable", "Phones on the cable", State::Fail, "adb gave no list"),
    });
}

pub async fn run() -> Vec<Check> {
    let mut out = Vec::new();
    adb_checks(&mut out).await;
    out.push(match scrcpy::locate() {
        Some(b) if b.genuine => check("scrcpy", "scrcpy", State::Ok, scrcpy::VERSION),
        Some(_) => check("scrcpy", "scrcpy", State::Fail, "its files were changed"),
        None => check("scrcpy", "scrcpy", State::Fail, "not found"),
    });
    out.push(match creds::phones() {
        Ok(p) => check("pairings", "Paired phones", if p.is_empty() { State::Warn } else { State::Ok }, count(p.len(), "phone", "phones")),
        Err(_) => check("pairings", "Paired phones", State::Fail, "Windows' credential store does not answer"),
    });
    out.push(match prefs::load() {
        Ok(_) => check("settings", "Settings", State::Ok, "readable"),
        Err(_) => check("settings", "Settings", State::Fail, "can't be read"),
    });
    let there = matches!(crate::ble::radio().await, crate::ble::Radio::On { .. });
    out.push(if there { check("bluetooth", "Bluetooth LE", State::Ok, "there") } else { check("bluetooth", "Bluetooth LE", State::Warn, "no adapter, or it is off") });
    let hello = tokio::task::spawn_blocking(hello::state).await.unwrap_or(hello::Hello::Unavailable);
    out.push(match hello {
        hello::Hello::Ready => check("hello", "Windows Hello", State::Ok, "set up"),
        _ => check("hello", "Windows Hello", State::Warn, "not set up"),
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_version_is_taken_from_adb() {
        let text = "Android Debug Bridge version 1.0.41\nVersion 37.0.0-14910828\nInstalled as C:\\Users\\someone\\adb.exe\nRunning on Windows 10.0.26300\n";
        assert_eq!(adb_version(text).as_deref(), Some("37.0.0"));
        assert_eq!(adb_version("Version C:\\Users\\someone"), None);
        assert_eq!((count(1, "phone", "phones"), count(0, "phone", "phones")), ("1 phone".into(), "0 phones".into()));
    }
}

//! The program as a script sees it. Nothing here needs, or touches, a phone or a pairing.

use std::process::{Command, Output, Stdio};

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_conduit-cli")).args(args).stdin(Stdio::null()).output().expect("starts")
}

#[test]
fn help_and_wrong_use() {
    let help = cli(&["--help"]);
    assert!(help.status.success() && String::from_utf8_lossy(&help.stdout).contains("send <file>"));
    let bad = cli(&["nope"]);
    assert_eq!((bad.status.code(), bad.stdout.is_empty(), bad.stderr.is_empty()), (Some(2), true, false));
    assert_eq!(cli(&["send", "Z:\\no such file"]).status.code(), Some(2));
}

#[test]
fn a_script_can_not_say_yes() {
    assert_ne!(cli(&["rm", "/sdcard/x"]).status.code(), Some(0));
    assert_ne!(cli(&["pair"]).status.code(), Some(0));
}

#[test]
fn doctor_is_json_and_names_nobody() {
    let out = cli(&["doctor", "--json"]);
    let text = String::from_utf8(out.stdout).expect("utf-8");
    let checks: serde_json::Value = serde_json::from_str(&text).expect("json");
    let ids: Vec<_> = checks.as_array().expect("list").iter().filter_map(|c| c["id"].as_str()).collect();
    assert!(["adb", "scrcpy", "pairings", "settings", "bluetooth", "hello"].iter().all(|i| ids.contains(i)), "{ids:?}");
    let user = std::env::var("USERNAME").unwrap_or_default();
    assert!(user.len() < 3 || !text.contains(&user));
    assert!(!text.contains(":\\\\"), "no paths");
}

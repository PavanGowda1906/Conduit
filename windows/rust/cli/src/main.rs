//! conduit-cli: a few things Conduit does, for a terminal or a script. Keeps no connection: each command connects, does its
//! work and ends. Writes what was asked for to the output and everything else to the error output; logs nothing.

mod args;

use args::{Command, Parsed, ENTRIES};
use conduit_host::{adb, creds, doctor, instance, names, prefs, received, scrcpy, shell};
use rust_lib_conduit_windows::api::types::{BridgeError, ErrorKind, RouteKind, TunnelState};
use rust_lib_conduit_windows::api::{client, device, discovery, files, pairing, system};
use serde_json::json;
use std::future::Future;
use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// The exit codes are part of what scripts rely on (README.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Code {
    Failed = 1,
    Usage = 2,
    NoPhone = 3,
    NoAdb = 4,
    NotAllowed = 5,
    Timeout = 6,
}

#[derive(Debug)]
struct Fail(Code, String);

fn fail<T>(code: Code, text: impl Into<String>) -> Result<T, Fail> {
    Err(Fail(code, text.into()))
}

fn code_of(k: ErrorKind) -> Code {
    match k {
        ErrorKind::NoClient | ErrorKind::NotConnected | ErrorKind::NeedsUsb | ErrorKind::Transport => Code::NoPhone,
        ErrorKind::AdbMissing => Code::NoAdb,
        ErrorKind::PermissionDenied | ErrorKind::PhoneRefused | ErrorKind::FocusRequired => Code::NotAllowed,
        ErrorKind::Timeout => Code::Timeout,
        ErrorKind::InvalidArgument => Code::Usage,
        _ => Code::Failed,
    }
}

impl From<BridgeError> for Fail {
    fn from(e: BridgeError) -> Self {
        let text = match e.kind {
            ErrorKind::NoClient => "No phone is paired. Use: conduit-cli pair".into(),
            ErrorKind::NotFound => "There is no such file or folder on the phone.".into(),
            ErrorKind::Conflict => "There is already something with that name.".into(),
            ErrorKind::FocusRequired => "The phone gives its clipboard only while Conduit is open on it. Open Conduit there and try again.".into(),
            _ => shown(&e.message),
        };
        Self(code_of(e.kind), text)
    }
}

/// Names from the phone could hold commands for the terminal, or turn the line around.
fn shown(s: &str) -> String {
    s.chars().filter(|c| !c.is_control() && !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).collect()
}

/// To the output; a reader that went away ("| more") is no reason to panic.
fn say(line: impl AsRef<str>) {
    let _ = writeln!(std::io::stdout(), "{}", line.as_ref());
}

fn note(line: impl AsRef<str>) {
    let _ = writeln!(std::io::stderr(), "{}", line.as_ref());
}

fn wait<T>(f: impl Future<Output = T>) -> Result<T, Fail> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build();
    rt.map(|rt| rt.block_on(f)).map_err(|_| Fail(Code::Failed, "Windows refused to start the work.".into()))
}

/// Only a person at the keyboard can say yes.
fn yes(question: &str) -> bool {
    if !std::io::stdin().is_terminal() {
        return false;
    }
    let _ = write!(std::io::stderr(), "{question} [y/N] ");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).is_ok() && matches!(line.trim(), "y" | "Y" | "yes")
}

fn app_must_not_run() -> Result<(), Fail> {
    if instance::app_runs() {
        return fail(Code::Failed, "Conduit is running and holds the connection to the phone. Quit it first (tray icon > Quit Conduit).");
    }
    Ok(())
}

/// Connects like the app does: cable first, then the network.
fn connect() -> Result<(), Fail> {
    app_must_not_run()?;
    if !pairing::start_saved_client()? {
        return Err(BridgeError::no_client().into());
    }
    let began = Instant::now();
    let mut searching = false;
    loop {
        if client::current_state() == TunnelState::Active {
            return Ok(());
        }
        // The phone's own "no" does not get better by waiting.
        if let Some(p) = system::connection_problem().filter(|p| matches!(p.problem, system::Problem::AuthRejected | system::Problem::PausedOnPhone | system::Problem::TurnedOffOnPhone)) {
            return fail(Code::NotAllowed, shown(&p.message));
        }
        if !searching && began.elapsed() > Duration::from_secs(3) {
            searching = true;
            let _ = discovery::start_discovery();
        }
        if began.elapsed() > Duration::from_secs(20) {
            return fail(Code::NoPhone, "The phone can't be reached, neither on the cable nor on the network.");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn status(as_json: bool) -> Result<(), Fail> {
    let paired = pairing::saved_phones()?.len();
    if instance::app_runs() {
        if as_json {
            say(json!({"app_running": true, "paired_phones": paired, "connected": null}).to_string());
        } else {
            say("Conduit is running; its window shows the connection.");
        }
        return Ok(());
    }
    let result = connect();
    let route = rust_lib_conduit_windows::api::client::current_route().map(|r| match r.kind {
        RouteKind::Usb => "usb",
        RouteKind::Wifi => "wifi",
        _ => "none",
    });
    let phone = system::phone_info();
    if as_json {
        say(json!({
            "app_running": false,
            "paired_phones": paired,
            "connected": result.is_ok(),
            "route": route.filter(|_| result.is_ok()),
            "phone_app": phone.as_ref().map(|p| &p.app_version),
            "android_sdk": phone.as_ref().map(|p| p.sdk_int),
        })
        .to_string());
    }
    result?;
    if !as_json {
        let how = if route == Some("usb") { "over the cable" } else { "over the network" };
        say(format!("Connected {how}."));
        if let Some(p) = phone {
            say(format!("{}, Android SDK {}, Conduit {}", shown(&p.model), p.sdk_int, shown(&p.app_version)));
        }
    }
    Ok(())
}

fn devices(as_json: bool) -> Result<(), Fail> {
    let phones = wait(pairing::list_usb_phones())??;
    if as_json {
        let all: Vec<_> = phones.iter().map(|p| json!({"model": p.model, "conduit_installed": p.has_companion})).collect();
        say(json!(all).to_string());
    } else {
        for p in &phones {
            say(format!("{}  {}", shown(&p.model), if p.has_companion { "has Conduit" } else { "without Conduit" }));
        }
    }
    if phones.is_empty() {
        return fail(Code::NoPhone, "No phone on the cable, or USB debugging is off.");
    }
    Ok(())
}

/// Nothing is saved or connected before the user compared the codes (docs/SECURITY-WINDOWS.md 3.5).
fn pair() -> Result<(), Fail> {
    const ATTEMPT: &str = "cli";
    app_must_not_run()?;
    if !std::io::stdin().is_terminal() {
        return fail(Code::Usage, "Pairing needs a person at the keyboard.");
    }
    note("On the phone: Conduit > Connect > \"Pair with a code\". Paste the link it shows here:");
    let mut line = Zeroizing::new(String::new());
    std::io::stdin().read_line(&mut line).map_err(|_| Fail(Code::Usage, "Nothing was pasted.".into()))?;
    let link = Zeroizing::new(line.trim().to_owned());
    let info = pairing::parse_pairing_code(link.to_string()).map_err(|_| Fail(Code::Usage, "That is not a pairing link of Conduit.".into()))?;
    note("A phone pairs with one computer at a time: if it is paired with another one, this PC takes its place.");
    if !yes(&format!("Pair with \"{}\"?", shown(&info.device_name))) {
        return fail(Code::Failed, "Nothing was paired.");
    }
    let held = wait(pairing::begin_link_pairing(ATTEMPT.into(), link.to_string(), None))??;
    note(format!("Security code: {}", shown(&held.sas_code)));
    if !yes("Does the phone show the same code?") {
        pairing::cancel_pairing(ATTEMPT.into());
        return fail(Code::Failed, "Nothing was saved on this PC. On the phone, open Conduit > Connect. If this PC is shown there, tap Unpair.");
    }
    let phone = wait(pairing::confirm_pairing(ATTEMPT.into()))??;
    say(format!("Paired with {}.", shown(&phone.name)));
    Ok(())
}

fn full(path: &str) -> Result<PathBuf, Fail> {
    std::path::absolute(path).map_err(|_| Fail(Code::Usage, format!("\"{}\" is not a path.", shown(path))))
}

fn send(list: Vec<String>, to: &str) -> Result<(), Fail> {
    let paths: Vec<PathBuf> = list.iter().map(|f| full(f)).collect::<Result<_, _>>()?;
    for p in &paths {
        if !p.is_file() {
            return fail(Code::Usage, format!("{} is not a file.", p.display()));
        }
    }
    if instance::app_runs() {
        if to != args::INBOX {
            return app_must_not_run();
        }
        return hand_to_app(&paths);
    }
    connect()?;
    // Its parents are there on every phone; "already there" is fine.
    if to == args::INBOX {
        let _ = wait(files::mkdir(to.into()))?;
    }
    for p in paths {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        wait(files::run_upload("cli".into(), p.to_string_lossy().into_owned(), format!("{}/{name}", to.trim_end_matches('/'))))?
            .map_err(|e| if e.kind == ErrorKind::Conflict { Fail(Code::Failed, format!("{name} is already on the phone; nothing was replaced.")) } else { e.into() })?;
        say(format!("sent {name}"));
    }
    Ok(())
}

/// The running app asks in its window, as for "Send to" in Explorer.
fn hand_to_app(paths: &[PathBuf]) -> Result<(), Fail> {
    let exe = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("conduit_windows.exe"))).filter(|e| e.is_file());
    let Some(exe) = exe else { return app_must_not_run() };
    let done = std::process::Command::new(exe).arg("--send-to").args(paths).status();
    if !done.is_ok_and(|s| s.success()) {
        return fail(Code::Failed, "Conduit did not take the files.");
    }
    note("Conduit is running: confirm in its window.");
    Ok(())
}

fn ls(path: &str, as_json: bool) -> Result<(), Fail> {
    connect()?;
    let mut all = Vec::new();
    loop {
        let page = wait(files::list_dir(path.into(), all.len() as u32, 200))??;
        let none = page.entries.is_empty();
        all.extend(page.entries);
        if !page.has_more || none {
            break;
        }
    }
    if as_json {
        let all: Vec<_> = all.iter().map(|f| json!({"name": f.name, "path": f.path, "folder": f.is_dir, "size": f.size, "modified_ms": f.mtime_ms})).collect();
        say(json!(all).to_string());
        return Ok(());
    }
    for f in all {
        let size = if f.is_dir { "folder".into() } else { f.size.to_string() };
        say(format!("{size:>14}  {}", shown(&f.name)));
    }
    Ok(())
}

/// Where a file of the phone goes: the name it has there, made safe for Windows, unless the user gave one.
fn place(from: &str, to: Option<&Path>) -> PathBuf {
    let name = || names::safe_file_name(from.rsplit('/').next().unwrap_or(""), "file");
    match to {
        Some(t) if t.is_dir() => t.join(name()),
        Some(t) => t.to_owned(),
        None => PathBuf::from(name()),
    }
}

fn get(from: &str, to: Option<&str>, force: bool) -> Result<(), Fail> {
    let to = to.map(full).transpose()?;
    let target = full(&place(from, to.as_deref()).to_string_lossy())?;
    if target.exists() && !force {
        return fail(Code::Failed, format!("{} is already there. --force replaces it.", target.display()));
    }
    connect()?;
    let n = wait(files::run_download("cli".into(), from.into(), target.to_string_lossy().into_owned()))??;
    say(format!("saved {} ({n} bytes)", target.display()));
    Ok(())
}

fn rm(path: &str, recursive: bool, sure: bool) -> Result<(), Fail> {
    if !sure && !yes(&format!("Delete \"{}\" on the phone for good?", shown(path))) {
        return fail(Code::Failed, "Nothing was deleted.");
    }
    connect()?;
    wait(files::delete(path.into(), recursive))??;
    say("deleted");
    Ok(())
}

fn clip_get() -> Result<(), Fail> {
    connect()?;
    let text = Zeroizing::new(wait(device::clip_get_text())??);
    // For a terminal without what could steer it; a file or program gets it as it is.
    if std::io::stdout().is_terminal() {
        for line in text.lines() {
            say(shown(line));
        }
    } else {
        let _ = std::io::stdout().write_all(text.as_bytes());
    }
    Ok(())
}

fn clip_set() -> Result<(), Fail> {
    const MOST: u64 = 256 * 1024;
    if std::io::stdin().is_terminal() {
        note("Type the text; end with Ctrl+Z and Enter.");
    }
    let mut text = Zeroizing::new(String::new());
    let read = std::io::stdin().take(MOST + 1).read_to_string(&mut text);
    if read.is_err() || text.len() as u64 > MOST {
        return fail(Code::Usage, "Only text (UTF-8) up to 256 KiB can be sent.");
    }
    connect()?;
    wait(device::clip_set_text(text.to_string()))??;
    note("The text is on the phone's clipboard.");
    Ok(())
}

fn mirror(record: bool) -> Result<(), Fail> {
    let Some(adb) = adb::locate_adb() else { return fail(Code::NoAdb, "adb was not found.") };
    let Some(bundle) = scrcpy::locate().filter(|b| b.genuine) else { return fail(Code::Failed, "scrcpy is missing or was changed. Install Conduit again.") };
    let Some(phone) = creds::load().map_err(|_| Fail(Code::Failed, "The pairing could not be read.".into()))? else { return Err(BridgeError::no_client().into()) };
    let record = record.then(|| received::free_recording("phone")).transpose().map_err(|_| Fail(Code::Failed, "The folder Videos\\Conduit can't be used.".into()))?;
    let file = record.clone();
    let end = wait(async {
        let serial = adb::paired_phone(&adb, phone.usb_serial.as_deref()).await.map_err(|e| match e {
            adb::AdbError::Timeout => Fail(Code::Timeout, "adb does not answer.".into()),
            _ => Fail(Code::NoPhone, "The paired phone is not on the USB cable.".into()),
        })?;
        let spec = scrcpy::Spec {
            serial,
            source: scrcpy::Source::Screen,
            max_size: None,
            bit_rate: None,
            max_fps: None,
            rotation: None,
            screen_off: false,
            stay_awake: true,
            show_touches: false,
            record,
            title: phone.device_name.clone(),
        };
        let run = scrcpy::start(&bundle, &adb, &spec).map_err(|e| Fail(Code::Failed, e.to_string()))?;
        Ok::<_, Fail>(run.finish(|| note("Close the phone's window to end.")).await)
    })??;
    match end {
        scrcpy::End::Closed => {}
        scrcpy::End::PhoneGone => return fail(Code::NoPhone, "The phone is gone."),
        scrcpy::End::NotAllowed => return fail(Code::NotAllowed, "The phone has not allowed USB debugging for this PC."),
        _ => return fail(Code::Failed, "scrcpy ended with an error."),
    }
    if let Some(f) = file.filter(|f| f.metadata().is_ok_and(|m| m.len() > 0)) {
        say(format!("saved {}", f.display()));
    }
    Ok(())
}

fn word(s: doctor::State) -> &'static str {
    match s {
        doctor::State::Ok => "ok",
        doctor::State::Warn => "warn",
        doctor::State::Fail => "fail",
    }
}

fn check(as_json: bool) -> Result<(), Fail> {
    let checks = wait(doctor::run())?;
    if as_json {
        let all: Vec<_> = checks.iter().map(|c| json!({"id": c.id, "state": word(c.state), "detail": c.detail})).collect();
        say(json!(all).to_string());
    } else {
        say(table(&checks));
    }
    let broken = |id: &str| checks.iter().any(|c| c.id == id && c.state == doctor::State::Fail);
    if broken("adb") {
        return fail(Code::NoAdb, "adb does not work.");
    }
    if checks.iter().any(|c| c.state == doctor::State::Fail) {
        return fail(Code::Failed, "Something does not work.");
    }
    Ok(())
}

fn table(checks: &[doctor::Check]) -> String {
    checks.iter().map(|c| format!("{:<5} {}: {}", word(c.state), c.label, c.detail)).collect::<Vec<_>>().join("\n")
}

/// What Conduit left outside its folder. Only what is ours, by name.
fn cleanup(data: bool) -> Result<(), Fail> {
    app_must_not_run()?;
    let mut ok = shell::startup::set(shell::startup::NAME, false);
    ok &= shell::explorer::set_send_to(false);
    // Fails when there is none.
    let _ = shell::explorer::set_jump_list(shell::APP_ID, Vec::new());
    if data {
        for id in creds::phones().unwrap_or_default() {
            ok &= creds::delete_phone(&id).is_ok();
        }
        ok &= creds::delete().is_ok();
        if let Some(dir) = prefs::app_dir().filter(|d| d.exists()) {
            ok &= std::fs::remove_dir_all(dir).is_ok();
        }
    }
    if ok { Ok(()) } else { fail(Code::Failed, "Not everything could be removed.") }
}

fn help(one: Option<&args::Entry>) {
    if let Some(e) = one {
        return say(format!("conduit-cli {}\n\n{}", e.usage, e.about));
    }
    say("Conduit from the command line. Only ever talks to your paired phone.\n");
    for e in ENTRIES {
        say(format!("  {}\n      {}", e.usage, e.about));
    }
    say("\nExit codes: 0 done, 1 failed, 2 wrong use, 3 no phone or not paired, 4 adb missing, 5 not allowed, 6 timeout.");
}

fn run(p: Parsed) -> Result<(), Fail> {
    match p.command {
        Command::Help(e) => help(e),
        Command::Version => say(format!("conduit-cli {}", option_env!("CONDUIT_VERSION").unwrap_or(env!("CARGO_PKG_VERSION")))),
        Command::Status => return status(p.json),
        Command::Devices => return devices(p.json),
        Command::Pair => return pair(),
        Command::Send { files, to } => return send(files, &to),
        Command::Ls { path } => return ls(&path, p.json),
        Command::Get { from, to, force } => return get(&from, to.as_deref(), force),
        Command::Rm { path, recursive, yes } => return rm(&path, recursive, yes),
        Command::ClipGet => return clip_get(),
        Command::ClipSet => return clip_set(),
        Command::Mirror { record } => return mirror(record),
        Command::Doctor => return check(p.json),
        Command::Diagnostics => {
            let checks = wait(doctor::run())?;
            say(format!("conduit-cli {}\n{}", env!("CARGO_PKG_VERSION"), table(&checks)));
        }
        Command::Cleanup { data } => return cleanup(data),
    }
    Ok(())
}

fn main() -> ExitCode {
    conduit_host::crash::opt_out_of_crash_reports();
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let result = args::parse(&args).map_err(|m| Fail(Code::Usage, m)).and_then(run);
    // Here, on a plain thread: the client owns a runtime.
    let _ = client::drop_client();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(Fail(code, text)) => {
            note(text);
            ExitCode::from(code as u8)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_phone_says_can_not_steer_the_terminal() {
        assert_eq!(shown("a\x1b[2Jb\u{202e}c\r\nd"), "a[2Jbcd");
    }

    #[test]
    fn errors_have_their_codes() {
        for (k, c) in [(ErrorKind::NoClient, 3), (ErrorKind::AdbMissing, 4), (ErrorKind::PermissionDenied, 5), (ErrorKind::Timeout, 6), (ErrorKind::Conflict, 1), (ErrorKind::InvalidArgument, 2)] {
            assert_eq!(Fail::from(BridgeError::new(k, "x")).0 as u8, c, "{k:?}");
        }
    }

    #[test]
    fn downloads_get_a_safe_name() {
        assert_eq!(place("/sdcard/a/CON.txt", None).to_string_lossy().eq_ignore_ascii_case("con.txt"), false);
        assert_eq!(place("/sdcard/a/b.txt", Some(Path::new("other.txt"))), PathBuf::from("other.txt"));
        assert_eq!(place("/sdcard/..\\x.txt", Some(&std::env::temp_dir())).parent(), std::env::temp_dir().parent().map(|_| std::env::temp_dir()).as_deref());
    }
}

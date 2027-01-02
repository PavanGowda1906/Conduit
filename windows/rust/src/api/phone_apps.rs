//! adb actions on the paired phone: Open on Phone, App Info, Uninstall, Install APK.
//! Only the paired phone (`adb::paired_phone`): the serial saved at pairing and no other; paired
//! over Wi-Fi, the only attached phone with Conduit. Never plain `adb`.

use super::types::{BridgeError, ErrorKind};
use crate::core::runtime;
use conduit_host::{adb, creds};
use std::path::PathBuf;
use std::time::Duration;

fn no_phone() -> BridgeError {
    BridgeError::new(ErrorKind::NeedsUsb, "This needs the phone on USB.")
}

async fn target() -> Result<(PathBuf, String), BridgeError> {
    let adb_path = adb::locate_adb().ok_or_else(|| BridgeError::new(ErrorKind::AdbMissing, "adb not found: install Android platform-tools"))?;
    let saved = creds::load().map_err(|e| BridgeError::platform(e.to_string()))?.and_then(|c| c.usb_serial);
    match adb::paired_phone(&adb_path, saved.as_deref()).await {
        Ok(serial) => Ok((adb_path, serial)),
        Err(adb::AdbError::NoPhone | adb::AdbError::InvalidSerial) => Err(no_phone()),
        Err(e) => Err(BridgeError::platform(e.to_string())),
    }
}

async fn exec(args: Vec<String>, timeout: Duration, check_error_lines: bool) -> Result<(), BridgeError> {
    runtime()?
        .spawn(async move {
            let (adb_path, serial) = target().await?;
            let refs: Vec<&str> = args.iter().map(String::as_str).collect();
            let (ok, out) = adb::run(&adb_path, &serial, &refs, timeout).await.map_err(|e| match e {
                adb::AdbError::Timeout => BridgeError::new(ErrorKind::Timeout, "The phone did not answer in time"),
                other => BridgeError::platform(other.to_string()),
            })?;
            if let Some(reason) = adb::failure_reason(&out) {
                return Err(BridgeError::platform(reason));
            }
            let lines: Vec<&str> = out.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
            if check_error_lines {
                if let Some(l) = lines.iter().find(|l| l.starts_with("Error") || l.contains("Exception")) {
                    return Err(BridgeError::platform(l.chars().take(160).collect::<String>()));
                }
            }
            if !ok {
                return Err(BridgeError::platform(lines.last().map(|l| l.chars().take(160).collect()).unwrap_or_else(|| "adb failed".to_string())));
            }
            Ok(())
        })
        .await
        .map_err(|e| BridgeError::platform(format!("task failed: {e}")))?
}

fn package(p: &str) -> Result<String, BridgeError> {
    if adb::is_valid_package(p) { Ok(p.to_string()) } else { Err(BridgeError::new(ErrorKind::InvalidArgument, "Invalid app identifier")) }
}

/// Launches the app's launcher activity on the phone.
pub async fn open_app_on_phone(pkg: String) -> Result<(), BridgeError> {
    let p = package(&pkg)?;
    exec(vec!["shell".into(), "monkey".into(), "-p".into(), p, "-c".into(), "android.intent.category.LAUNCHER".into(), "1".into()], Duration::from_secs(10), false).await
}

/// Opens Android's "App info" page for the app on the phone screen.
pub async fn open_app_info(pkg: String) -> Result<(), BridgeError> {
    let p = package(&pkg)?;
    exec(
        vec!["shell".into(), "am".into(), "start".into(), "-a".into(), "android.settings.APPLICATION_DETAILS_SETTINGS".into(), "-d".into(), format!("package:{p}")],
        Duration::from_secs(10),
        true,
    )
    .await
}

/// Force stops the app on the phone.
pub async fn stop_app(pkg: String) -> Result<(), BridgeError> {
    let p = package(&pkg)?;
    exec(vec!["shell".into(), "am".into(), "force-stop".into(), p], Duration::from_secs(10), true).await
}

/// Removes the app and its data. Refused for the Conduit companion.
pub async fn uninstall_app(pkg: String) -> Result<(), BridgeError> {
    let p = package(&pkg)?;
    if p == adb::COMPANION_PACKAGE {
        return Err(BridgeError::new(ErrorKind::InvalidArgument, "Conduit's phone companion can't be uninstalled from this PC."));
    }
    exec(vec!["uninstall".into(), p], Duration::from_secs(60), false).await
}

/// Installs or updates a local APK (`--streaming`: the file name never reaches a device shell).
pub async fn install_apk(path: String) -> Result<(), BridgeError> {
    if !adb::is_installable_apk(&path) {
        return Err(BridgeError::new(ErrorKind::InvalidArgument, "Choose an .apk file."));
    }
    exec(vec!["install".into(), "--streaming".into(), "-r".into(), path], Duration::from_secs(600), false).await
}

/// The paired phone's USB serial for scrcpy/adb launched from Dart (`-s <serial>`), or an error
/// when it is not attached (never another device).
pub async fn phone_serial() -> Result<String, BridgeError> {
    runtime()?
        .spawn(async { target().await.map(|(_, s)| s) })
        .await
        .map_err(|e| BridgeError::platform(format!("task failed: {e}")))?
}

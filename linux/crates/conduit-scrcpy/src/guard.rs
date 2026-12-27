//! The freeform settings guard (port of FreeformSettingsGuard.swift).
//!
//! Applies the global settings a PC Mode session needs ([`plan::TARGETS`]: freeform windows on,
//! forced desktop decorations off) and puts the phone's own values back afterwards. Before the
//! first write the original values are journaled per phone (`ro.serialno`) in a JSON file at a
//! path the caller passes (normally `$XDG_STATE_HOME/conduit/pc-mode-journal.json`). The journal
//! is replayed when PC Mode stops, after an unexpected exit, at quit, and on the next launch after
//! a crash. Settings that already have the needed value are never written and never journaled.
//! Quick Settings' Screen Off is journaled the same way, so the phone's display always comes back, and
//! so is adaptive brightness, which a brightness set from here turns off.
//!
//! The journal holds a hardware serial and two integers; it is written atomically with mode 0600.
//! Never assume a `settings put` worked: every write is read back.

use std::collections::{BTreeMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex as StdMutex, MutexGuard};

use conduit_adb::{Adb, Serial};
use tokio::sync::Mutex;

use crate::error::PhoneError;
use crate::pcmode::{plan, FreeformSettingsJournal, SettingValue, SettingsRestoreOutcome};
use crate::phone;
use crate::screen_power;
use crate::shell::{self, GlobalSetting, ShellCommand};

const NO_DISPLAY_COMMAND: &str = "this phone's Android has no command for it. It works while the Mirror is open.";

/// One guard per app, shared by PC Mode and the Screen Off quick action, so every journal update
/// is serialized through the same lock.
pub struct FreeformSettingsGuard {
    adb: Adb,
    journal_path: PathBuf,
    lock: Mutex<()>,
    /// Phones a session prepared (or is preparing) and has not put back.
    in_session: StdMutex<HashSet<Serial>>,
    /// The journal knows whether adaptive brightness was on, for this session.
    adaptive_noted: AtomicBool,
}

impl FreeformSettingsGuard {
    pub fn new(adb: Adb, journal_path: impl Into<PathBuf>) -> FreeformSettingsGuard {
        FreeformSettingsGuard {
            adb,
            journal_path: journal_path.into(),
            lock: Mutex::new(()),
            in_session: StdMutex::default(),
            adaptive_noted: AtomicBool::new(false),
        }
    }

    pub fn journal_path(&self) -> &Path {
        &self.journal_path
    }

    fn sessions(&self) -> MutexGuard<'_, HashSet<Serial>> {
        self.in_session.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Something is or may soon be journaled: an earlier session's journal, or a session whose
    /// first journal write is still on its way (so quitting right then waits for it).
    pub fn has_pending_restore(&self) -> bool {
        !self.sessions().is_empty() || !load_journals(&self.journal_path).is_empty()
    }

    /// Journals the originals, then writes the PC Mode values, confirming each by reading it back.
    /// Waits for a restore in progress. Every `prepare`, also a failed one, needs a [`restore`]
    /// when the session ends; until then [`recover`] leaves that phone alone.
    ///
    /// [`restore`]: Self::restore
    /// [`recover`]: Self::recover
    pub async fn prepare(&self, serial: &Serial) -> Result<(), PhoneError> {
        self.sessions().insert(serial.clone());
        let _held = self.lock.lock().await;
        let serial_no = phone::serial_no(&self.adb, serial).await?;
        let mut changes = Vec::new();
        let mut originals = BTreeMap::new();
        for (setting, target) in plan::TARGETS {
            let current = self.read(setting, serial).await?;
            if !plan::needs_change(current, target) {
                continue;
            }
            changes.push((setting, target));
            originals.insert(setting, current);
        }
        if changes.is_empty() {
            return Ok(());
        }
        // Written before the first change, so a crash right after a write can still be undone.
        let list = plan::adding(
            FreeformSettingsJournal::new(serial_no, originals),
            &load_journals(&self.journal_path),
        );
        save_journals(&self.journal_path, &list)?;
        for (setting, target) in changes {
            if !self
                .write(setting, SettingValue::Int(target), serial)
                .await?
            {
                return Err(PhoneError::NotApplied);
            }
        }
        Ok(())
    }

    /// Puts back the journaled values for the phone on `serial`, powering its display back on
    /// first when Screen Off left it off. The outcome is for the UI to show.
    pub async fn restore(&self, serial: &Serial) -> SettingsRestoreOutcome {
        let _held = self.lock.lock().await;
        self.sessions().remove(serial);
        self.restore_held(serial).await
    }

    /// [`restore`](Self::restore) for a journal an earlier session left. `None` when a session
    /// runs on that phone by now: putting the settings back would break it, and its own end
    /// restores them.
    pub async fn recover(&self, serial: &Serial) -> Option<SettingsRestoreOutcome> {
        let _held = self.lock.lock().await;
        if self.sessions().contains(serial) {
            return None;
        }
        Some(self.restore_held(serial).await)
    }

    async fn restore_held(&self, serial: &Serial) -> SettingsRestoreOutcome {
        self.adaptive_noted.store(false, Ordering::Relaxed);
        // Nothing was ever changed: there is nothing to say about a phone that does not answer.
        if load_journals(&self.journal_path).is_empty() {
            return SettingsRestoreOutcome::Clean;
        }
        let Ok(serial_no) = phone::serial_no(&self.adb, serial).await else {
            return SettingsRestoreOutcome::Unreachable;
        };
        let Some(journal) = load_journals(&self.journal_path)
            .into_iter()
            .find(|j| j.phone_serial_no == serial_no)
        else {
            return SettingsRestoreOutcome::Clean;
        };
        let mut display_off = false;
        if journal.display_powered_off {
            let lit = match screen_power::display_on(&self.adb, serial).await {
                // A phone without the command never went dark by it (Android 11).
                Err(e) if e.is_unknown_command() => Ok(()),
                r => r,
            };
            match lit {
                Ok(()) => {
                    let list = plan::clearing_display_powered_off(
                        &serial_no,
                        &load_journals(&self.journal_path),
                    );
                    if save_journals(&self.journal_path, &list).is_err() {
                        log::warn!(
                            "PC Mode journal could not be updated after the display came back on"
                        );
                    }
                }
                // The flag stays, so the next restore tries again; the settings are still put back.
                Err(_) => display_off = true,
            }
        }
        let mut left = journal.originals.len();
        if journal.adaptive_brightness_off {
            if phone::exec(&self.adb, serial, &shell::adaptive_brightness_on()).await.is_ok() {
                let list = plan::clearing_adaptive_brightness_off(&serial_no, &load_journals(&self.journal_path));
                if save_journals(&self.journal_path, &list).is_err() {
                    log::warn!("PC Mode journal could not be updated after adaptive brightness came back");
                }
            } else {
                left += 1;
            }
        }
        if journal.originals.is_empty() {
            return SettingsRestoreOutcome::make(true, display_off, left);
        }
        for (setting, original) in &journal.originals {
            match self.write(*setting, *original, serial).await {
                Ok(true) => left -= 1,
                Ok(false) | Err(_) => return SettingsRestoreOutcome::make(true, display_off, left),
            }
        }
        let list = plan::removing_originals(&serial_no, &load_journals(&self.journal_path));
        if save_journals(&self.journal_path, &list).is_err() {
            // The phone is restored; a stale journal only causes a harmless second restore.
            log::warn!("PC Mode journal could not be cleared");
        }
        SettingsRestoreOutcome::make(true, display_off, left)
    }

    /// Sets the phone's brightness by hand during a session. Adaptive brightness, which that turns off, is
    /// journaled before the first time; a restore that comes meanwhile waits, and after it nothing is set.
    pub async fn set_brightness(&self, serial: &Serial, level: u32) -> Result<(), PhoneError> {
        let command = shell::set_brightness(level)?;
        let _held = self.lock.lock().await;
        if self.sessions().is_empty() {
            return Ok(());
        }
        if !self.adaptive_noted.load(Ordering::Relaxed) {
            let mode = phone::exec(&self.adb, serial, &shell::adaptive_brightness_get()).await?;
            if mode.trim() == "1" {
                self.journal_adaptive(serial).await?;
            }
            self.adaptive_noted.store(true, Ordering::Relaxed);
        }
        let out = phone::exec(&self.adb, serial, &command).await?;
        // Somebody switched it on again on the phone meanwhile.
        if shell::adaptive_was_on(&out) {
            self.journal_adaptive(serial).await?;
        }
        Ok(())
    }

    async fn journal_adaptive(&self, serial: &Serial) -> Result<(), PhoneError> {
        let serial_no = phone::serial_no(&self.adb, serial).await?;
        let list = plan::marking_adaptive_brightness_off(&serial_no, &load_journals(&self.journal_path));
        save_journals(&self.journal_path, &list)
    }

    /// Journals that the display is off, then powers it off: a crash right after still gets it back
    /// on. A restore that comes meanwhile waits, and then sees the flag.
    pub async fn power_off_display(&self, serial: &Serial) -> Result<(), PhoneError> {
        let _held = self.lock.lock().await;
        let serial_no = phone::serial_no(&self.adb, serial).await?;
        let list =
            plan::marking_display_powered_off(&serial_no, &load_journals(&self.journal_path));
        save_journals(&self.journal_path, &list)?;
        match screen_power::display_off(&self.adb, serial).await {
            Err(e) if e.is_unknown_command() => {
                let list = plan::clearing_display_powered_off(&serial_no, &load_journals(&self.journal_path));
                save_journals(&self.journal_path, &list)?;
                Err(PhoneError::Failed(NO_DISPLAY_COMMAND.into()))
            }
            r => r,
        }
    }

    /// Powers the display on, then forgets the flag (and the journal when nothing else is pending).
    pub async fn power_on_display(&self, serial: &Serial) -> Result<(), PhoneError> {
        let _held = self.lock.lock().await;
        screen_power::display_on(&self.adb, serial).await?;
        let serial_no = phone::serial_no(&self.adb, serial).await?;
        let list =
            plan::clearing_display_powered_off(&serial_no, &load_journals(&self.journal_path));
        save_journals(&self.journal_path, &list)
    }

    /// Wakes a sleeping phone, best effort: leaving PC Mode never leaves the phone asleep (a
    /// double-tap or its power button). The display power command of the restore then waits until that
    /// wake has settled.
    pub async fn wake(&self, serial: &Serial) {
        screen_power::wake(&self.adb, serial).await;
    }

    /// Writes `value` and confirms it by reading it back; `false` when no write path stuck.
    async fn write(
        &self,
        setting: GlobalSetting,
        value: SettingValue,
        serial: &Serial,
    ) -> Result<bool, PhoneError> {
        for cmd in write_commands(setting, value)? {
            // A refused write path is not fatal: the next one may work (OriginOS 7).
            let _ = phone::exec(&self.adb, serial, &cmd).await;
            if self.read(setting, serial).await? == value {
                return Ok(true);
            }
        }
        Ok(false)
    }

    async fn read(
        &self,
        setting: GlobalSetting,
        serial: &Serial,
    ) -> Result<SettingValue, PhoneError> {
        let out = phone::exec(&self.adb, serial, &shell::get_global(setting)).await?;
        SettingValue::parse(&out).ok_or(PhoneError::UnexpectedValue)
    }
}

/// The ways to store `value`, tried in order until a read-back matches: `settings put`, then the
/// settings content provider for phones that ignore shell `put`.
pub fn write_commands(
    setting: GlobalSetting,
    value: SettingValue,
) -> Result<Vec<ShellCommand>, PhoneError> {
    Ok(match value {
        SettingValue::Unset => vec![shell::delete_global(setting)],
        SettingValue::Int(v) => vec![
            shell::put_global(setting, v)?,
            shell::insert_global(setting, v)?,
        ],
    })
}

/// The journals in `path`; a missing or unreadable file is an empty list.
pub fn load_journals(path: &Path) -> Vec<FreeformSettingsJournal> {
    match std::fs::read(path) {
        Ok(bytes) => plan::decode_journals(&bytes),
        Err(_) => Vec::new(),
    }
}

/// Writes the list atomically (temporary file, fsync, rename) with mode 0600; an empty list
/// removes the file. A failed write keeps the previous file, so recovery never loses what it knew.
pub fn save_journals(path: &Path, list: &[FreeformSettingsJournal]) -> Result<(), PhoneError> {
    if list.is_empty() {
        return match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        };
    }
    let data = plan::encode_journals(list)
        .map_err(|e| PhoneError::Failed(format!("journal encoding: {e}")))?;
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    create_private_dir(dir)?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("journal");
    let tmp = dir.join(format!(".{file_name}.tmp-{}", std::process::id()));
    let result = (|| -> std::io::Result<()> {
        let mut f = open_private(&tmp)?;
        f.write_all(&data)?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result.map_err(PhoneError::from)
}

fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

fn open_private(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn temp_dir(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("conduit-scrcpy-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn journal_file_round_trip() {
        let dir = temp_dir("journal");
        let path = dir.join("state").join("pc-mode-journal.json");
        assert!(load_journals(&path).is_empty());
        let mut originals = BTreeMap::new();
        originals.insert(GlobalSetting::EnableFreeformSupport, SettingValue::Int(0));
        let list = plan::adding(FreeformSettingsJournal::new("V2437X", originals), &[]);
        let list = plan::marking_display_powered_off("V2437X", &list);
        assert!(save_journals(&path, &list).is_ok());
        assert_eq!(load_journals(&path), list);
        let mode = std::fs::metadata(&path)
            .map(|m| m.permissions().mode() & 0o777)
            .unwrap_or(0);
        assert_eq!(mode, 0o600);
        let list = plan::removing_originals("V2437X", &list);
        let list = plan::clearing_display_powered_off("V2437X", &list);
        assert!(save_journals(&path, &list).is_ok());
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An adb whose phone answers `cmd display <verb> 0` from the file of that name, and logs it.
    fn display_rig(name: &str) -> (PathBuf, FreeformSettingsGuard, Serial) {
        let dir = temp_dir(name);
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("adb");
        let d = dir.display();
        let body = format!(
            r#"#!/bin/sh
[ "$1" = probe ] && exit 0
[ "$1 $2 $3" = "-s PHONE1 shell" ] || exit 9
case "$4" in
"getprop ro.serialno") echo HW1 ;;
"settings get system screen_brightness_mode") cat {d}/adaptive ;;
"set -- "*) echo brightness >> {d}/log; [ "$(cat {d}/adaptive)" = 1 ] && echo adaptive; echo 0 > {d}/adaptive ;;
"settings put system screen_brightness_mode 1;"*) cat {d}/adaptive-on 2>/dev/null; echo adaptive-on >> {d}/log ;;
*"cmd display "*) v=${{4##*cmd display }}; v=${{v% 0}}; echo "$v" >> {d}/log; cat "{d}/$v" 2>/dev/null; exit 0 ;;
*) echo "$4" >> {d}/log ;;
esac
"#
        );
        std::fs::write(&script, body).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        // Another test may fork while the script is still open for writing (ETXTBSY).
        while matches!(std::process::Command::new(&script).arg("probe").status(), Err(e) if e.raw_os_error() == Some(26)) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let guard = display_rig_guard(&dir);
        (dir, guard, Serial::parse("PHONE1").unwrap())
    }

    fn display_rig_guard(dir: &Path) -> FreeformSettingsGuard {
        let adb = Adb::new(conduit_adb::AdbPath::from_path(dir.join("adb")).unwrap());
        FreeformSettingsGuard::new(adb, dir.join("journal.json"))
    }

    fn log(dir: &Path) -> Vec<String> {
        let text = std::fs::read_to_string(dir.join("log")).unwrap_or_default();
        text.lines().map(str::to_owned).collect()
    }

    #[tokio::test]
    async fn only_a_phone_without_power_reset_gets_the_old_command() {
        let (dir, guard, phone) = display_rig("display-on");
        guard.power_off_display(&phone).await.unwrap();
        assert!(load_journals(guard.journal_path())[0].display_powered_off);
        // The wait's own refusal is not an old phone: nothing else is sent, and the flag stays.
        std::fs::write(dir.join("power-reset"), "Error: the phone screen is still changing\n").unwrap();
        assert!(matches!(guard.power_on_display(&phone).await, Err(PhoneError::Refused(_))));
        assert_eq!(log(&dir), ["power-off", "power-reset"]);
        assert!(guard.has_pending_restore());
        std::fs::write(dir.join("power-reset"), "Unknown command: power-reset\n").unwrap();
        guard.power_on_display(&phone).await.unwrap();
        assert_eq!(log(&dir)[2..], ["power-reset", "power-on"]);
        assert!(!guard.has_pending_restore());
        let _ = std::fs::remove_dir_all(&dir);
    }

    // Android 11 knows none of the display power commands: nothing was changed, so nothing is waited for.
    #[tokio::test]
    async fn a_phone_without_the_command_owes_nothing() {
        let (dir, guard, phone) = display_rig("display-unknown");
        for verb in ["power-off", "power-reset", "power-on"] {
            std::fs::write(dir.join(verb), format!("Unknown command: {verb}\n")).unwrap();
        }
        assert!(matches!(guard.power_off_display(&phone).await, Err(PhoneError::Failed(_))));
        assert!(!guard.has_pending_restore());
        // Left behind by an older Conduit.
        save_journals(guard.journal_path(), &plan::marking_display_powered_off("HW1", &[])).unwrap();
        assert!(guard.recover(&phone).await.is_some_and(|o| o.is_clean()));
        assert!(!guard.has_pending_restore());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_restore_that_comes_during_a_power_off_undoes_it() {
        let (dir, guard, phone) = display_rig("display-race");
        let (off, outcome) = tokio::join!(guard.power_off_display(&phone), guard.restore(&phone));
        assert!(off.is_ok() && outcome.is_clean());
        assert_eq!(log(&dir), ["power-off", "power-reset"]);
        assert!(!guard.has_pending_restore());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn adaptive_brightness_comes_back_also_after_a_crash() {
        let (dir, guard, phone) = display_rig("adaptive");
        let kept = |g: &FreeformSettingsGuard| load_journals(g.journal_path()).iter().any(|j| j.adaptive_brightness_off);
        guard.sessions().insert(phone.clone());
        std::fs::write(dir.join("adaptive"), "0\n").unwrap();
        guard.set_brightness(&phone, 40).await.unwrap();
        assert!(!kept(&guard), "it was off already");
        // Switched on again on the phone during the session.
        std::fs::write(dir.join("adaptive"), "1\n").unwrap();
        guard.set_brightness(&phone, 41).await.unwrap();
        assert!(kept(&guard));
        std::fs::remove_file(dir.join("log")).unwrap();
        drop(guard);
        let next = display_rig_guard(&dir);
        assert!(next.has_pending_restore());
        // The phone keeps it off: it stays to be done.
        std::fs::write(dir.join("adaptive-on"), "Error: adaptive brightness stayed off\n").unwrap();
        let r = next.recover(&phone).await;
        assert_eq!(r, Some(SettingsRestoreOutcome::Partial { display_still_off: false, settings_left: 1 }));
        std::fs::remove_file(dir.join("adaptive-on")).unwrap();
        assert_eq!(next.recover(&phone).await, Some(SettingsRestoreOutcome::Clean));
        assert_eq!(log(&dir), ["adaptive-on", "adaptive-on"]);
        assert!(!next.has_pending_restore());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_brightness_on_its_way_when_the_session_ends_leaves_nothing_behind() {
        let (dir, guard, phone) = display_rig("adaptive-race");
        guard.sessions().insert(phone.clone());
        std::fs::write(dir.join("adaptive"), "1\n").unwrap();
        let (set, outcome) = tokio::join!(guard.set_brightness(&phone, 40), guard.restore(&phone));
        assert!(set.is_ok() && outcome.is_clean());
        assert_eq!(log(&dir), ["brightness", "adaptive-on"]);
        guard.set_brightness(&phone, 90).await.unwrap();
        assert_eq!(log(&dir).len(), 2, "the phone has its own brightness back");
        assert!(!guard.has_pending_restore());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_paths() {
        let cmds = write_commands(GlobalSetting::EnableFreeformSupport, SettingValue::Int(1))
            .unwrap_or_default();
        assert_eq!(cmds.len(), 2);
        assert_eq!(
            cmds[0].render(),
            "settings put global enable_freeform_support 1"
        );
        let cmds = write_commands(GlobalSetting::EnableFreeformSupport, SettingValue::Unset)
            .unwrap_or_default();
        assert_eq!(
            cmds[0].render(),
            "settings delete global enable_freeform_support"
        );
    }
}

//! The last things done for the phone when the app quits, in the only order that works: whatever
//! streams ends first, then PC Mode's changes to the phone's settings are undone, and only then
//! does the way to the phone go. Over Wi-Fi that way is the ADB bridge, which runs through the
//! client: nothing may shut the client down before [`wind_down`] returned.

use conduit_adb::{Adb, Serial};
use conduit_ffi::ConduitClient;
use conduit_scrcpy::guard::FreeformSettingsGuard;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

/// How long each step may take. Each has its own time, so that a session that does not end
/// cannot use up the time of the restore.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub stop: Duration,
    pub restore: Duration,
    pub disconnect: Duration,
}

/// scrcpy gets five seconds until SIGKILL. Powering the display back on may first wait five seconds
/// for the phone's screen to settle.
pub const LIMITS: Limits =
    Limits { stop: Duration::from_secs(6), restore: Duration::from_secs(12), disconnect: Duration::from_secs(2) };

/// The bridge of this session, if any.
pub struct Bridge {
    pub adb: Option<Adb>,
    pub serial: Option<Serial>,
    pub client: Option<Arc<ConduitClient>>,
}

pub async fn wind_down(
    limits: Limits,
    stop: impl Future<Output = ()>,
    restore: Option<(Arc<FreeformSettingsGuard>, Serial)>,
    bridge: Bridge,
) {
    if tokio::time::timeout(limits.stop, stop).await.is_err() {
        log::warn!("quit: a phone session did not end in time");
    }
    if let Some((guard, serial)) = restore.filter(|(g, _)| g.has_pending_restore()) {
        match tokio::time::timeout(limits.restore, guard.restore(&serial)).await {
            Ok(outcome) => log::info!("PC Mode settings at quit: clean = {}", outcome.is_clean()),
            // The journal stays: the next start puts them back.
            Err(_) => log::warn!("PC Mode settings were not put back in time"),
        }
    }
    if let Some(c) = &bridge.client {
        let _ = c.set_adb_bridge_serial(None);
    }
    if let (Some(adb), Some(serial)) = (&bridge.adb, &bridge.serial) {
        let gone = conduit_scrcpy::wireless::disconnect_bridge(adb, serial);
        let _ = tokio::time::timeout(limits.disconnect, gone).await;
    }
    if let Some(c) = &bridge.client {
        c.stop_adb_bridge();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_scrcpy::guard::save_journals;
    use conduit_scrcpy::pcmode::{FreeformSettingsJournal, SettingValue};
    use conduit_scrcpy::shell::GlobalSetting;
    use std::collections::BTreeMap;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    const SERIAL: &str = "127.0.0.1:40123";

    /// An adb whose only phone is behind the bridge: once that is disconnected it is gone.
    fn fake_adb(dir: &Path) -> Adb {
        let script = dir.join("adb");
        let d = dir.display();
        let body = format!(
            r#"#!/bin/sh
[ "$1" = probe ] && exit 0
echo "$@" >> {d}/log
if [ "$1" = disconnect ]; then touch {d}/gone; exit 0; fi
[ -e {d}/gone ] && {{ echo "adb: device '{SERIAL}' not found" >&2; exit 1; }}
[ "$1 $2 $3" = "-s {SERIAL} shell" ] || exit 9
case "$4" in
*ro.serialno*) echo V2437X ;;
*get*) echo 0 ;;
esac
"#
        );
        std::fs::write(&script, body).expect("script");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("mode");
        // Another test may fork while the script is still open for writing (ETXTBSY).
        for _ in 0..200 {
            match std::process::Command::new(&script).arg("probe").status() {
                Err(e) if e.raw_os_error() == Some(26) => std::thread::sleep(Duration::from_millis(5)),
                _ => break,
            }
        }
        Adb::new(conduit_adb::AdbPath::from_path(&script).expect("adb"))
    }

    struct Rig {
        dir: PathBuf,
        adb: Adb,
        guard: Arc<FreeformSettingsGuard>,
        client: Arc<ConduitClient>,
    }

    fn rig(name: &str) -> Rig {
        let dir = std::env::temp_dir().join(format!("conduit-quit-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let adb = fake_adb(&dir);
        let journal = dir.join("journal.json");
        let originals = BTreeMap::from([(GlobalSetting::EnableFreeformSupport, SettingValue::Int(0))]);
        save_journals(&journal, &[FreeformSettingsJournal::new("V2437X", originals)]).expect("journal");
        let guard = Arc::new(FreeformSettingsGuard::new(adb.clone(), journal));
        assert!(guard.has_pending_restore());
        let client = ConduitClient::new(vec![7; 32], 1, None, None).expect("client");
        Rig { dir, adb, guard, client }
    }

    impl Rig {
        fn run(&self, limits: Limits, stop: impl Future<Output = ()>) -> Vec<String> {
            let serial = Serial::bridge(40123).expect("serial");
            let bridge = Bridge { adb: Some(self.adb.clone()), serial: Some(serial.clone()), client: Some(Arc::clone(&self.client)) };
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
            rt.block_on(wind_down(limits, stop, Some((Arc::clone(&self.guard), serial)), bridge));
            std::fs::read_to_string(self.dir.join("log")).expect("log").lines().map(str::to_owned).collect()
        }
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            self.client.shutdown();
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn settings_are_back_before_the_bridge_goes(r: &Rig, log: &[String]) {
        assert!(!r.guard.has_pending_restore(), "the phone keeps PC Mode's settings: {log:?}");
        let put = log.iter().position(|l| l.contains("settings put global enable_freeform_support 0")).expect("restored");
        let gone = log.iter().position(|l| l == &format!("disconnect {SERIAL}")).expect("disconnected");
        assert!(put < gone);
        assert_eq!(gone, log.len() - 1, "nothing asks for the phone afterwards");
    }

    #[test]
    fn over_the_bridge_the_settings_are_restored_first() {
        let r = rig("order");
        let (client, log_file) = (Arc::clone(&r.client), r.dir.join("log"));
        let log = r.run(LIMITS, async move {
            tokio::time::sleep(Duration::from_millis(30)).await;
            assert!(!client.is_shut_down(), "the sessions end through the client");
            assert!(!log_file.exists(), "nothing happens before they ended");
        });
        settings_are_back_before_the_bridge_goes(&r, &log);
    }

    /// Quitting stays bounded, and a session that hangs does not cost the phone its settings.
    #[test]
    fn a_session_that_does_not_end_still_leaves_time_for_the_restore() {
        let r = rig("hang");
        let limits = Limits { stop: Duration::from_millis(50), ..LIMITS };
        let log = r.run(limits, std::future::pending());
        settings_are_back_before_the_bridge_goes(&r, &log);
    }
}

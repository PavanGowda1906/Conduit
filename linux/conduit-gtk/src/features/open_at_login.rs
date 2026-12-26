//! Open at Login, decided once (port of `LoginItemPolicy` and `applyLoginItemOnLaunch`): the first start of an
//! installed Conduit writes the autostart entry, and from then on only the user's own choice counts.

use crate::ui::settings::{autostart_path, set_autostart, startup_file};
use crate::ui::Ctx;
use conduit_platform::settings::Settings;
use std::path::Path;

/// `Settings::extra` key (bool). Missing in a file of an older version: what that file says is the choice.
const KEY_DECIDED: &str = "autostart_decided";

/// Whether this start should write the entry.
fn should_register(already_decided: bool, registered: bool) -> bool {
    !already_decided && !registered
}

fn decided(s: &Settings) -> bool {
    s.extra.get(KEY_DECIDED).and_then(serde_json::Value::as_bool).unwrap_or(true)
}

/// Installed copies only: a build run from its source folder, or a download that is only being tried, must
/// not start with the desktop.
fn is_installed(file: &Path, home: Option<&Path>) -> bool {
    ["/usr", "/opt"].iter().any(|d| file.starts_with(d))
        || home.is_some_and(|h| [".local/bin", "Applications"].iter().any(|d| file.starts_with(h.join(d))))
}

/// The user's settings; with none saved yet, Open at Login is still to be decided.
pub fn load_settings() -> Settings {
    let first = Settings::path().is_ok_and(|p| !p.exists());
    let mut s = Settings::load();
    if first {
        s.extra.insert(KEY_DECIDED.to_owned(), false.into());
    }
    s
}

/// The user chose.
pub fn choose(s: &mut Settings, on: bool) {
    s.autostart = on;
    s.extra.insert(KEY_DECIDED.to_owned(), true.into());
}

/// Once, at the first start of an installed copy.
pub fn apply_at_start(ctx: &Ctx) {
    if decided(&ctx.settings.borrow()) || crate::design::demo::enabled() {
        return;
    }
    let ctx2 = ctx.clone();
    ctx.hub.spawn_blocking(
        || {
            let home = std::env::var_os("HOME").filter(|h| !h.is_empty());
            let file = startup_file().ok()?;
            if !is_installed(&file, home.as_deref().map(Path::new)) {
                return None;
            }
            let registered = autostart_path(std::env::var_os("XDG_CONFIG_HOME"), home).is_some_and(|p| p.exists());
            if should_register(false, registered) {
                if let Err(e) = set_autostart(true) {
                    log::warn!("autostart not set: {:?}", e.kind());
                    return Some(false);
                }
            }
            Some(true)
        },
        move |on| {
            if let Some(on) = on.filter(|_| !decided(&ctx2.settings.borrow())) {
                ctx2.update_settings(|s| choose(s, on));
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_entry_is_written_once_then_left_to_the_user() {
        assert!(should_register(false, false));
        assert!(!should_register(false, true));
        // The user turned it off: no later start turns it on again.
        assert!(!should_register(true, false));
    }

    #[test]
    fn saved_settings_are_a_choice() {
        let old = Settings::from_json(br#"{"autostart": false}"#).unwrap();
        assert!(decided(&old));
        let mut new = Settings::from_json(br#"{"autostart_decided": false}"#).unwrap();
        assert!(!decided(&new), "saved by a copy that is not installed");
        choose(&mut new, false);
        let again = Settings::from_json(&serde_json::to_vec(&new).unwrap()).unwrap();
        assert!(decided(&again) && !again.autostart);
    }

    #[test]
    fn only_installed_copies_start_with_the_desktop() {
        let home = Some(Path::new("/home/u"));
        for p in ["/usr/bin/conduit", "/opt/conduit/conduit", "/home/u/.local/bin/conduit", "/home/u/Applications/Conduit.AppImage"] {
            assert!(is_installed(Path::new(p), home), "{p}");
        }
        for p in ["/home/u/src/conduit/linux/target/release/conduit", "/home/u/Downloads/Conduit.AppImage", "/tmp/conduit", "/usrlocal/x"] {
            assert!(!is_installed(Path::new(p), home), "{p}");
        }
        assert!(!is_installed(Path::new("/home/u/.local/bin/conduit"), None));
    }
}

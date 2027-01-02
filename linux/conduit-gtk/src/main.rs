//! Conduit for Linux: the GTK4 + libadwaita app (binary `conduit`). See docs/linux/PLAN.md.
//!
//! Module map: `app` (application, startup, tray wiring), `client` (the core client hub and its
//! tokio runtime), `session` (connect / pair / unpair lifecycle), `state` (main-thread state and
//! change notification), `toasts` (phone alerts and in-app messages), `tray` (StatusNotifierItem),
//! `ui` (window and sections).
//!
//! Logging: `RUST_LOG` (default `info`). Logs carry state names and counts only, never phone
//! content or keys. Third-party crates that may log paths, names or packets (`fuser`, `mdns_sd`,
//! `zbus`, `ksni`) are capped at `warn` whatever `RUST_LOG` says.

mod app;
mod auto_pair;
mod phone_app_update;
mod behind_router;
mod by_bluetooth;
mod client;
mod design;
mod embed;
mod features;
mod mirror;
mod scrcpy_ui;
mod pcmode;
mod session;
mod shortcuts;
mod state;
mod theme;
mod toasts;
mod tray;
mod ui;
mod video;
mod wireless_video;

/// Crates whose debug output may carry file names, device names or D-Bus payloads.
const CAPPED_CRATES: &[&str] = &["fuser", "mdns_sd", "zbus", "ksni"];

/// `env_logger` with [`CAPPED_CRATES`] held at `warn` (a `RUST_LOG=fuser::x=debug` directive
/// cannot lift them: records are checked by target here, after `env_logger`'s own filter).
struct CappedLogger(env_logger::Logger);

fn capped(target: &str, level: log::Level) -> bool {
    level > log::Level::Warn
        && CAPPED_CRATES.iter().any(|c| target == *c || target.strip_prefix(c).is_some_and(|r| r.starts_with("::")))
}

impl log::Log for CappedLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        !capped(metadata.target(), metadata.level()) && self.0.enabled(metadata)
    }

    fn log(&self, record: &log::Record<'_>) {
        if !capped(record.target(), record.level()) {
            self.0.log(record);
        }
    }

    fn flush(&self) {
        self.0.flush();
    }
}

fn main() -> gtk::glib::ExitCode {
    if std::env::args().any(|a| a == "--design-gallery") {
        return design::gallery::run();
    }
    let logger = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).build();
    let max = logger.filter();
    if log::set_boxed_logger(Box::new(CappedLogger(logger))).is_ok() {
        log::set_max_level(max);
    }
    let code = app::run();
    video::stop_all();
    code
}

#[cfg(test)]
mod tests {
    use super::capped;
    use log::Level;

    #[test]
    fn noisy_crates_are_capped_at_warn() {
        for t in ["fuser", "fuser::session", "mdns_sd::service_daemon", "zbus::connection", "ksni"] {
            assert!(capped(t, Level::Info), "{t}");
            assert!(capped(t, Level::Debug), "{t}");
            assert!(!capped(t, Level::Warn), "{t}");
            assert!(!capped(t, Level::Error), "{t}");
        }
        for t in ["conduit", "conduit_fuse", "fuserx", "zbus_names", "zbusy::a"] {
            assert!(!capped(t, Level::Debug), "{t}");
        }
    }
}

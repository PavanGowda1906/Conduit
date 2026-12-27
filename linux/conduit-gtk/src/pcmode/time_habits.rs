//! How this desktop writes the time and which day its weeks start with, for PC Mode's clock and calendar.

use super::model::{Clock, WeekStart};
use gtk::prelude::*;
use gtk::{gio, glib};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

const GNOME: &str = "org.gnome.desktop.interface";
const FORMAT: &str = "clock-format";

/// This computer's clock with 12 or 24 hours, as the desktop shows it.
pub fn clock() -> Clock {
    Clock::System { hours_24: gnome_hours().unwrap_or_else(locale_hours) }
}

/// GNOME's own setting. Its schema is installed on most desktops and says "24h" there without anyone having
/// chosen that: it counts where GNOME shows its clock by it, or once somebody set it.
fn gnome_hours() -> Option<bool> {
    thread_local! {
        static SETTINGS: Option<gio::Settings> = {
            let schema = gio::SettingsSchemaSource::default().and_then(|s| s.lookup(GNOME, true));
            schema.filter(|s| s.has_key(FORMAT)).map(|_| gio::Settings::new(GNOME))
        };
    }
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    SETTINGS.with(|s| {
        let s = s.as_ref()?;
        (is_gnome(&desktop) || s.user_value(FORMAT).is_some()).then(|| s.string(FORMAT) != "12h")
    })
}

/// `desktop`: `XDG_CURRENT_DESKTOP`, names with colons between them.
fn is_gnome(desktop: &str) -> bool {
    desktop.split(':').any(|d| matches!(d.to_ascii_lowercase().as_str(), "gnome" | "unity" | "budgie"))
}

fn locale_hours() -> bool {
    static HOURS: OnceLock<bool> = OnceLock::new();
    *HOURS.get_or_init(|| {
        let one = glib::DateTime::from_utc(2024, 1, 1, 13, 0, 0.0).and_then(|t| t.format("%X"));
        one.map_or(true, |t| says_24(&t))
    })
}

/// `one`: one o'clock in the afternoon the way the locale writes it.
fn says_24(one: &str) -> bool {
    one.contains("13") || !one.contains('1')
}

/// The first day of the locale's week. Monday until the answer is there (a moment after the first call).
pub fn week_start() -> WeekStart {
    static START: OnceLock<Option<WeekStart>> = OnceLock::new();
    static ASKED: OnceLock<()> = OnceLock::new();
    ASKED.get_or_init(|| {
        // C libraries keep it from their callers: only this program of theirs tells.
        std::thread::spawn(|| {
            let ask = Command::new("locale").args(["first_weekday", "week-1stday"]).stdin(Stdio::null()).stderr(Stdio::null()).output();
            let _ = START.set(ask.ok().and_then(|o| parse_week(&String::from_utf8_lossy(&o.stdout))));
        });
    });
    START.get().copied().flatten().unwrap_or_default()
}

/// The answer of `locale first_weekday week-1stday`: the number of the first day, counted from the weekday of the
/// date in the second line.
fn parse_week(answer: &str) -> Option<WeekStart> {
    let mut lines = answer.lines().map(|l| l.trim().parse::<i32>().ok());
    let first = lines.next()??.checked_sub(1).filter(|d| (0..7).contains(d))?;
    let date = lines.next()??;
    let day = glib::DateTime::from_utc(date / 10_000, date / 100 % 100, date % 100, 12, 0, 0.0).ok()?;
    Some(WeekStart((day.day_of_week() - 1 + first) % 7 + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weeks_start_where_the_locale_says() {
        // The C library's answers for en_US, de_DE and ar_EG, and what else may come.
        assert_eq!(parse_week("1\n19971130\n"), Some(WeekStart(7)));
        assert_eq!(parse_week("2\n19971130\n"), Some(WeekStart(1)));
        assert_eq!(parse_week("7\n19971130\n"), Some(WeekStart(6)));
        assert_eq!(parse_week("1\n19971201\n"), Some(WeekStart(1)));
        for junk in ["", "1", "0\n19971130", "8\n19971130", "1\n0", "1\n19979999", "x\ny"] {
            assert_eq!(parse_week(junk), None, "{junk:?}");
        }
    }

    #[test]
    fn the_locale_tells_twelve_hours_from_twenty_four() {
        assert!(says_24("13:00:00") && says_24("13.00.00") && !says_24("01:00:00 PM") && !says_24("1:00:00 pm"));
        assert!(says_24(""), "nothing to go by");
    }

    #[test]
    fn only_gnome_and_its_relatives_show_the_clock_by_that_setting() {
        assert!(is_gnome("GNOME") && is_gnome("ubuntu:GNOME") && is_gnome("Budgie:GNOME"));
        assert!(!is_gnome("Hyprland") && !is_gnome("KDE") && !is_gnome(""));
    }
}

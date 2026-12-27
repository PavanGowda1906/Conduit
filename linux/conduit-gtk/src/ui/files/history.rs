//! Transfer History: what is copied now, then what this session copied, newest first. The core keeps that list, in
//! memory only.

use super::{hbox, vbox, Transfer};
use crate::design;
use crate::design::widgets::pixel::{PillButton, Role};
use crate::design::widgets::text;
use crate::features::policy;
use conduit_ffi::{TransferDirection, TransferItem, TransferState};
use gtk::prelude::*;
use std::path::PathBuf;

/// The file's name on the phone.
fn name(i: &TransferItem) -> &str {
    i.remote_path.trim_end_matches('/').rsplit('/').next().unwrap_or_default()
}

fn is_up(i: &TransferItem) -> bool {
    i.direction == TransferDirection::ToPhone
}

/// What just ended stands in both lists for a moment: the lasting one wins. Shares from the phone are only in the
/// first.
pub(super) fn still_moving(now: Vec<Transfer>, ended: &[TransferItem]) -> Vec<Transfer> {
    let kept = |t: &Transfer| ended.iter().any(|i| is_up(i) == t.up && name(i) == t.title);
    now.into_iter().filter(|t| t.state == TransferState::Running || !kept(t)).collect()
}

/// Stays the same while the row is in the list.
pub(super) fn key(i: &TransferItem) -> String {
    format!("{}:{}:{}:{}", i.timestamp_ms, is_up(i), i.remote_path, i.local_path)
}

/// What stands at the end of a row.
#[derive(Debug, PartialEq, Eq)]
enum End {
    /// "Reveal", for a file that is on this computer now.
    Reveal,
    Arrived,
    Failed,
}

fn end_of(i: &TransferItem) -> End {
    match (i.succeeded, i.direction) {
        (false, _) => End::Failed,
        (true, TransferDirection::ToMac) => End::Reveal,
        (true, TransferDirection::ToPhone) => End::Arrived,
    }
}

/// "To this computer · 2.9 MB", and why it failed.
fn lines(i: &TransferItem) -> (String, Option<String>) {
    let to = if is_up(i) { "To phone" } else { "To this computer" };
    let why = i.error.as_ref().filter(|e| !i.succeeded && !e.is_empty()).map(|e| format!("· {e}"));
    (format!("{to} · {}", policy::format_bytes(i.bytes)), why)
}

pub(super) fn row(i: &TransferItem, reveal: impl Fn(PathBuf) + 'static) -> gtk::Box {
    let root = hbox(12);
    root.add_css_class("px-row");
    let glyph = design::icon(if is_up(i) { "arrow_upward" } else { "arrow_downward" }, 18, false);
    glyph.add_css_class("px-ink-accent");
    root.append(&glyph);
    let col = vbox(3);
    col.set_valign(gtk::Align::Center);
    col.set_hexpand(true);
    let title = text(name(i), &["cg-row-title", "cg-ink", "fl-secret"]);
    title.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    col.append(&title);
    let (said, why) = lines(i);
    let under = hbox(6);
    under.append(&text(&said, &["cg-caption", "cg-numeric", "cg-ink-muted"]));
    if let Some(why) = why {
        let l = text(&why, &["cg-caption", "px-warn"]);
        l.set_ellipsize(gtk::pango::EllipsizeMode::End);
        l.set_tooltip_text(i.error.as_deref());
        under.append(&l);
    }
    col.append(&under);
    root.append(&col);
    match end_of(i) {
        End::Reveal => {
            let b = PillButton::new("folder_open", "Reveal", Role::Surface).button;
            b.set_valign(gtk::Align::Center);
            b.set_tooltip_text(Some("Show it in the file manager"));
            let path = PathBuf::from(&i.local_path);
            b.connect_clicked(move |_| reveal(path.clone()));
            root.append(&b);
        }
        End::Arrived => {
            let done = design::icon("check_circle", 18, true);
            done.add_css_class("px-ink-accent");
            root.append(&done);
        }
        End::Failed => {
            let failed = design::icon("error", 18, true);
            failed.add_css_class("px-warn");
            root.append(&failed);
        }
    }
    root
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(direction: TransferDirection, remote: &str, error: Option<&str>) -> TransferItem {
        TransferItem {
            direction,
            remote_path: remote.into(),
            local_path: "/home/me/Downloads/a.pdf".into(),
            bytes: if error.is_some() { 0 } else { 2_000_000 },
            timestamp_ms: 1,
            succeeded: error.is_none(),
            error: error.map(str::to_owned),
        }
    }

    fn moving(title: &str, up: bool, state: TransferState) -> Transfer {
        Transfer { key: title.into(), title: title.into(), up, part: 1.0, rate: String::new(), detail: String::new(), state, abort: None }
    }

    #[test]
    fn only_a_finished_download_can_be_revealed() {
        assert_eq!(end_of(&item(TransferDirection::ToMac, "/DCIM/a.pdf", None)), End::Reveal);
        assert_eq!(end_of(&item(TransferDirection::ToPhone, "/DCIM/a.pdf", None)), End::Arrived);
        assert_eq!(end_of(&item(TransferDirection::ToMac, "/DCIM/a.pdf", Some("gone"))), End::Failed);
    }

    #[test]
    fn a_row_names_the_file_the_way_the_size_and_the_reason() {
        let down = item(TransferDirection::ToMac, "/DCIM/a.pdf", None);
        assert_eq!(name(&down), "a.pdf");
        assert_eq!(lines(&down), (format!("To this computer · {}", policy::format_bytes(2_000_000)), None));
        let (said, why) = lines(&item(TransferDirection::ToPhone, "/DCIM/a.pdf", Some("the phone is full")));
        assert!(said.starts_with("To phone · "));
        assert_eq!(why.as_deref(), Some("· the phone is full"));
    }

    #[test]
    fn what_just_ended_is_listed_once() {
        let ended = [item(TransferDirection::ToMac, "/DCIM/a.pdf", None)];
        let now = vec![
            moving("a.pdf", false, TransferState::Done),
            // The same file again, and one of that name the other way.
            moving("a.pdf", false, TransferState::Running),
            moving("a.pdf", true, TransferState::Done),
            // A share from the phone is not in the lasting list.
            moving("b.jpg", false, TransferState::Done),
        ];
        let left: Vec<(String, bool)> = still_moving(now, &ended).into_iter().map(|t| (t.title, t.up)).collect();
        assert_eq!(left, [("a.pdf".to_owned(), false), ("a.pdf".to_owned(), true), ("b.jpg".to_owned(), false)]);
    }
}

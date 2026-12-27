//! What's New (the Mac app's `WhatsNewSheet.swift` and `WhatsNew.swift`): what an update brought, once by itself when
//! the window opens, later from Settings › About and the command search. The notes are one file for both apps,
//! `data/whatsnew.json`; a new `id` there makes them show again.

use crate::design::widgets::pixel::{self, PillButton, Role};
use crate::design::widgets::text;
use crate::shortcuts::{combo, ShortcutAction};
use crate::ui::Ctx;
use adw::prelude::*;
use gtk::glib;
use std::cell::Cell;
use std::time::Duration;

const FILE: &str = include_str!("../../data/whatsnew.json");
const WIDTH: i32 = 560;
/// The window stands before the notes lie on it.
const SETTLE: Duration = Duration::from_millis(700);

#[derive(Debug, PartialEq, Eq, serde::Deserialize)]
struct Item {
    icon: String,
    title: String,
    text: String,
    /// `mac` or `linux`; without it, both.
    only: Option<String>,
}

#[derive(serde::Deserialize)]
struct Notes {
    /// The day the notes were written, `2026.12.27`: later notes sort after earlier ones.
    id: String,
    items: Vec<Item>,
}

fn read(json: &str, search: &str) -> Option<Notes> {
    let mut notes: Notes = serde_json::from_str(json).ok().filter(|n: &Notes| is_id(&n.id))?;
    notes.items.retain(|i| i.only.as_deref().is_none_or(|o| o == "linux"));
    for i in &mut notes.items {
        for s in [&mut i.title, &mut i.text] {
            *s = s.replace("{computer}", "this computer").replace("{search}", search);
        }
    }
    Some(notes)
}

fn is_id(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.iter().map(|p| p.len()).eq([4, 2, 2]) && parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_digit()))
}

#[derive(Debug, PartialEq, Eq)]
enum Decision {
    Show,
    /// Nothing to tell, but the next update is one.
    Remember,
    Nothing,
}

/// `seen`: the id shown or remembered last. `new_install`: Conduit never had a phone here, so nothing is new. An
/// older app after a newer one says nothing either.
fn decide(current: &str, seen: Option<&str>, new_install: bool) -> Decision {
    match seen.filter(|s| is_id(s)) {
        Some(seen) if current > seen => Decision::Show,
        Some(_) => Decision::Nothing,
        None if new_install => Decision::Remember,
        None => Decision::Show,
    }
}

fn remember(ctx: &Ctx, id: String) {
    if ctx.settings.borrow().whats_new_seen.as_deref() != Some(&id) {
        ctx.update_settings(|s| s.whats_new_seen = Some(id));
    }
}

/// Called when the main window is built, before a first phone is paired: after an update the notes come up with it,
/// never with a start in the background.
pub fn offer(ctx: &Ctx, window: &adw::ApplicationWindow) {
    if crate::design::demo::enabled() || crate::design::snapshot::dir().is_some() {
        return;
    }
    let Some(notes) = read(FILE, "") else { return };
    let decision = {
        let s = ctx.settings.borrow();
        decide(&notes.id, s.whats_new_seen.as_deref(), s.phones.is_empty())
    };
    match decision {
        Decision::Nothing => {}
        Decision::Remember => remember(ctx, notes.id),
        Decision::Show => {
            let (ctx, due) = (ctx.clone(), Cell::new(true));
            window.connect_map(move |_| {
                if due.replace(false) {
                    let ctx = ctx.clone();
                    glib::timeout_add_local_once(SETTLE, move || present(&ctx));
                }
            });
        }
    }
}

pub fn present(ctx: &Ctx) {
    let keys = combo(ShortcutAction::OpenCommands).map_or_else(|| "Ctrl+K".to_owned(), |c| c.display());
    let Some(notes) = read(FILE, &keys) else { return };

    let dialog = adw::Dialog::new();
    dialog.set_title("What's New in Conduit");
    dialog.set_content_width(WIDTH);
    dialog.add_css_class("cg-phones-dialog");
    let bar = adw::ToolbarView::new();
    bar.set_top_bar_style(adw::ToolbarStyle::Flat);
    bar.add_top_bar(&adw::HeaderBar::new());

    let about = text("You can read this again in Settings › About Conduit.", &["cg-body", "cg-ink-muted"]);
    about.set_wrap(true);
    let list = pixel::group();
    for i in &notes.items {
        list.append(&pixel::row(&i.icon, &i.title, &i.text));
    }
    pixel::mark_ends(&list);
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(430)
        .child(&list)
        .build();
    let done = PillButton::new("", "Got it", Role::Primary).button;
    done.set_halign(gtk::Align::End);
    let weak = dialog.downgrade();
    done.connect_clicked(move |_| {
        if let Some(d) = weak.upgrade() {
            d.close();
        }
    });
    let body = gtk::Box::new(gtk::Orientation::Vertical, 16);
    for side in [gtk::Box::set_margin_start, gtk::Box::set_margin_end, gtk::Box::set_margin_bottom] {
        side(&body, 24);
    }
    body.append(&about);
    body.append(&scroll);
    body.append(&done);
    bar.set_content(Some(&body));
    dialog.set_child(Some(&bar));
    dialog.set_default_widget(Some(&done));
    dialog.set_focus(Some(&done));
    dialog.present(ctx.front_window().as_ref());
    remember(ctx, notes.id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::icon::fallback_name;

    #[test]
    fn the_notes_are_for_this_app() {
        let notes = read(FILE, "Ctrl+K").expect("whatsnew.json");
        assert!(notes.items.len() >= 5);
        assert!(notes.items.iter().any(|i| i.title == "The phone as a webcam"));
        for i in &notes.items {
            assert_ne!(i.only.as_deref(), Some("mac"), "{}", i.title);
            let words = format!("{} {}", i.title, i.text);
            assert!(!words.contains('{') && !words.contains("Mac") && !words.contains('⌘'), "{words}");
            assert!(i.text.ends_with('.') && i.text.chars().count() <= 160, "{words}");
            assert_ne!(fallback_name(&i.icon), "image-missing-symbolic", "{}", i.icon);
        }
        assert!(notes.items.iter().any(|i| i.text.contains("Ctrl+K")));
        assert!(read("{}", "").is_none() && read(r#"{"id":"soon","items":[]}"#, "").is_none());
    }

    #[test]
    fn it_shows_once_after_an_update_and_never_on_a_new_install() {
        assert_eq!(decide("2026.12.27", None, true), Decision::Remember);
        assert_eq!(decide("2026.12.27", None, false), Decision::Show);
        assert_eq!(decide("2026.12.27", Some("2026.12.27"), false), Decision::Nothing);
        assert_eq!(decide("2027.01.05", Some("2026.12.27"), true), Decision::Show);
        assert_eq!(decide("2026.12.27", Some("2027.01.05"), false), Decision::Nothing, "an older app");
        assert_eq!(decide("2026.12.27", Some("junk"), false), Decision::Show);
    }
}

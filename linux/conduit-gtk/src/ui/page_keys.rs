//! Focus Search and Refresh act on what is in front: the Settings window while it is, else the page the
//! main window shows (port of `ViewTarget` and of the two handlers in `ShortcutCoordinator.swift`).
//! A page says here what they do on it, and has no key of its own for them.

use crate::ui::{settings_window, Ctx, Section};
use gtk::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

type Hook = Rc<dyn Fn()>;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Search,
    Refresh,
}

thread_local!(static HOOKS: RefCell<HashMap<(&'static str, Key), Hook>> = RefCell::default());

/// `f` puts the keyboard into the search field of `page`.
pub fn on_search(page: Section, f: impl Fn() + 'static) {
    HOOKS.with(|h| h.borrow_mut().insert((page.id(), Key::Search), Rc::new(f)));
}

/// `f` loads `page` again.
pub fn on_refresh(page: Section, f: impl Fn() + 'static) {
    HOOKS.with(|h| h.borrow_mut().insert((page.id(), Key::Refresh), Rc::new(f)));
}

fn hook(page: Section, key: Key) -> Option<Hook> {
    HOOKS.with(|h| h.borrow().get(&(page.id(), key)).cloned())
}

/// What the two keys act on.
fn target(settings_in_front: bool, shown: Section) -> Section {
    if settings_in_front {
        Section::Settings
    } else {
        shown
    }
}

fn has_search(page: Section) -> bool {
    matches!(page, Section::Files | Section::Apps | Section::Alerts | Section::Settings)
}

#[derive(Debug, PartialEq, Eq)]
enum Reload {
    /// What the phone says about itself: network and permissions.
    Phone,
    /// The page's own list.
    Page,
    /// PC Mode's windows.
    PcMode,
    Nothing,
}

fn reload(page: Section, connected: bool, pc_mode: bool) -> Reload {
    match page {
        Section::Home | Section::Settings if connected => Reload::Phone,
        Section::Files => Reload::Page,
        Section::Apps if connected => Reload::Page,
        Section::Mirror | Section::PcMode if pc_mode => Reload::PcMode,
        _ => Reload::Nothing,
    }
}

fn in_front(ctx: &Ctx) -> Section {
    target(settings_window::existing().is_some_and(|w| w.is_active()), ctx.section())
}

fn beep(ctx: &Ctx) {
    if let Some(w) = ctx.front_window() {
        w.error_bell();
    }
}

/// Focus Search: the search field of what is in front takes the keyboard; a page without one beeps.
pub fn focus_search(ctx: &Ctx) {
    let page = in_front(ctx);
    if page != Section::Settings {
        if ctx.window().is_none() {
            ctx.app.activate();
        }
        if let Some(w) = ctx.window() {
            w.present();
            let _ = WidgetExt::activate_action(&w, "win.close-commands", None);
        }
    }
    match hook(page, Key::Search).filter(|_| has_search(page)) {
        Some(f) => f(),
        None => beep(ctx),
    }
}

/// Refresh Current View.
pub fn refresh(ctx: &Ctx) {
    let page = in_front(ctx);
    let pc_mode = crate::scrcpy_ui::existing().filter(|s| s.pcmode.is_active());
    match reload(page, ctx.state.with(|d| d.is_active()), pc_mode.is_some()) {
        Reload::Phone => crate::session::refresh_phone_info_now(ctx),
        Reload::Page => match hook(page, Key::Refresh) {
            Some(f) => f(),
            None => beep(ctx),
        },
        Reload::PcMode => {
            if let Some(s) = pc_mode {
                s.pcmode.refresh_soon();
            }
        }
        Reload::Nothing => beep(ctx),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_in_front_wins_over_the_page_behind_it() {
        assert_eq!(target(true, Section::Files), Section::Settings);
        assert_eq!(target(false, Section::Files), Section::Files);
        assert_eq!(target(false, Section::Apps), Section::Apps);
        for p in [Section::Settings, Section::Apps, Section::Files, Section::Alerts] {
            assert!(has_search(p), "{}", p.id());
        }
        for p in [Section::Home, Section::Mirror, Section::Activity] {
            assert!(!has_search(p), "{}", p.id());
        }
    }

    #[test]
    fn refresh_loads_what_is_shown() {
        assert_eq!(reload(Section::Home, true, false), Reload::Phone);
        assert_eq!(reload(Section::Home, false, false), Reload::Nothing);
        assert_eq!(reload(Section::Settings, true, true), Reload::Phone);
        assert_eq!(reload(Section::Files, false, false), Reload::Page);
        assert_eq!(reload(Section::Apps, true, false), Reload::Page);
        assert_eq!(reload(Section::Apps, false, false), Reload::Nothing);
        assert_eq!(reload(Section::Mirror, true, true), Reload::PcMode);
        assert_eq!(reload(Section::Mirror, true, false), Reload::Nothing);
        assert_eq!(reload(Section::Activity, true, true), Reload::Nothing);
    }

    #[test]
    fn one_hook_answers_per_page_and_key() {
        let hits: Rc<RefCell<Vec<&str>>> = Rc::default();
        let on = |name: &'static str| {
            let hits = Rc::clone(&hits);
            move || hits.borrow_mut().push(name)
        };
        on_search(Section::Files, on("old"));
        on_search(Section::Files, on("files"));
        on_search(Section::Apps, on("apps"));
        on_refresh(Section::Files, on("reload"));
        hook(Section::Files, Key::Search).expect("files")();
        assert_eq!(*hits.borrow(), ["files"]);
        hook(Section::Files, Key::Refresh).expect("reload")();
        assert_eq!(*hits.borrow(), ["files", "reload"]);
        assert!(hook(Section::Home, Key::Search).is_none());
    }
}

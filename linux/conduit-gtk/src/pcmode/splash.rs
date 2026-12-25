//! The start and stop screen: the wallpaper, what is happening, real progress. It covers the whole
//! window (the taskbar keeps its space below, so the display's size is right before it exists).
//! While the connection is being set up again the last picture stays visible behind it.

use super::model::{ShellAction, ShellModel, Splash, Stage};
use super::shell::Cx;
use super::style::{self, column, row};
use super::wallpaper::WallpaperView;
use gtk::glib;
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

/// Title and line for a stage.
pub fn words(stage: &Stage, phone: &str) -> (String, String) {
    let phone = if phone.trim().is_empty() { "your phone" } else { phone.trim() };
    match stage {
        Stage::Preparing => ("Starting PC Mode".into(), format!("Preparing {phone}")),
        Stage::CreatingDisplay => ("Starting PC Mode".into(), "Creating the desktop".into()),
        Stage::WaitingForPicture => ("Starting PC Mode".into(), "Waiting for the first picture".into()),
        Stage::Reconnecting => ("Reconnecting".into(), format!("The connection to {phone} was interrupted")),
        Stage::Restoring => ("Closing PC Mode".into(), format!("Putting back the settings of {phone}")),
        Stage::Failed(why) => ("PC Mode did not start".into(), why.clone()),
        Stage::Ended(why) => ("PC Mode ended".into(), why.clone()),
    }
}

pub struct SplashView {
    pub root: gtk::Overlay,
    wall: WallpaperView,
    title: gtk::Label,
    line: gtk::Label,
    bar: gtk::ProgressBar,
    cancel: gtk::Button,
    retry: gtk::Button,
    close: gtk::Button,
    shown: RefCell<Option<Splash>>,
    pulsing: Rc<Cell<bool>>,
}

impl SplashView {
    pub fn new(cx: &Cx) -> SplashView {
        let root = gtk::Overlay::new();
        root.add_css_class("pc-splash");
        let wall = WallpaperView::new(0.30);
        root.set_child(Some(&wall));

        let col = column(0);
        col.set_halign(gtk::Align::Center);
        col.set_valign(gtk::Align::Center);
        let title = gtk::Label::new(None);
        title.add_css_class("pc-splash-title");
        let line = gtk::Label::new(None);
        line.add_css_class("pc-splash-line");
        line.set_wrap(true);
        line.set_max_width_chars(52);
        line.set_justify(gtk::Justification::Center);
        line.set_margin_top(8);
        let bar = gtk::ProgressBar::new();
        bar.set_size_request(260, -1);
        bar.set_halign(gtk::Align::Center);
        bar.set_margin_top(28);
        bar.set_pulse_step(0.06);
        let buttons = row(10);
        buttons.set_halign(gtk::Align::Center);
        buttons.set_margin_top(28);
        let make = |text: &str, class: &str, act: ShellAction| {
            let b = style::button(&gtk::Label::new(Some(text)), text, &[class]);
            let cx = cx.clone();
            b.connect_clicked(move |_| cx.send(act.clone()));
            buttons.append(&b);
            b
        };
        let cancel = make("Cancel", "pc-quiet", ShellAction::Exit);
        let close = make("Close", "pc-quiet", ShellAction::Exit);
        let retry = make("Try again", "pc-solid", ShellAction::Retry);
        for w in [title.upcast_ref::<gtk::Widget>(), line.upcast_ref(), bar.upcast_ref(), buttons.upcast_ref()] {
            col.append(w);
        }
        root.add_overlay(&col);
        root.set_visible(false);
        SplashView { root, wall, title, line, bar, cancel, retry, close, shown: RefCell::default(), pulsing: Rc::default() }
    }

    /// `true` when the splash was just uncovered (the desktop is ready).
    pub fn update(&self, m: &ShellModel) -> bool {
        self.wall.show(m.wallpaper);
        if *self.shown.borrow() == m.splash {
            return false;
        }
        let was = self.shown.replace(m.splash.clone());
        let Some(s) = &m.splash else {
            self.pulsing.set(false);
            self.root.set_visible(false);
            return was.is_some();
        };
        let (title, line) = words(&s.stage, &m.phone);
        self.title.set_text(&title);
        self.line.set_text(&line);
        let failed = matches!(s.stage, Stage::Failed(_) | Stage::Ended(_));
        let over = s.stage == Stage::Reconnecting;
        self.wall.set_visible(!over);
        style::set_class(&self.root, "pc-splash-over", over);
        self.bar.set_visible(!failed);
        self.cancel.set_visible(!failed && s.stage != Stage::Restoring);
        self.retry.set_visible(failed);
        self.close.set_visible(failed);
        match s.progress {
            Some(p) if p.is_finite() => {
                self.pulsing.set(false);
                self.bar.set_fraction(p.clamp(0.0, 1.0));
            }
            _ if !failed => self.pulse(),
            _ => self.pulsing.set(false),
        }
        self.root.set_visible(true);
        if failed {
            self.retry.grab_focus();
        }
        false
    }

    fn pulse(&self) {
        if self.pulsing.replace(true) {
            return;
        }
        let on = Rc::downgrade(&self.pulsing);
        let bar = self.bar.downgrade();
        glib::timeout_add_local(Duration::from_millis(60), move || match (on.upgrade(), bar.upgrade()) {
            (Some(on), Some(bar)) if on.get() => {
                bar.pulse();
                glib::ControlFlow::Continue
            }
            _ => glib::ControlFlow::Break,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_name_the_phone_when_known() {
        assert_eq!(words(&Stage::Preparing, "Pixel").1, "Preparing Pixel");
        assert_eq!(words(&Stage::Restoring, "  ").1, "Putting back the settings of your phone");
        assert_eq!(words(&Stage::Failed("No cable".into()), "x").1, "No cable");
    }
}

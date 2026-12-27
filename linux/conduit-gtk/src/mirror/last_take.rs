//! "Last recording" under the camera's Record button (`lastRecordingStrip` of the Mac's
//! `CameraRecordingPanel.swift`): the file, how long and how big it is, Open, and Reveal.

use super::parts::{caption, row_line, well};
use crate::design::widgets::pixel::{PillButton, Role};
use crate::scrcpy_ui::recording::{seconds_of, RecordingCheck};
use crate::ui::Ctx;
use conduit_scrcpy::camera::{format_elapsed, format_live_size};
use gtk::prelude::*;
use gtk::{gio, pango};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// A finished camera recording. The name and folder are shown, never logged.
#[derive(Debug, Clone, PartialEq)]
pub struct LastTake {
    path: PathBuf,
    seconds: f64,
    bytes: u64,
}

impl LastTake {
    /// `watched`: how long it was recorded, for a file that doesn't tell. Reads the file: not on the main
    /// thread. `None` when there is nothing to open.
    pub fn of(path: &Path, check: RecordingCheck, watched: f64) -> Option<LastTake> {
        let (RecordingCheck::Complete { bytes } | RecordingCheck::Incomplete { bytes }) = check else { return None };
        let seconds = seconds_of(path).unwrap_or(watched);
        Some(LastTake { path: path.to_owned(), seconds, bytes })
    }

    pub fn seconds(&self) -> f64 {
        self.seconds
    }

    fn name(&self) -> String {
        self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }

    fn detail(&self) -> String {
        format!("{} · {}", format_elapsed(self.seconds), format_live_size(self.bytes))
    }

    pub(super) fn sample() -> LastTake {
        LastTake { path: "/home/sample/Conduit-Camera-2026-12-18-101010.mp4".into(), seconds: 83.0, bytes: 13_002_342 }
    }
}

fn open(ctx: &Ctx, take: &LastTake, reveal: bool) {
    let launcher = gtk::FileLauncher::new(Some(&gio::File::for_path(&take.path)));
    let (c, name) = (ctx.clone(), take.name());
    let done = move |r: Result<(), gtk::glib::Error>| {
        // Closing the choice of apps is no failure.
        if r.is_err_and(|e| !e.matches(gtk::DialogError::Dismissed)) {
            c.toast(&format!("{name} could not be opened. It may have been moved or deleted."));
        }
    };
    let window = ctx.window();
    if reveal {
        launcher.open_containing_folder(window.as_ref(), None::<&gio::Cancellable>, done);
    } else {
        launcher.launch(window.as_ref(), None::<&gio::Cancellable>, done);
    }
}

pub(super) struct LastTakeStrip {
    pub root: gtk::Box,
    name: gtk::Label,
    detail: gtk::Label,
    take: Rc<RefCell<Option<LastTake>>>,
}

impl LastTakeStrip {
    pub fn new(ctx: &Ctx) -> LastTakeStrip {
        let take: Rc<RefCell<Option<LastTake>>> = Rc::default();
        let (line, detail) = row_line("movie", "", " ");
        detail.add_css_class("cg-numeric");
        let name = gtk::Label::builder().xalign(0.0).ellipsize(pango::EllipsizeMode::Middle).build();
        name.add_css_class("cg-row-title");
        name.add_css_class("cg-ink");
        // In the place of the row's own title, under the small heading.
        if let Some(col) = detail.parent().and_downcast::<gtk::Box>() {
            if let Some(title) = col.first_child() {
                col.remove(&title);
            }
            col.set_hexpand(true);
            col.prepend(&name);
            col.prepend(&caption("Last recording"));
        }
        // Not of equal width: that would be too wide for a narrow window.
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        for (symbol, words, tip, role, reveal) in [
            ("play_arrow", "Open", "Open in the default video player", Role::Tonal, false),
            ("folder_open", "Reveal in folder", "Show it in the file manager", Role::Tonal, true),
        ] {
            let b = PillButton::new(symbol, words, role).button;
            b.set_tooltip_text(Some(tip));
            b.set_hexpand(true);
            let (ctx, take) = (ctx.clone(), Rc::clone(&take));
            b.connect_clicked(move |_| {
                let now = take.borrow().clone();
                if let Some(t) = now {
                    open(&ctx, &t, reveal);
                }
            });
            buttons.append(&b);
        }
        let root = well(&line);
        root.set_spacing(10);
        root.append(&buttons);
        root.set_visible(false);
        LastTakeStrip { root, name, detail, take }
    }

    pub fn set(&self, take: Option<LastTake>) {
        self.root.set_visible(take.is_some());
        if let Some(t) = &take {
            self.name.set_text(&t.name());
            self.detail.set_text(&t.detail());
        }
        *self.take.borrow_mut() = take;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_tells_the_name_the_length_and_the_size() {
        let path = Path::new("/nowhere/Conduit-Camera-2026-12-18-101010.mp4");
        let t = LastTake::of(path, RecordingCheck::Complete { bytes: 13_002_342 }, 83.4).expect("a take");
        assert_eq!((t.name().as_str(), t.detail().as_str()), ("Conduit-Camera-2026-12-18-101010.mp4", "01:23 · 12.4 MB"));
        // One that was cut short can still be opened; nothing recorded leaves nothing to open.
        assert!(LastTake::of(path, RecordingCheck::Incomplete { bytes: 5 }, 1.0).is_some());
        assert_eq!(LastTake::of(path, RecordingCheck::Empty, 1.0), None);
        assert_eq!(LastTake::of(path, RecordingCheck::Missing, 1.0), None);
    }
}

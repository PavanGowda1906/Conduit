//! Activity: what moved between the phone and this computer in this session, as in the Mac app
//! (`ActivityView.swift`). Oldest at the top, newest at the bottom: the newest entry is open with a
//! preview and its actions, the others are one line each and open on a click. In memory only.
//!
//! Names, links and texts are shown, never logged.

use crate::design::icon::sym;
use crate::design::widgets::pixel::{self, PageHead, PillButton, Role};
use crate::design::widgets::{set_accessible_label, text};
use crate::features::handoff::{Activity, ActivityEntry, Handoff};
use crate::features::{self, policy};
use crate::ui::Ctx;
use gtk::{gdk, glib, prelude::*};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

/// An entry's one line.
#[derive(Debug, PartialEq, Eq)]
pub struct Brief {
    pub symbol: &'static str,
    pub title: String,
    pub detail: String,
    pub failed: bool,
}

pub fn brief(what: &Activity) -> Brief {
    let b = |symbol, title: &str, detail: String| Brief { symbol, title: title.to_owned(), detail, failed: false };
    let file_name = |p: &std::path::Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match what {
        Activity::Screenshot(s) => {
            b("screenshot", "Screenshot from phone", format!("{} × {} · {}", s.width, s.height, policy::format_bytes(s.size_bytes)))
        }
        Activity::LinkIn(url) => b(sym::LINK, "Link from phone", policy::url_host(url)),
        Activity::LinkOut(url) => b(sym::LINK, "Link sent to phone", policy::url_host(url)),
        Activity::TextIn(t) => b(sym::CHAT, "Text from phone", t.split_whitespace().collect::<Vec<_>>().join(" ")),
        Activity::ClipboardIn { chars } => {
            b(sym::CLIPBOARD, "Phone clipboard copied", if *chars == 1 { "1 character".into() } else { format!("{chars} characters") })
        }
        Activity::FileOut { name } => b("arrow_upward", "File to phone", name.clone()),
        Activity::FilesIn { saved, total, failure, .. } => {
            let failed = saved.is_empty();
            let what = if *total == 1 { "File".to_owned() } else { format!("{total} files") };
            let names: Vec<String> = saved.iter().take(2).map(|p| file_name(p)).collect();
            let more = if saved.len() > 2 { format!(" +{}", saved.len() - 2) } else { String::new() };
            Brief {
                symbol: if failed { "error" } else { "arrow_downward" },
                title: if failed { "Transfer failed".into() } else { format!("{what} to this computer") },
                detail: if failed { failure.clone().unwrap_or_default() } else { format!("{}{more}", names.join(", ")) },
                failed,
            }
        }
    }
}

/// "now", "5 min ago".
pub fn when(now_ms: i64, then_ms: i64) -> String {
    match policy::relative_time(then_ms, now_ms).as_str() {
        "now" => "now".to_owned(),
        t => format!("{t} ago"),
    }
}

pub fn count_text(n: usize) -> String {
    if n == 1 { "1 event".to_owned() } else { format!("{n} events") }
}

struct Page {
    handoff: Rc<Handoff>,
    head: PageHead,
    clear: gtk::Button,
    empty: gtk::Box,
    scroll: gtk::ScrolledWindow,
    feed: gtk::Box,
    /// Older entries the user opened. The newest is always open.
    opened: RefCell<HashSet<u64>>,
    /// What the feed was built from.
    shown: RefCell<Vec<(u64, bool)>>,
    times: RefCell<Vec<(gtk::Label, i64)>>,
    pending: Cell<bool>,
}

pub fn build(ctx: &Ctx) -> gtk::Widget {
    let handoff = Rc::clone(&features::start(ctx).handoff);
    let head = PageHead::new("Activity", "Transfers, screenshots and handoffs from this session. Newest at the bottom.");
    let clear = PillButton::new(sym::DELETE, "Clear", Role::Tonal).button;
    head.actions.append(&clear);

    let empty = pixel::empty(
        "history",
        "Nothing yet",
        "Files you move, phone screenshots, and links or text you share between this computer and your phone show up here.",
    );
    empty.set_margin_bottom(crate::design::tokens::PAGE_BOTTOM);
    let feed = gtk::Box::new(gtk::Orientation::Vertical, 6);
    feed.set_margin_bottom(crate::design::tokens::PAGE_BOTTOM);
    let clamp = adw::Clamp::builder().maximum_size(760).tightening_threshold(760).child(&feed).build();
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&clamp));

    let root = gtk::Box::new(gtk::Orientation::Vertical, 16);
    root.set_margin_start(28);
    root.set_margin_end(28);
    root.set_margin_top(12);
    root.append(&head.root);
    root.append(&empty);
    root.append(&scroll);

    let page = Rc::new(Page {
        handoff,
        head,
        clear,
        empty,
        scroll,
        feed,
        opened: RefCell::default(),
        shown: RefCell::default(),
        times: RefCell::default(),
        pending: Cell::new(false),
    });
    let weak = Rc::downgrade(&page);
    page.clear.connect_clicked(move |_| {
        if let Some(p) = weak.upgrade() {
            p.opened.borrow_mut().clear();
            p.handoff.clear_activity();
        }
    });
    let weak = Rc::downgrade(&page);
    page.handoff.changed.add(move || {
        if let Some(p) = weak.upgrade() {
            p.schedule();
        }
    });
    let weak = Rc::downgrade(&page);
    root.connect_map(move |_| {
        if let Some(p) = weak.upgrade() {
            p.render();
        }
    });
    let weak = Rc::downgrade(&page);
    glib::timeout_add_seconds_local(30, move || match weak.upgrade() {
        Some(p) => {
            p.tell_time();
            glib::ControlFlow::Continue
        }
        None => glib::ControlFlow::Break,
    });
    let keep = Rc::clone(&page);
    root.connect_destroy(move |_| {
        let _ = &keep;
    });
    page.render();
    root.upcast()
}

impl Page {
    fn schedule(self: &Rc<Self>) {
        if self.pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(p) = weak.upgrade() {
                p.pending.set(false);
                p.render();
            }
        });
    }

    fn tell_time(&self) {
        let now = policy::now_ms();
        for (label, at) in &*self.times.borrow() {
            label.set_text(&when(now, *at));
        }
    }

    fn entries(&self) -> Vec<ActivityEntry> {
        let mut e = self.handoff.activity();
        if e.is_empty() && crate::design::demo::enabled() {
            e = samples();
        }
        e.reverse();
        e
    }

    fn render(self: &Rc<Self>) {
        let entries = self.entries();
        self.head.set_count(&count_text(entries.len()));
        self.clear.set_sensitive(!entries.is_empty());
        self.empty.set_visible(entries.is_empty());
        self.scroll.set_visible(!entries.is_empty());
        let newest = entries.last().map(|e| e.id);
        let opened = self.opened.borrow().clone();
        let look: Vec<(u64, bool)> =
            entries.iter().map(|e| (e.id, Some(e.id) == newest || opened.contains(&e.id))).collect();
        if *self.shown.borrow() == look {
            return self.tell_time();
        }
        let grew = self.shown.borrow().last().map(|l| l.0) != newest;
        while let Some(c) = self.feed.first_child() {
            self.feed.remove(&c);
        }
        self.times.borrow_mut().clear();
        for (e, (_, open)) in entries.iter().zip(&look) {
            let row = self.entry(e, *open, Some(e.id) == newest);
            self.feed.append(&row);
        }
        self.shown.replace(look);
        if grew {
            // Once the new entry has its height.
            let adj = self.scroll.vadjustment();
            glib::timeout_add_local_once(std::time::Duration::from_millis(60), move || {
                adj.set_value(adj.upper() - adj.page_size());
            });
        }
    }

    fn entry(self: &Rc<Self>, e: &ActivityEntry, open: bool, newest: bool) -> gtk::Box {
        let b = brief(&e.what);
        let root = gtk::Box::new(gtk::Orientation::Vertical, 12);
        root.add_css_class("px-entry");
        pixel::toggle_class(&root, "px-open", open);

        let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let (dot, _) = pixel::circle(b.symbol, 28, 15, true);
        dot.add_css_class(if b.failed { "px-failed" } else { "px-lit" });
        line.append(&dot);
        line.append(&text(&b.title, &["cg-row-title", "cg-ink"]));
        let detail = text(&b.detail, &["cg-label", "cg-ink-muted"]);
        detail.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        detail.set_hexpand(true);
        line.append(&detail);
        let at = text(&when(policy::now_ms(), e.at_ms), &["cg-caption", "cg-numeric", "cg-ink-muted"]);
        self.times.borrow_mut().push((at.clone(), e.at_ms));
        line.append(&at);

        if newest {
            root.append(&line);
        } else {
            line.append(&crate::design::icon(if open { "expand_less" } else { "expand_more" }, 16, false));
            let fold = gtk::Button::new();
            fold.add_css_class("px-fold");
            fold.set_child(Some(&line));
            fold.set_tooltip_text(Some(if open { "Click to fold" } else { "Click to open" }));
            set_accessible_label(&fold, &format!("{}, {}", b.title, b.detail), false);
            let (weak, id) = (Rc::downgrade(self), e.id);
            fold.connect_clicked(move |_| {
                let Some(p) = weak.upgrade() else { return };
                {
                    let mut o = p.opened.borrow_mut();
                    if !o.remove(&id) {
                        o.insert(id);
                    }
                }
                p.schedule();
            });
            root.append(&fold);
        }
        if open {
            root.append(&self.preview(e));
        }
        root
    }

    fn preview(&self, e: &ActivityEntry) -> gtk::Widget {
        let col = gtk::Box::new(gtk::Orientation::Vertical, 10);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let chip = |label: &str, primary: bool, f: Box<dyn Fn(&Rc<Handoff>)>| {
            let b = gtk::Button::with_label(label);
            b.add_css_class("px-chip");
            pixel::toggle_class(&b, "px-primary", primary);
            let h = Rc::clone(&self.handoff);
            b.connect_clicked(move |_| f(&h));
            buttons.append(&b);
        };
        let body = |s: &str, lines: i32| {
            let l = text(s, &["cg-body", "cg-ink"]);
            l.set_wrap(true);
            l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            l.set_lines(lines);
            l.set_ellipsize(gtk::pango::EllipsizeMode::End);
            l.set_selectable(true);
            l
        };
        let note = |s: &str| {
            let l = text(s, &["cg-label", "cg-ink-muted"]);
            l.set_wrap(true);
            l
        };
        match &e.what {
            Activity::Screenshot(s) => {
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 14);
                if let Ok(t) = gdk::Texture::from_bytes(&glib::Bytes::from(&s.preview_jpeg)) {
                    let (w, h) = (f64::from(t.width().max(1)), f64::from(t.height().max(1)));
                    let fit = (120.0 / w).min(180.0 / h);
                    let pic = gtk::Picture::for_paintable(&t);
                    pic.set_size_request((w * fit) as i32, (h * fit) as i32);
                    pic.set_can_shrink(true);
                    pic.set_valign(gtk::Align::Start);
                    pic.set_overflow(gtk::Overflow::Hidden);
                    pic.add_css_class("px-shot");
                    row.append(&pic);
                }
                let name = text(&s.name, &["cg-label", "cg-ink"]);
                name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
                col.append(&name);
                let (a, b) = (s.clone(), s.clone());
                chip("Copy", true, Box::new(move |h| h.copy_screenshot(&a)));
                chip("Save", false, Box::new(move |h| h.save_screenshot(&b)));
                col.append(&buttons);
                row.append(&col);
                return row.upcast();
            }
            Activity::LinkIn(url) | Activity::LinkOut(url) => {
                col.append(&body(url, 3));
                let (a, b) = (url.clone(), url.clone());
                chip("Open", true, Box::new(move |h| h.open_url(&a)));
                chip("Copy", false, Box::new(move |h| h.copy_text_from_activity(&b)));
            }
            Activity::TextIn(t) => {
                let l = body(t, 6);
                l.add_css_class("px-quote");
                col.append(&l);
                let a = t.clone();
                chip("Copy", true, Box::new(move |h| h.copy_text_from_activity(&a)));
            }
            Activity::ClipboardIn { chars } => {
                col.append(&note(&format!("{chars} characters from the phone were put on this computer's clipboard.")));
            }
            Activity::FileOut { name } => {
                col.append(&note(&format!("{name} is in Download/Conduit on the phone.")));
            }
            Activity::FilesIn { saved, total, failure, can_open } => {
                for p in saved.iter().take(4) {
                    let l = text(&p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), &["cg-label", "cg-ink"]);
                    l.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
                    col.append(&l);
                }
                if saved.len() > 4 {
                    col.append(&note(&format!("+{} more", saved.len() - 4)));
                }
                if let Some(f) = failure {
                    let l = note(&format!("{f} ({} of {total} arrived)", saved.len()));
                    l.add_css_class("px-warn");
                    col.append(&l);
                }
                if let Some(first) = saved.first().cloned() {
                    if saved.len() == 1 && *can_open {
                        let p = first.clone();
                        chip("Open", true, Box::new(move |h| h.open_local(&p, false)));
                    }
                    chip("Show in folder", saved.len() > 1 || !*can_open, Box::new(move |h| h.open_local(&first, true)));
                }
            }
        }
        if buttons.first_child().is_some() {
            col.append(&buttons);
        }
        col.upcast()
    }
}

/// Labelled samples for design runs.
fn samples() -> Vec<ActivityEntry> {
    let now = policy::now_ms();
    let e = |id, minutes: i64, what| ActivityEntry { id, at_ms: now - minutes * 60_000, what };
    vec![
        e(4, 0, Activity::LinkIn("https://example.com/sample/article".into())),
        e(3, 4, Activity::FileOut { name: "sample-notes.pdf".into() }),
        e(2, 12, Activity::ClipboardIn { chars: 42 }),
        e(1, 26, Activity::TextIn("Sample text shared from the phone.".into())),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_says_what_moved_and_where() {
        let line = |a| {
            let b = brief(&a);
            (b.title, b.detail, b.failed)
        };
        assert_eq!(line(Activity::LinkOut("https://example.com/a?b".into())), ("Link sent to phone".into(), "example.com".into(), false));
        assert_eq!(line(Activity::TextIn("one\ntwo".into())), ("Text from phone".into(), "one two".into(), false));
        assert_eq!(line(Activity::ClipboardIn { chars: 1 }).1, "1 character");
        let files = |n: usize, total| Activity::FilesIn {
            saved: (0..n).map(|i| format!("/x/f{i}.txt").into()).collect(),
            total,
            failure: (n < total).then(|| "The link dropped".to_owned()),
            can_open: true,
        };
        assert_eq!(line(files(1, 1)), ("File to this computer".into(), "f0.txt".into(), false));
        assert_eq!(line(files(3, 3)), ("3 files to this computer".into(), "f0.txt, f1.txt +1".into(), false));
        assert_eq!(line(files(0, 2)), ("Transfer failed".into(), "The link dropped".into(), true));
    }

    #[test]
    fn times_and_counts_read_plainly() {
        assert_eq!((when(5_000, 4_000), when(5 * 60_000, 0)), ("now".into(), "5 min ago".into()));
        assert_eq!((count_text(0), count_text(1), count_text(2)), ("0 events".into(), "1 event".into(), "2 events".into()));
    }
}

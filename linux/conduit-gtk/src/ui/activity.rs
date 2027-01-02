//! Activity: what moved between the phone and this computer in this session, as in the Mac app
//! (`ActivityView.swift`), newest first: the newest entry is open with a preview and its actions, the
//! others are one line each and open on a click. In memory only.
//!
//! Names, links and texts are shown, never logged.

use crate::design::icon::sym;
use crate::design::widgets::pixel::{self, PageHead, PillButton, Role};
use crate::design::widgets::{set_accessible_label, text};
use crate::features::handoff::{Activity, ActivityEntry, Handoff};
use crate::features::transfers::{self, words, Batch};
use crate::features::{self, policy};
use crate::ui::transfers::parts::{BatchView, SECRET};
use crate::ui::Ctx;
use gtk::{gdk, glib, prelude::*};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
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
    match what {
        Activity::Screenshot(s, _) => {
            let (symbol, title) = match policy::is_photo(&s.vfs_path) {
                true => ("photo_library", "Photo from phone"),
                false => ("screenshot", "Screenshot from phone"),
            };
            b(symbol, title, format!("{} × {} · {}", s.width, s.height, policy::format_bytes(s.size_bytes)))
        }
        Activity::LinkIn(url) => b(sym::LINK, "Link from phone", policy::url_host(url)),
        Activity::LinkOut(url) => b(sym::LINK, "Link sent to phone", policy::url_host(url)),
        Activity::TextIn(t) => b(sym::CHAT, "Text from phone", t.split_whitespace().collect::<Vec<_>>().join(" ")),
        Activity::ClipboardIn { chars } => {
            b(sym::CLIPBOARD, "Phone clipboard copied", if *chars == 1 { "1 character".into() } else { format!("{chars} characters") })
        }
        Activity::ScreenCopy { width, height, bytes } => {
            b("screenshot", "Phone screen copied", format!("{width} × {height} · {}", policy::format_bytes(*bytes)))
        }
        Activity::Transfer(t) => {
            let words::Line { symbol, title, detail, failed } = words::line(t);
            Brief { symbol, title, detail, failed }
        }
    }
}

/// The line shows a name, a link or a text: blurred under Privacy Blur.
fn detail_is_private(what: &Activity) -> bool {
    !matches!(what, Activity::Screenshot(..) | Activity::ClipboardIn { .. } | Activity::ScreenCopy { .. })
}

/// "now", "5 min ago".
pub fn when(now_ms: i64, then_ms: i64) -> String {
    match policy::relative_time(then_ms, now_ms).as_str() {
        "now" => "now".to_owned(),
        t => format!("{t} ago"),
    }
}

pub fn count_text(n: usize) -> String {
    match n {
        0 => String::new(),
        1 => "1 event".to_owned(),
        _ => format!("{n} events"),
    }
}

struct Live {
    title: gtk::Label,
    detail: gtk::Label,
    open: Option<BatchView>,
}

impl Live {
    fn set(&self, t: &Batch) {
        let l = words::line(t);
        self.title.set_text(&l.title);
        self.detail.set_text(&l.detail);
        if let Some(v) = &self.open {
            v.set(t);
        }
    }
}

/// Changes when an entry has to be built anew.
fn shape(what: &Activity) -> String {
    match what {
        Activity::Transfer(t) => format!("{}-{}", words::shape(t), transfers::is_private()),
        Activity::Screenshot(_, said) => format!("{said:?}-{}", transfers::is_private()),
        _ => transfers::is_private().to_string(),
    }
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
    shown: RefCell<Vec<(u64, bool, String)>>,
    /// Transfers that are up to date without being built anew.
    live: RefCell<HashMap<u64, Live>>,
    times: RefCell<Vec<(gtk::Label, i64)>>,
    pending: Cell<bool>,
}

pub fn build(ctx: &Ctx) -> gtk::Widget {
    let handoff = Rc::clone(&features::start(ctx).handoff);
    let head = PageHead::new("Activity", "Files, screenshots, links and texts since Conduit started.");
    let clear = PillButton::new("", "Clear", Role::Surface).button;
    head.actions.append(&clear);

    let empty = pixel::empty(
        "history",
        "Nothing yet",
        "Files you move, phone screenshots, and links or text you share between this computer and your phone show up here.",
    );
    let files = PillButton::new("", "Go to Files", Role::Tonal).button;
    files.set_halign(gtk::Align::Center);
    let c = ctx.clone();
    files.connect_clicked(move |_| c.navigate(crate::ui::Section::Files));
    empty.append(&files);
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
        live: RefCell::default(),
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
    for changes in [&page.handoff.changed, &page.handoff.progress] {
        let weak = Rc::downgrade(&page);
        changes.add(move || {
            if let Some(p) = weak.upgrade() {
                p.schedule();
            }
        });
    }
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
    let weak = Rc::downgrade(&page);
    crate::design::snapshot::scene(crate::ui::Section::Activity, "shot", move || {
        if let Some(p) = weak.upgrade() {
            p.opened.borrow_mut().insert(6);
            p.render();
        }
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
        e
    }

    fn render(self: &Rc<Self>) {
        let entries = self.entries();
        self.head.set_count(&count_text(entries.len()));
        self.clear.set_visible(!entries.is_empty());
        self.empty.set_visible(entries.is_empty());
        self.scroll.set_visible(!entries.is_empty());
        let newest = entries.first().map(|e| e.id);
        let opened = self.opened.borrow().clone();
        let look: Vec<(u64, bool, String)> =
            entries.iter().map(|e| (e.id, Some(e.id) == newest || opened.contains(&e.id), shape(&e.what))).collect();
        if *self.shown.borrow() == look {
            for e in &entries {
                if let (Activity::Transfer(t), Some(l)) = (&e.what, self.live.borrow().get(&e.id)) {
                    l.set(t);
                }
            }
            return self.tell_time();
        }
        // The newest one is new, or it grew (graph, files, buttons): show it.
        let grew = self.shown.borrow().first() != look.first();
        while let Some(c) = self.feed.first_child() {
            self.feed.remove(&c);
        }
        self.times.borrow_mut().clear();
        self.live.borrow_mut().clear();
        for (e, (_, open, _)) in entries.iter().zip(&look) {
            let row = self.entry(e, *open, Some(e.id) == newest);
            self.feed.append(&row);
        }
        self.shown.replace(look);
        if grew {
            self.scroll.vadjustment().set_value(0.0);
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
        let title = text(&b.title, &["cg-row-title", "cg-ink"]);
        line.append(&title);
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
        pixel::toggle_class(&detail, SECRET, transfers::is_private() && detail_is_private(&e.what));
        if let Activity::Transfer(t) = &e.what {
            let view = open.then(|| BatchView::new(&self.handoff, t));
            if let Some(v) = &view {
                root.append(&v.root);
            }
            self.live.borrow_mut().insert(e.id, Live { title, detail, open: view });
        } else if open {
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
            Activity::Screenshot(s, said) => {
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
                    pixel::toggle_class(&pic, SECRET, transfers::is_private());
                    row.append(&pic);
                }
                let name = text(&s.name, &["cg-label", "cg-ink"]);
                name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
                pixel::toggle_class(&name, SECRET, transfers::is_private());
                col.append(&name);
                // The result is said on the row, wherever the entry is by then.
                let id = e.id;
                let say = move |h: &Rc<Handoff>| {
                    h.say_on_entry(id, "Working…");
                    let h = Rc::downgrade(h);
                    move |words| {
                        if let Some(h) = h.upgrade() {
                            h.say_on_entry(id, words);
                        }
                    }
                };
                let (a, b) = (s.clone(), s.clone());
                chip("Copy", true, Box::new(move |h| h.copy_screenshot(&a, say(h))));
                chip("Save to desktop", false, Box::new(move |h| h.save_screenshot(&b, say(h))));
                col.append(&buttons);
                if let Some(words) = said {
                    col.append(&text(words, &["cg-caption", "cg-ink-muted"]));
                }
                row.append(&col);
                return row.upcast();
            }
            Activity::LinkIn(url) | Activity::LinkOut(url) => {
                let l = body(url, 3);
                pixel::toggle_class(&l, SECRET, transfers::is_private());
                col.append(&l);
                let (a, b) = (url.clone(), url.clone());
                chip("Open", true, Box::new(move |h| h.open_url(&a)));
                chip("Copy", false, Box::new(move |h| h.copy_text_from_activity(&b)));
            }
            Activity::TextIn(t) => {
                let l = body(t, 6);
                l.add_css_class("px-quote");
                pixel::toggle_class(&l, SECRET, transfers::is_private());
                col.append(&l);
                let a = t.clone();
                chip("Copy", true, Box::new(move |h| h.copy_text_from_activity(&a)));
            }
            Activity::ClipboardIn { chars } => {
                col.append(&note(&format!("{chars} characters from the phone were put on this computer's clipboard.")));
            }
            Activity::ScreenCopy { .. } => {
                col.append(&note("The picture was put on this computer's clipboard. Paste it where you need it."));
            }
            Activity::Transfer(_) => {}
        }
        if buttons.first_child().is_some() {
            col.append(&buttons);
        }
        col.upcast()
    }
}

fn sample_shot() -> conduit_ffi::ScreenshotInfo {
    let picture = crate::design::backdrop::procedural_scene(180, 400, 0.58, true, 11).texture();
    conduit_ffi::ScreenshotInfo {
        media_id: 0,
        vfs_path: "/Pictures/Screenshots/sample.png".into(),
        name: "Sample_screenshot_20261225_101500.png".into(),
        mime: "image/png".into(),
        size_bytes: 1_800_000,
        width: 1080,
        height: 2408,
        taken_ms: 0,
        preview_jpeg: picture.save_to_png_bytes().to_vec(),
    }
}

/// Labelled samples for design runs.
fn samples() -> Vec<ActivityEntry> {
    use crate::features::transfers::meter::Snapshot;
    use crate::features::transfers::monitor::{FileState, Row};
    let now = policy::now_ms();
    let e = |id, minutes: i64, what| ActivityEntry { id, at_ms: now - minutes * 60_000, what };
    let sent = |name: &str| Batch {
        files: vec![Row { file: Snapshot { id: 1, name: name.into(), incoming: false, total: 840_000, done: 840_000, waiting: false }, state: FileState::Done }],
        started_ms: 0,
        ended_ms: Some(900),
        ..Batch::default()
    };
    vec![
        e(5, 0, Activity::Transfer(Box::new(crate::ui::transfers::sample_batch()))),
        e(4, 2, Activity::LinkIn("https://example.com/sample/article".into())),
        e(6, 3, Activity::Screenshot(sample_shot(), Some("Saved to Desktop"))),
        e(3, 4, Activity::Transfer(Box::new(sent("Sample notes.pdf")))),
        e(2, 12, Activity::ClipboardIn { chars: 42 }),
        e(1, 26, Activity::TextIn("Sample text shared from the phone.".into())),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_says_what_moved_and_where() {
        let received = |files: &[&str], failure: Option<&str>| transfers::Receipt {
            files: files.iter().map(Into::into).collect(),
            total: 2,
            failure: failure.map(str::to_owned),
            can_open: true,
        };
        let line = |a| {
            let b = brief(&a);
            (b.title, b.detail, b.failed)
        };
        assert_eq!(line(Activity::LinkOut("https://example.com/a?b".into())), ("Link sent to phone".into(), "example.com".into(), false));
        assert_eq!(line(Activity::TextIn("one\ntwo".into())), ("Text from phone".into(), "one two".into(), false));
        assert_eq!(line(Activity::ClipboardIn { chars: 1 }).1, "1 character");
        let copy = Activity::ScreenCopy { width: 1080, height: 2408, bytes: 1_500_000 };
        assert!(line(copy).1.starts_with("1080 × 2408 · "));
        assert!(detail_is_private(&Activity::LinkIn("https://example.com".into())));
        assert!(!detail_is_private(&Activity::ClipboardIn { chars: 1 }));
        let t = Batch { ended_ms: Some(1), receipt: Some(received(&[], Some("The link dropped"))), ..Batch::default() };
        assert_eq!(line(Activity::Transfer(Box::new(t))), ("Transfer failed".into(), "The link dropped".into(), true));
    }

    #[test]
    fn times_and_counts_read_plainly() {
        assert_eq!((when(5_000, 4_000), when(5 * 60_000, 0)), ("now".into(), "5 min ago".into()));
        assert_eq!((count_text(0), count_text(1), count_text(2)), ("".into(), "1 event".into(), "2 events".into()));
    }
}

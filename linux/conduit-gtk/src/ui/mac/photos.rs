//! Photos: the phone's pictures and videos by day, its albums, and a viewer. Only what is on screen
//! has widgets and thumbnails; the list itself is [`crate::ui::phonefs::library`].

mod grid;

use super::files::look::Look;
use super::files::transfers::Transfers;
use super::files::{drag_files, drop_hint_for, drop_label, install_css, popup_at};
use super::offline::Offline;
use crate::design::mac::{button, empty, ic, small, Kind, MenuItem, Notice, NoticeKind, Page, Segmented, ToolGroup};
use crate::features::policy;
use crate::ui::alerts::Link;
use crate::ui::phonefs::library::{albums, count_text, days, is_video, step, Album, Day, Library, Shelf, Step, CAMERA};
use crate::ui::phonefs::*;
use crate::ui::Ctx;
use adw::prelude::*;
use conduit_ffi::FileItem;
use grid::{AlbumCell, Row, RowCell};
use gtk::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

type Item = Rc<FileItem>;

/// Least widths of a picture, small to large, and the one to start with.
const SIZES: [i32; 4] = [88, 132, 184, 256];
const START_SIZE: usize = 1;
/// Space between pictures, and around them in the list.
const GAP: i32 = 4;
const SIDE: i32 = 20;
/// Coming back to the page after this long reads the phone again.
const STALE_MS: i64 = 30_000;

/// Up to this width the toolbar has only what can be used now.
const TINY_PX: f64 = 519.0;

/// The words above the pictures.
const TABS: [&str; 4] = ["All", "Camera", "Videos", "Albums"];
const ALBUMS: usize = 3;

struct Photos {
    lib: Rc<Library>,
    page: Weak<Page>,
    was_live: Cell<bool>,
    tab: Cell<usize>,
    /// The open album.
    album: RefCell<Option<Album>>,
    /// What the list shows, newest first, and its days.
    shown: RefCell<Rc<Vec<Item>>>,
    days: RefCell<Rc<Vec<Day>>>,
    size: Cell<usize>,
    tiny: Cell<bool>,
    cols: Cell<usize>,
    picked: RefCell<HashSet<String>>,
    /// Where the keyboard is, and where a range starts.
    cursor: Cell<Option<usize>>,
    anchor: Cell<usize>,
    /// A press on a picked one: letting go picks it alone.
    release: Cell<bool>,

    rows: RefCell<Vec<Row>>,
    store: gio::ListStore,
    cells: RefCell<HashMap<gtk::ListItem, Rc<RowCell>>>,
    covers: RefCell<Vec<Album>>,
    cover_store: gio::ListStore,

    whole: gtk::Stack,
    offline: Offline,
    strip: gtk::Box,
    tabs: Rc<Segmented>,
    count: gtk::Label,
    stack: gtk::Stack,
    scroll: gtk::ScrolledWindow,
    list: gtk::ListView,
    status: gtk::Box,
    stale: Notice,
    viewer: Rc<Look>,
    back: gtk::Box,
    zoom: ToolGroup,
    smaller: gtk::Button,
    larger: gtk::Button,
    acts: ToolGroup,
    open_btn: gtk::Button,
    save_btn: gtk::Button,
    delete_btn: gtk::Button,
}

/// How many pictures of at least `least` fit in `width` (pure).
fn columns_in(width: i32, least: i32) -> usize {
    usize::try_from((width - 2 * SIDE + GAP) / (least + GAP)).unwrap_or(0).clamp(2, 24)
}

/// The list's rows: a head per day, then its pictures `cols` at a time (pure).
fn rows_of(items: &[Item], days: &[Day], cols: usize) -> Vec<Row> {
    let mut out = Vec::new();
    for d in days {
        let day = &items[d.start..d.start + d.len];
        out.push(Row::Day { title: d.title.clone(), first: day.first().map(|i| i.path.clone()).unwrap_or_default(), len: d.len });
        out.extend(day.chunks(cols.max(1)).map(|c| Row::Tiles(c.to_vec())));
    }
    out
}

/// The row of the picture `at` (pure).
fn row_at(days: &[Day], cols: usize, at: usize) -> Option<u32> {
    let mut row = 0;
    for d in days {
        if at >= d.start && at < d.start + d.len {
            return u32::try_from(row + 1 + (at - d.start) / cols.max(1)).ok();
        }
        row += 1 + d.len.div_ceil(cols.max(1));
    }
    None
}

pub fn build(ctx: &Ctx) -> Rc<Page> {
    install_css();
    let ops = Ops::shared(ctx);
    let lib = Library::new(&ops);

    let root = gtk::Overlay::new();
    root.add_css_class("mf-page");
    let line = drop_label();
    let hint = drop_hint_for(&line, &root);

    let tabs = Segmented::new(&TABS, 0);
    let count = small("");
    count.add_css_class("mac-tnum");
    count.set_ellipsize(gtk::pango::EllipsizeMode::End);
    count.set_hexpand(true);
    count.set_xalign(1.0);
    let strip = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    strip.add_css_class("mp-strip");
    strip.append(&tabs.root);
    strip.append(&count);

    let store = gio::ListStore::new::<glib::BoxedAnyObject>();
    let list = gtk::ListView::new(Some(gtk::NoSelection::new(Some(store.clone()))), None::<gtk::SignalListItemFactory>);
    list.add_css_class("mp-days");
    let scroll = gtk::ScrolledWindow::new();
    scroll.add_css_class("mac-scroll");
    scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
    scroll.set_child(Some(&list));
    scroll.set_focusable(true);
    scroll.set_vexpand(true);
    crate::design::widgets::set_accessible_label(&scroll, "Photos by day", false);

    let cover_store = gio::ListStore::new::<glib::BoxedAnyObject>();
    let covers = gtk::GridView::new(Some(gtk::NoSelection::new(Some(cover_store.clone()))), None::<gtk::SignalListItemFactory>);
    covers.add_css_class("mp-albums");
    covers.set_min_columns(2);
    covers.set_max_columns(12);
    covers.set_single_click_activate(true);
    let covers_scroll = gtk::ScrolledWindow::new();
    covers_scroll.add_css_class("mac-scroll");
    covers_scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
    covers_scroll.set_child(Some(&covers));

    let status = gtk::Box::new(gtk::Orientation::Vertical, 0);
    status.set_valign(gtk::Align::Center);
    let spinner = gtk::Spinner::new();
    spinner.add_css_class("mac-spin");
    spinner.set_size_request(22, 22);
    spinner.set_halign(gtk::Align::Center);
    spinner.set_valign(gtk::Align::Center);
    spinner.connect_map(|s| s.start());
    spinner.connect_unmap(|s| s.stop());
    let stack = gtk::Stack::new();
    stack.set_vexpand(true);
    stack.set_hhomogeneous(false);
    stack.set_vhomogeneous(false);
    stack.add_named(&scroll, Some("days"));
    stack.add_named(&covers_scroll, Some("albums"));
    stack.add_named(&status, Some("status"));
    stack.add_named(&spinner, Some("loading"));

    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.append(&strip);
    col.append(&stack);
    let offline = Offline::new(ctx, ic::PHOTO, "photos");
    offline.root.set_visible(true);
    let whole = gtk::Stack::new();
    whole.set_hhomogeneous(false);
    whole.set_vhomogeneous(false);
    whole.add_named(&col, Some("photos"));
    whole.add_named(&offline.root, Some("offline"));
    let viewer = Look::new(&ops, true);
    root.set_child(Some(&whole));
    root.add_overlay(&viewer.root);
    root.add_overlay(&line);

    let bin = adw::BreakpointBin::new();
    bin.set_size_request(300, 260);
    bin.set_child(Some(&root));
    let page = Page::fill("Photos", &bin, true);
    let slot: Rc<RefCell<Weak<Photos>>> = Rc::new(RefCell::new(Weak::new()));
    let me = {
        let slot = Rc::clone(&slot);
        move || slot.borrow().upgrade()
    };
    let run = |f: fn(&Rc<Photos>)| {
        let m = me.clone();
        move || {
            if let Some(p) = m() {
                f(&p);
            }
        }
    };
    let back_group = ToolGroup::new();
    back_group.button(ic::BACK, "Back (Escape)", run(Photos::leave));
    let back = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    back.append(&back_group.root);
    let zoom = ToolGroup::new();
    let smaller = zoom.button(ic::MINUS, "Smaller pictures (Ctrl+-)", run(|p| p.resize(-1)));
    let larger = zoom.button(ic::PLUS, "Larger pictures (Ctrl++)", run(|p| p.resize(1)));
    let acts = ToolGroup::new();
    let open_btn = acts.button(ic::POP_OUT, "Open in your photo app", run(Photos::open));
    let save_btn = acts.button(ic::DOWNLOAD, "Save to Downloads/Conduit (Ctrl+S)", run(Photos::save));
    let delete_btn = acts.button(ic::TRASH, "Delete from the phone (Delete)", run(Photos::delete));
    page.add_group(&zoom);
    page.add_group(&acts);
    let transfers = Transfers::new(&ops);
    page.add_group(&transfers.group);
    let stale = Notice::new(run(|p| p.lib.load()));
    stale.root.set_margin_bottom(8);
    page.add_top(&stale.root);

    let photos = Rc::new(Photos {
        lib: Rc::clone(&lib),
        page: Rc::downgrade(&page),
        was_live: Cell::new(ops.live()),
        tab: Cell::new(0),
        album: RefCell::new(None),
        shown: RefCell::default(),
        days: RefCell::default(),
        size: Cell::new(START_SIZE),
        tiny: Cell::new(false),
        cols: Cell::new(6),
        picked: RefCell::default(),
        cursor: Cell::new(None),
        anchor: Cell::new(0),
        release: Cell::new(false),
        rows: RefCell::default(),
        store,
        cells: RefCell::default(),
        covers: RefCell::default(),
        cover_store,
        whole,
        offline,
        strip,
        tabs: Rc::clone(&tabs),
        count,
        stack,
        scroll: scroll.clone(),
        list: list.clone(),
        status,
        stale,
        viewer: Rc::clone(&viewer),
        back,
        zoom,
        smaller,
        larger,
        acts,
        open_btn,
        save_btn,
        delete_btn,
    });
    *slot.borrow_mut() = Rc::downgrade(&photos);
    list.set_factory(Some(&day_factory(&Rc::downgrade(&photos))));
    covers.set_factory(Some(&cover_factory(&lib.ops)));

    let m = me.clone();
    tabs.connect_changed(move |i| {
        if let Some(p) = m() {
            p.open_tab(i);
        }
    });
    let m = me.clone();
    covers.connect_activate(move |_, pos| {
        let Some(p) = m() else { return };
        let album = p.covers.borrow().get(pos as usize).cloned();
        if album.is_some() {
            p.album.replace(album);
            p.unpick();
            p.render();
            p.scroll.vadjustment().set_value(0.0);
            p.scroll.grab_focus();
        }
    });
    // A click beside the pictures lets go of the selection.
    let click = gtk::GestureClick::new();
    let m = me.clone();
    click.connect_pressed(move |g, _, x, y| {
        let (Some(p), Some(w)) = (m(), g.widget()) else { return };
        let mut at = w.pick(x, y, gtk::PickFlags::DEFAULT);
        while let Some(c) = at.filter(|c| *c != w) {
            if c.has_css_class("mp-shot") || c.is::<gtk::Button>() {
                return;
            }
            at = c.parent();
        }
        w.grab_focus();
        p.unpick();
        p.mark();
    });
    scroll.add_controller(click);
    scroll.add_controller(photos.keys());
    // As many pictures side by side as fit.
    let m = me.clone();
    scroll.hadjustment().connect_page_size_notify(move |_| {
        let m = m.clone();
        // Told during the layout: change it after that.
        glib::idle_add_local_once(move || {
            if let Some(p) = m() {
                p.fit();
            }
        });
    });
    let small = adw::Breakpoint::new(adw::BreakpointCondition::new_length(adw::BreakpointConditionLengthType::MaxWidth, TINY_PX, adw::LengthUnit::Px));
    for on in [true, false] {
        let m = me.clone();
        let f = move |_: &adw::Breakpoint| {
            if let Some(p) = m() {
                p.tiny.set(on);
                p.render_tools();
            }
        };
        if on {
            small.connect_apply(f);
        } else {
            small.connect_unapply(f);
        }
    }
    bin.add_breakpoint(small);
    let m = me.clone();
    page.connect_narrow(move |on| {
        if let Some(p) = m() {
            if on {
                p.strip.add_css_class("narrow");
            } else {
                p.strip.remove_css_class("narrow");
            }
        }
    });

    let m = me.clone();
    viewer.connect_step(move |by| m().and_then(|p| p.walk(by)));
    let m = me.clone();
    viewer.connect_closed(move || {
        if let Some(p) = m() {
            p.render_tools();
            p.mark();
            p.scroll.grab_focus();
        }
    });
    let m = me.clone();
    ops.add_drop(&root, move || m().map(|p| p.drop_folder()), false, hint);

    // ---- Live sources ----
    let m = me.clone();
    lib.connect(move || {
        if let Some(p) = m() {
            p.render();
        }
    });
    let m = me.clone();
    ops.connect(move |ev| {
        if let (OpsEvent::Changed, Some(p)) = (ev, m()) {
            p.lib.load();
        }
    });
    let m = me.clone();
    ctx.hub.subscribe(move |ev| {
        if let (crate::client::HubEvent::PhoneChanged, Some(p)) = (ev, m()) {
            p.forget_phone();
        }
    });
    let m = me.clone();
    ops.link.connect(move |l| {
        let Some(p) = m() else { return };
        if !p.was_live.replace(l == Link::Live) && l == Link::Live {
            p.lib.load();
        }
        p.render();
    });
    let m = me.clone();
    root.connect_map(move |_| {
        if let Some(p) = m().filter(|p| p.lib.ops.live() && !p.lib.loading.get() && p.lib.known() && p.lib.age_ms() > STALE_MS && !p.lib.ops.demo) {
            p.lib.load();
        }
    });
    if ops.live() {
        lib.load();
    }
    photos.render();
    if ops.demo {
        photos.scenes();
    }
    let keep = RefCell::new(Some((photos, transfers)));
    page.root.connect_destroy(move |_| {
        keep.take();
    });
    page
}

/// States for the design pictures (`linux/scripts/design-shots.sh`).
impl Photos {
    fn scenes(self: &Rc<Self>) {
        let add = |name: &'static str, f: fn(&Rc<Photos>)| {
            let weak = Rc::downgrade(self);
            crate::design::snapshot::scene(crate::ui::Section::Photos, name, move || {
                if let Some(p) = weak.upgrade() {
                    f(&p);
                }
            });
        };
        add("picked", |p| {
            p.pick(1, false, false);
            p.pick(4, true, false);
        });
        add("large", |p| p.resize(1));
        add("viewer", |p| {
            p.resize(-1);
            p.view_at(3);
        });
        add("albums", |p| {
            p.viewer.close();
            p.open_tab(ALBUMS);
        });
        add("album", |p| {
            p.album.replace(p.covers.borrow().get(1).cloned());
            p.render();
        });
        add("offline", |p| {
            p.whole.set_visible_child_name("offline");
            p.offline.update(Link::Unpaired);
        });
        add("again", |p| p.open_tab(0));
    }
}

fn day_factory(photos: &Weak<Photos>) -> gtk::SignalListItemFactory {
    let f = gtk::SignalListItemFactory::new();
    let weak = photos.clone();
    f.connect_setup(move |_, obj| {
        let (Some(p), Some(li)) = (weak.upgrade(), obj.downcast_ref::<gtk::ListItem>()) else { return };
        li.set_selectable(false);
        li.set_activatable(false);
        li.set_focusable(false);
        let cell = RowCell::new(GAP);
        let (w, c) = (Rc::downgrade(&p), Rc::downgrade(&cell));
        cell.pick_all.connect_clicked(move |_| {
            if let (Some(p), Some(c)) = (w.upgrade(), c.upgrade()) {
                p.pick_day(&c.first.borrow());
            }
        });
        li.set_child(Some(&cell.root));
        p.cells.borrow_mut().insert(li.clone(), cell);
    });
    let weak = photos.clone();
    f.connect_bind(move |_, obj| {
        let (Some(p), Some(li)) = (weak.upgrade(), obj.downcast_ref::<gtk::ListItem>()) else { return };
        let cell = p.cells.borrow().get(li).map(Rc::clone);
        if let (Some(cell), Some(o)) = (cell, li.item().and_downcast::<glib::BoxedAnyObject>()) {
            let row = o.borrow::<Row>();
            cell.bind(&row, li.position() == 0, p.cols.get(), &p.lib.ops.thumbs, |tile| p.wire_tile(tile));
            p.mark_cell(&cell);
            if let Row::Day { title, len, .. } = &*row {
                li.set_accessible_label(&format!("{title}, {}", items_text(*len)));
            }
        }
    });
    let weak = photos.clone();
    f.connect_unbind(move |_, obj| {
        let (Some(p), Some(li)) = (weak.upgrade(), obj.downcast_ref::<gtk::ListItem>()) else { return };
        let cell = p.cells.borrow().get(li).map(Rc::clone);
        if let Some(c) = cell {
            c.unbind(&p.lib.ops.thumbs);
        }
    });
    let weak = photos.clone();
    f.connect_teardown(move |_, obj| {
        if let (Some(p), Some(li)) = (weak.upgrade(), obj.downcast_ref::<gtk::ListItem>()) {
            p.cells.borrow_mut().remove(li);
        }
    });
    f
}

fn cover_factory(ops: &Rc<Ops>) -> gtk::SignalListItemFactory {
    let f = gtk::SignalListItemFactory::new();
    let cells: Rc<RefCell<HashMap<gtk::ListItem, Rc<AlbumCell>>>> = Rc::default();
    let c = Rc::clone(&cells);
    f.connect_setup(move |_, obj| {
        let Some(li) = obj.downcast_ref::<gtk::ListItem>() else { return };
        let cell = AlbumCell::new();
        li.set_child(Some(&cell.root));
        c.borrow_mut().insert(li.clone(), cell);
    });
    let (c, o) = (Rc::clone(&cells), Rc::clone(ops));
    f.connect_bind(move |_, obj| {
        let Some(li) = obj.downcast_ref::<gtk::ListItem>() else { return };
        let cell = c.borrow().get(li).map(Rc::clone);
        if let (Some(cell), Some(b)) = (cell, li.item().and_downcast::<glib::BoxedAnyObject>()) {
            let a = b.borrow::<Album>();
            cell.bind(&a, &o.thumbs);
            li.set_accessible_label(&format!("{}, {}", a.name, items_text(a.count)));
        }
    });
    let (c, o) = (Rc::clone(&cells), Rc::clone(ops));
    f.connect_unbind(move |_, obj| {
        let cell = obj.downcast_ref::<gtk::ListItem>().and_then(|li| c.borrow().get(li).map(Rc::clone));
        if let Some(cell) = cell {
            cell.unbind(&o.thumbs);
        }
    });
    f.connect_teardown(move |_, obj| {
        if let Some(li) = obj.downcast_ref::<gtk::ListItem>() {
            cells.borrow_mut().remove(li);
        }
    });
    f
}

impl Photos {
    fn shelf(&self) -> Shelf {
        match (self.tab.get(), self.album.borrow().as_ref()) {
            (ALBUMS, Some(a)) => Shelf::Album(a.dir.clone()),
            (1, _) => Shelf::Camera,
            (2, _) => Shelf::Videos,
            _ => Shelf::All,
        }
    }

    /// Where dropped files go: the folder on show, else the phone's pictures.
    fn drop_folder(&self) -> String {
        match self.shelf() {
            Shelf::Album(dir) => dir,
            Shelf::Camera => CAMERA.to_owned(),
            _ => "/Pictures".to_owned(),
        }
    }

    fn forget_phone(self: &Rc<Self>) {
        if self.lib.ops.demo {
            return;
        }
        self.viewer.forget();
        self.lib.forget();
        self.lib.ops.forget();
        self.album.replace(None);
        self.unpick();
        self.shown.replace(Rc::default());
        self.was_live.set(false);
        self.render();
    }

    fn open_tab(self: &Rc<Self>, i: usize) {
        self.tab.set(i);
        self.tabs.select(i);
        self.album.replace(None);
        self.unpick();
        self.render();
        self.scroll.vadjustment().set_value(0.0);
    }

    /// Back: out of the viewer, then out of the album.
    fn leave(self: &Rc<Self>) {
        if self.viewer.is_open() {
            self.viewer.close();
        } else if self.album.take().is_some() {
            self.unpick();
            self.render();
        }
    }

    // -----------------------------------------------------------------------------------------
    // Rendering
    // -----------------------------------------------------------------------------------------

    fn render(self: &Rc<Self>) {
        let link = self.lib.ops.link.get();
        let on = link == Link::Live || (link == Link::Waiting && self.lib.known());
        self.whole.set_visible_child_name(if on { "photos" } else { "offline" });
        if !on {
            self.offline.update(link);
            self.viewer.close();
            self.stale.hide();
            return self.render_tools();
        }
        let all = self.lib.items();
        let on_albums = self.tab.get() == ALBUMS && self.album.borrow().is_none();
        let shelf = self.shelf();
        let shown: Rc<Vec<Item>> = match &shelf {
            _ if on_albums => Rc::default(),
            Shelf::All => Rc::clone(&all),
            s => Rc::new(all.iter().filter(|i| s.holds(i)).cloned().collect()),
        };
        // The keyboard stays on its picture when newer ones come in above it.
        let at = self.cursor.get().and_then(|n| self.shown.borrow().get(n).map(|i| i.path.clone()));
        self.cursor.set(at.and_then(|p| shown.iter().position(|i| i.path == p)));
        self.anchor.set(self.cursor.get().unwrap_or(0));
        self.days.replace(Rc::new(days(&shown, self.lib.ops.now())));
        self.shown.replace(Rc::clone(&shown));
        if !self.picked.borrow().is_empty() {
            let here: HashSet<&str> = shown.iter().map(|i| i.path.as_str()).collect();
            self.picked.borrow_mut().retain(|p| here.contains(p.as_str()));
        }
        self.fill();
        if on_albums {
            self.fill_covers(albums(&all));
        }

        let error = self.lib.error.borrow().clone();
        match &error {
            Some(e) if !all.is_empty() => self.stale.show(NoticeKind::Bad, &format!("Couldn't refresh, this is the last known list. {e}"), "Try again"),
            _ => self.stale.hide(),
        }
        let none = if on_albums { all.is_empty() } else { shown.is_empty() };
        if !none {
            self.stack.set_visible_child_name(if on_albums { "albums" } else { "days" });
        } else if let Some(e) = error.filter(|_| all.is_empty()) {
            self.say(ic::WARN, "Couldn't read the photos", &e, true);
        } else if !self.lib.whole.get() {
            self.stack.set_visible_child_name("loading");
        } else {
            let (title, body) = match shelf {
                Shelf::Videos => ("No videos", "Videos on your phone show up here."),
                Shelf::Camera => ("No photos from the camera", "Photos you take with your phone show up here."),
                Shelf::Album(_) => ("This album is empty", "Drop pictures here to copy them to the phone."),
                Shelf::All => ("No photos", "Photos and videos on your phone show up here."),
            };
            self.say(ic::PHOTO, title, body, false);
        }
        self.follow_viewer();
        self.render_tools();
    }

    fn say(self: &Rc<Self>, path: &'static str, title: &str, body: &str, again: bool) {
        while let Some(c) = self.status.first_child() {
            self.status.remove(&c);
        }
        let b = again.then(|| {
            let b = button("Try again", None, Kind::Normal);
            let weak = Rc::downgrade(self);
            b.connect_clicked(move |_| {
                if let Some(p) = weak.upgrade() {
                    p.lib.load();
                }
            });
            b
        });
        self.status.append(&empty(path, title, body, b));
        self.stack.set_visible_child_name("status");
    }

    /// The picture in the viewer was deleted, here or on the phone: the next one takes its place.
    fn follow_viewer(self: &Rc<Self>) {
        let Some(open) = self.viewer.item() else { return };
        let shown = Rc::clone(&self.shown.borrow());
        if shown.iter().any(|i| i.path == open.path) {
            return self.set_ends();
        }
        let next = shown.iter().position(|i| i.mtime_ms <= open.mtime_ms).or(shown.len().checked_sub(1));
        match next {
            Some(n) => self.view_at(n),
            None => self.viewer.close(),
        }
    }

    fn render_tools(&self) {
        let viewing = self.viewer.item();
        let link = self.lib.ops.link.get();
        let on = link == Link::Live || (link == Link::Waiting && self.lib.known());
        let album = self.album.borrow().as_ref().map(|a| a.name.clone());
        if let Some(p) = self.page.upgrade() {
            p.set_title(match (&viewing, &album) {
                (Some(i), _) => &i.name,
                (None, Some(a)) if on => a,
                _ => "Photos",
            });
        }
        let inside = on && (viewing.is_some() || album.is_some());
        if let Some(p) = self.page.upgrade().filter(|_| inside != self.back.parent().is_some()) {
            p.set_leading(inside.then(|| self.back.upcast_ref()));
        }
        let chosen = self.chosen();
        let tiny = self.tiny.get();
        self.zoom.root.set_visible(on && viewing.is_none() && !self.on_covers() && !tiny);
        self.acts.root.set_visible(on && !self.on_covers() && !(tiny && chosen.is_empty()));
        self.open_btn.set_visible(!tiny);
        self.smaller.set_sensitive(self.size.get() > 0);
        self.larger.set_sensitive(self.size.get() + 1 < SIZES.len());
        self.open_btn.set_sensitive(chosen.len() == 1);
        self.save_btn.set_sensitive(!chosen.is_empty());
        self.delete_btn.set_sensitive(!chosen.is_empty());

        let shown = self.shown.borrow();
        let picked = self.picked.borrow().len();
        let line = if picked > 0 {
            let bytes: u64 = chosen.iter().map(|i| i.size).sum();
            format!("{} selected, {}", group_digits(picked), policy::format_bytes(bytes))
        } else if self.on_covers() {
            match self.covers.borrow().len() {
                0 => String::new(),
                1 => "1 album".to_owned(),
                n => format!("{} albums", group_digits(n)),
            }
        } else {
            let videos = shown.iter().filter(|i| is_video(i)).count();
            match self.lib.totals.get().filter(|_| self.shelf() == Shelf::All) {
                // The phone knows how many there are before all are listed.
                Some((p, v)) if p + v > 0 => count_text(p, v),
                _ if shown.is_empty() => String::new(),
                _ if !self.lib.whole.get() => "Reading…".to_owned(),
                _ => count_text(shown.len() - videos, videos),
            }
        };
        self.count.set_text(&line);
        // No room for it beside the words.
        self.count.set_visible(!self.tiny.get());
        if self.tiny.get() && picked > 0 && viewing.is_none() {
            if let Some(p) = self.page.upgrade() {
                p.set_title(&format!("{} selected", group_digits(picked)));
            }
        }
    }

    fn on_covers(&self) -> bool {
        self.tab.get() == ALBUMS && self.album.borrow().is_none()
    }

    /// Puts days and pictures in the list with one splice, so what did not change stays put.
    fn fill(&self) {
        let new = rows_of(&self.shown.borrow(), &self.days.borrow(), self.cols.get());
        let (at, removed, added) = splice_range(&self.rows.borrow(), &new);
        if removed == 0 && added == 0 {
            return;
        }
        let fresh: Vec<glib::BoxedAnyObject> = new[at..at + added].iter().map(|r| glib::BoxedAnyObject::new(r.clone())).collect();
        self.rows.replace(new);
        self.store.splice(at as u32, removed as u32, &fresh);
    }

    fn fill_covers(&self, new: Vec<Album>) {
        let (at, removed, added) = splice_range(&self.covers.borrow(), &new);
        let fresh: Vec<glib::BoxedAnyObject> = new[at..at + added].iter().map(|a| glib::BoxedAnyObject::new(a.clone())).collect();
        self.covers.replace(new);
        self.cover_store.splice(at as u32, removed as u32, &fresh);
    }

    /// The width changed, or the size of the pictures.
    fn fit(self: &Rc<Self>) {
        let width = self.scroll.hadjustment().page_size() as i32;
        if width < 60 {
            return;
        }
        let cols = columns_in(width, SIZES[self.size.get()]);
        if self.cols.replace(cols) == cols {
            return;
        }
        // The day at the top stays at the top.
        let a = self.scroll.vadjustment();
        let top = (a.value() > 1.0).then(|| self.first_visible()).flatten();
        self.fill();
        if let Some(n) = top.and_then(|t| row_at(&self.days.borrow(), cols, t)) {
            self.scroll_row(n.saturating_sub(1));
        }
    }

    /// The first picture that is on screen.
    fn first_visible(&self) -> Option<usize> {
        let mut best: Option<(f32, String)> = None;
        for c in self.cells.borrow().values().filter(|c| c.root.is_mapped()) {
            let Some(y) = c.root.compute_bounds(&self.scroll).map(|b| b.y() + b.height()) else { continue };
            if let Some(first) = c.first_path().filter(|_| y > 0.0 && best.as_ref().is_none_or(|(b, _)| y < *b)) {
                best = Some((y, first));
            }
        }
        let (_, path) = best?;
        self.shown.borrow().iter().position(|i| i.path == path)
    }

    fn scroll_row(&self, row: u32) {
        let list = self.list.downgrade();
        glib::idle_add_local_once(move || {
            if let Some(l) = list.upgrade().filter(|l| l.model().is_some_and(|m| row < m.n_items())) {
                l.scroll_to(row, gtk::ListScrollFlags::NONE, None);
            }
        });
    }

    fn resize(self: &Rc<Self>, by: i32) {
        let to = (self.size.get() as i32 + by).clamp(0, SIZES.len() as i32 - 1) as usize;
        if self.size.replace(to) != to {
            self.fit();
            self.render_tools();
        }
    }

    // -----------------------------------------------------------------------------------------
    // Choosing
    // -----------------------------------------------------------------------------------------

    /// What the buttons are about: the picture in the viewer, else the picked ones.
    fn chosen(&self) -> Vec<FileItem> {
        if let Some(i) = self.viewer.item() {
            return vec![i];
        }
        let picked = self.picked.borrow();
        if picked.is_empty() {
            return Vec::new();
        }
        self.shown.borrow().iter().filter(|i| picked.contains(&i.path)).map(|i| (**i).clone()).collect()
    }

    fn unpick(&self) {
        self.picked.borrow_mut().clear();
        self.cursor.set(None);
        self.anchor.set(0);
    }

    fn index_of(&self, path: &str) -> Option<usize> {
        self.shown.borrow().iter().position(|i| i.path == path)
    }

    /// Picks like every file manager: alone, Ctrl adds or takes away, Shift takes the range.
    fn pick(&self, at: usize, ctrl: bool, shift: bool) {
        let shown = Rc::clone(&self.shown.borrow());
        let Some(item) = shown.get(at) else { return };
        let mut picked = self.picked.borrow_mut();
        if shift {
            let (a, b) = (self.anchor.get().min(at), self.anchor.get().max(at));
            if !ctrl {
                picked.clear();
            }
            picked.extend(shown[a..=b.min(shown.len() - 1)].iter().map(|i| i.path.clone()));
        } else {
            if !ctrl {
                picked.clear();
                picked.insert(item.path.clone());
            } else if !picked.remove(&item.path) {
                picked.insert(item.path.clone());
            }
            self.anchor.set(at);
        }
        self.cursor.set(Some(at));
        drop(picked);
        self.mark();
    }

    fn pick_day(&self, first: &str) {
        let shown = Rc::clone(&self.shown.borrow());
        let days = Rc::clone(&self.days.borrow());
        let Some(d) = self.index_of(first).and_then(|at| days.iter().find(|d| d.start == at)) else { return };
        let day = &shown[d.start..d.start + d.len];
        {
            let mut picked = self.picked.borrow_mut();
            // Asked again, it lets go of the day.
            if day.iter().all(|i| picked.contains(&i.path)) {
                for i in day {
                    picked.remove(&i.path);
                }
            } else {
                picked.extend(day.iter().map(|i| i.path.clone()));
            }
        }
        self.scroll.grab_focus();
        self.mark();
    }

    /// Draws the selection and the keyboard's place on what is on screen.
    fn mark(&self) {
        let cells: Vec<Rc<RowCell>> = self.cells.borrow().values().map(Rc::clone).collect();
        for c in cells {
            self.mark_cell(&c);
        }
        self.render_tools();
    }

    fn mark_cell(&self, c: &Rc<RowCell>) {
        let at = self.cursor.get().and_then(|n| self.shown.borrow().get(n).map(|i| i.path.clone()));
        let picked = self.picked.borrow();
        c.mark(|p| (picked.contains(p), at.as_deref() == Some(p)));
    }

    fn wire_tile(self: &Rc<Self>, tile: &Rc<grid::Tile>) {
        let path = {
            let t = Rc::downgrade(tile);
            move || t.upgrade()?.item.borrow().as_ref().map(|i| i.path.clone())
        };
        let click = gtk::GestureClick::new();
        click.set_button(0);
        let (weak, which) = (Rc::downgrade(self), path.clone());
        click.connect_pressed(move |g, n, x, y| {
            let (Some(p), Some(path)) = (weak.upgrade(), which()) else { return };
            let Some(at) = p.index_of(&path) else { return };
            p.scroll.grab_focus();
            let state = g.current_event_state();
            let (ctrl, shift) = (state.contains(gdk::ModifierType::CONTROL_MASK), state.contains(gdk::ModifierType::SHIFT_MASK));
            let has = p.picked.borrow().contains(&path);
            match g.current_button() {
                gdk::BUTTON_SECONDARY => {
                    // The menu speaks about the selection; a click outside it moves it here.
                    if !has {
                        p.pick(at, false, false);
                    }
                    if let Some(w) = g.widget() {
                        popup_at(&w, x, y, &p.menu());
                    }
                }
                gdk::BUTTON_PRIMARY if n == 2 => p.view_at(at),
                gdk::BUTTON_PRIMARY => {
                    // Picked ones may be about to be dragged together: wait for the release.
                    p.release.set(has && !ctrl && !shift);
                    if !p.release.get() {
                        p.pick(at, ctrl, shift);
                    }
                }
                _ => {}
            }
        });
        let (weak, which) = (Rc::downgrade(self), path.clone());
        click.connect_released(move |_, n, _, _| {
            let (Some(p), Some(path)) = (weak.upgrade(), which()) else { return };
            if p.release.take() && n == 1 {
                if let Some(at) = p.index_of(&path) {
                    p.pick(at, false, false);
                }
            }
        });
        tile.root.add_controller(click);
        let weak = Rc::downgrade(self);
        let what = move || {
            let (p, path) = (weak.upgrade()?, path()?);
            let has = p.picked.borrow().contains(&path);
            Some(if has {
                p.chosen()
            } else {
                vec![p.shown.borrow().iter().find(|i| i.path == path).map(|i| (**i).clone())?]
            })
        };
        drag_files(&self.lib.ops, &tile.root, what, || None);
    }

    fn keys(self: &Rc<Self>) -> gtk::EventControllerKey {
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(p) = weak.upgrade() else { return glib::Propagation::Proceed };
            let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
            let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
            if state.contains(gdk::ModifierType::ALT_MASK) {
                if key == gdk::Key::Left {
                    p.leave();
                    return glib::Propagation::Stop;
                }
                return glib::Propagation::Proceed;
            }
            let to = |s: Step| {
                let next = match p.cursor.get() {
                    Some(at) => step(&p.days.borrow(), p.cols.get(), at, s),
                    None => (!p.shown.borrow().is_empty()).then_some(0),
                };
                if let Some(n) = next {
                    p.pick(n, false, shift);
                    p.reveal(n);
                }
            };
            match key {
                gdk::Key::Left | gdk::Key::KP_Left => to(Step::Left),
                gdk::Key::Right | gdk::Key::KP_Right => to(Step::Right),
                gdk::Key::Up | gdk::Key::KP_Up => to(Step::Up),
                gdk::Key::Down | gdk::Key::KP_Down => to(Step::Down),
                gdk::Key::Home | gdk::Key::End => {
                    let n = p.shown.borrow().len();
                    let at = if key == gdk::Key::Home { 0 } else { n.saturating_sub(1) };
                    if n > 0 {
                        p.pick(at, false, shift);
                        p.reveal(at);
                    }
                }
                gdk::Key::space | gdk::Key::Return | gdk::Key::KP_Enter => match p.cursor.get() {
                    Some(at) => p.view_at(at),
                    None => return glib::Propagation::Proceed,
                },
                gdk::Key::Escape if !p.picked.borrow().is_empty() => {
                    p.unpick();
                    p.mark();
                }
                gdk::Key::Escape | gdk::Key::BackSpace if p.album.borrow().is_some() => p.leave(),
                gdk::Key::Delete | gdk::Key::KP_Delete => p.delete(),
                gdk::Key::Menu => {
                    if !p.chosen().is_empty() {
                        popup_at(p.scroll.upcast_ref(), 60.0, 60.0, &p.menu());
                    }
                }
                gdk::Key::a if ctrl => {
                    let all = p.shown.borrow().iter().map(|i| i.path.clone()).collect();
                    p.picked.replace(all);
                    p.mark();
                }
                gdk::Key::s if ctrl => p.save(),
                gdk::Key::plus | gdk::Key::equal | gdk::Key::KP_Add if ctrl => p.resize(1),
                gdk::Key::minus | gdk::Key::KP_Subtract if ctrl => p.resize(-1),
                gdk::Key::F5 => p.lib.load(),
                gdk::Key::r if ctrl => p.lib.load(),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        keys
    }

    fn reveal(&self, at: usize) {
        if let Some(row) = row_at(&self.days.borrow(), self.cols.get(), at) {
            // The first row of a day comes with its head.
            let first = self.days.borrow().iter().any(|d| at >= d.start && at < d.start + self.cols.get().min(d.len));
            self.scroll_row(row);
            if first {
                self.scroll_row(row - 1);
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // Doing
    // -----------------------------------------------------------------------------------------

    fn view_at(self: &Rc<Self>, at: usize) {
        let item = self.shown.borrow().get(at).cloned();
        let Some(i) = item else { return };
        self.pick(at, false, false);
        self.viewer.show(&i);
        self.set_ends();
        self.render_tools();
    }

    fn set_ends(&self) {
        let at = self.cursor.get().unwrap_or(0);
        self.viewer.set_ends(at > 0, at + 1 < self.shown.borrow().len());
    }

    /// The picture before or after the one in the viewer.
    fn walk(self: &Rc<Self>, by: i32) -> Option<FileItem> {
        let at = usize::try_from(self.cursor.get()? as i32 + by).ok()?;
        let item = self.shown.borrow().get(at).cloned()?;
        self.pick(at, false, false);
        self.reveal(at);
        let weak = Rc::downgrade(self);
        // After the viewer has it.
        glib::idle_add_local_once(move || {
            if let Some(p) = weak.upgrade() {
                p.set_ends();
                p.render_tools();
            }
        });
        Some((*item).clone())
    }

    fn open(self: &Rc<Self>) {
        if let [one] = self.chosen().as_slice() {
            self.lib.ops.open_file(one);
        }
    }

    fn save(self: &Rc<Self>) {
        self.lib.ops.download(self.chosen());
    }

    fn delete(self: &Rc<Self>) {
        self.lib.ops.ask_delete(self.chosen());
    }

    fn menu(self: &Rc<Self>) -> Vec<MenuItem> {
        let chosen = self.chosen();
        let one = match chosen.as_slice() {
            [i] => Some(i.clone()),
            _ => None,
        };
        // The entries act on what is chosen when they run, never on a copy: another phone may have
        // taken over while the menu was open, and then nothing is chosen.
        let act = |f: fn(&Rc<Photos>)| {
            let weak = Rc::downgrade(self);
            move || {
                if let Some(p) = weak.upgrade() {
                    f(&p);
                }
            }
        };
        let mut v = Vec::new();
        if let Some(i) = &one {
            v.push(MenuItem::new("View", Some(ic::EYE), act(|p| {
                let at = p.chosen().first().and_then(|i| p.index_of(&i.path));
                if let Some(at) = at {
                    p.view_at(at);
                }
            })));
            let app = if is_video(i) { "Open in your video app" } else { "Open in your photo app" };
            v.push(MenuItem::new(app, Some(ic::POP_OUT), act(Photos::open)));
            v.push(MenuItem::Separator);
        }
        v.push(MenuItem::new("Save to this computer", Some(ic::DOWNLOAD), act(Photos::save)));
        if one.is_some() {
            v.push(MenuItem::new("Save as…", None, act(|p| {
                if let [one] = p.chosen().as_slice() {
                    p.lib.ops.save_as(one);
                }
            })));
        }
        v.push(MenuItem::Separator);
        v.push(MenuItem::new("Delete…", Some(ic::TRASH), act(Photos::delete)).destructive());
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(n: usize) -> Item {
        Rc::new(FileItem { path: format!("/{n}"), name: n.to_string(), is_dir: false, size: 1, mtime_ms: 1, mime: "image/jpeg".into() })
    }

    #[test]
    fn as_many_as_fit() {
        assert_eq!(columns_in(1060, 132), 7);
        assert_eq!(columns_in(335, 132), 2);
        assert_eq!(columns_in(10, 132), 2, "never one long column");
    }

    #[test]
    fn rows_and_places_agree() {
        let items: Vec<Item> = (0..7).map(item).collect();
        let day = |start, len| Day { title: "d".into(), start, len };
        let days = [day(0, 5), day(5, 2)];
        let rows = rows_of(&items, &days, 3);
        // d 0-2 3-4 d 5-6
        assert_eq!(rows.len(), 5);
        for at in 0..7 {
            let r = row_at(&days, 3, at).expect("a row") as usize;
            assert!(matches!(&rows[r], Row::Tiles(v) if v.iter().any(|i| i.path == format!("/{at}"))), "{at}");
        }
        assert_eq!(row_at(&days, 3, 7), None);
    }
}

//! Files: the phone's storage as a file manager. Places beside the listing, the way there at the
//! foot, and the listing as a table, as icons, or as one column per folder.
//!
//! This file is the view. Listings, the filter, sorting and the selection are
//! [`crate::ui::phonefs::Browser`]; copying, moving, deleting and the questions before it are
//! [`crate::ui::phonefs::Ops`].

mod cell;
mod columns;
pub(super) mod look;
mod places;
pub(super) mod transfers;

use crate::design::mac::{
    self, button, empty, ic, icon, link, menu, menu_popover, search_field, tinted, Kind, MenuItem, Notice, NoticeKind, Page, Tint, ToolGroup,
};
use crate::design::widgets::{set_accessible_label, text};
use crate::features::policy;
use crate::ui::alerts::Link;
use crate::ui::phonefs::ops::Hint;
use crate::ui::phonefs::overview::Overview;
use crate::ui::phonefs::*;
use crate::ui::Ctx;
use adw::prelude::*;
use cell::{FileCell, Shape};
use columns::Columns;
use conduit_ffi::FileItem;
use gtk::{gdk, gio, glib};
use look::Look;
use super::offline::Offline;
use places::Places;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use transfers::Transfers;

/// `Settings::extra`: how folders are shown: `list`, `icons` or `columns`.
const KEY_VIEW: &str = "files_view";
/// Up to this page width the places open from the toolbar.
const PLACES_BESIDE_PX: f64 = 899.0;
/// Up to this width the table has no kind and place, up to the next no date.
const COMPACT_PX: f64 = 639.0;
const TINY_PX: f64 = 479.0;
const PLACES_W: i32 = 196;
/// Three columns side by side.
const COLUMNS_ICON: &str = "M4 5h16v14H4zM9.4 5v14M14.7 5v14";
const NEW_FOLDER_ICON: &str = "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zM12 10v6M9 13h6";

const ALL_FILES_TEXT: &str =
    "Conduit can't see the phone's files yet. On the phone, open Conduit › Setup and allow All files access.";

struct Files {
    browser: Rc<Browser>,
    ov: Rc<Overview>,
    page: Weak<Page>,
    /// Whether the last reported link was live: a new one reloads.
    was_live: Cell<bool>,
    refocus: Cell<bool>,
    /// 0 = places beside the listing, 1 = in the toolbar, 2 = compact, 3 = tiny.
    level: Cell<u8>,
    cells: RefCell<HashMap<gtk::ListItem, Rc<FileCell>>>,
    crumb_key: RefCell<String>,
    actions: gio::SimpleActionGroup,

    root: gtk::Overlay,
    whole: gtk::Stack,
    offline: Offline,
    places: Rc<Places>,
    side: gtk::Box,
    places_pop: gtk::Popover,
    places_group: ToolGroup,
    /// Back and forward.
    way: ToolGroup,
    change: ToolGroup,
    /// There is a listing: without a phone the toolbar has the title only.
    listing: Cell<bool>,
    forward_btn: gtk::Button,
    views: [gtk::ToggleButton; 3],
    view_group: ToolGroup,
    upload_btn: gtk::Button,
    new_btn: gtk::Button,
    search: gtk::SearchEntry,
    search_group: ToolGroup,
    /// The field has no room in the toolbar.
    search_under: Cell<bool>,
    search_btn: gtk::ToggleButton,
    search_row: gtk::Box,
    tools_search: gtk::Box,
    stale: Notice,
    access: Notice,
    head_btns: Vec<(gtk::Button, SortBy, mac::Icon)>,
    head_place: gtk::Label,
    head_kind: gtk::Label,
    body: gtk::Stack,
    list: gtk::ListView,
    grid: gtk::GridView,
    columns: Rc<Columns>,
    status_box: gtk::Box,
    crumbs: gtk::Box,
    foot: gtk::Label,
    /// Selects the rest.
    all_btn: gtk::Button,
    /// Copies what is selected.
    save_btn: gtk::Button,
    busy: gtk::Spinner,
    drop_line: gtk::Label,
    look: Rc<Look>,
}

impl std::ops::Deref for Files {
    type Target = Rc<Browser>;

    fn deref(&self) -> &Rc<Browser> {
        &self.browser
    }
}

fn view_id(v: View) -> &'static str {
    match v {
        View::List => "list",
        View::Grid => "icons",
        View::Columns => "columns",
    }
}

fn view_of(id: Option<&str>) -> Option<View> {
    [View::List, View::Grid, View::Columns].into_iter().find(|v| Some(view_id(*v)) == id)
}

fn scrolled(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    let s = gtk::ScrolledWindow::new();
    s.add_css_class("mac-scroll");
    s.set_hscrollbar_policy(gtk::PolicyType::Never);
    s.set_child(Some(child));
    s.set_vexpand(true);
    s
}

fn shape_of(v: View) -> Shape {
    match v {
        View::List => Shape::Row,
        View::Grid => Shape::Tile,
        View::Columns => Shape::Line,
    }
}

fn factory(files: &Weak<Files>, view: View) -> gtk::SignalListItemFactory {
    let f = gtk::SignalListItemFactory::new();
    let weak = files.clone();
    f.connect_setup(move |_, obj| {
        let (Some(p), Some(li)) = (weak.upgrade(), obj.downcast_ref::<gtk::ListItem>()) else { return };
        let cell = FileCell::new(shape_of(view));
        if view == View::List {
            // The columns follow the head, which hides them where there is no room.
            for (h, c) in [(&p.head_place, &cell.place), (&p.head_kind, &cell.kind)] {
                h.bind_property("visible", c, "visible").sync_create().build();
            }
            p.head_btns[1].0.bind_property("visible", &cell.date, "visible").sync_create().build();
        }
        p.wire_cell(&cell, li, view);
        li.set_child(Some(&cell.root));
        p.cells.borrow_mut().insert(li.clone(), cell);
    });
    let weak = files.clone();
    f.connect_bind(move |_, obj| {
        let (Some(p), Some(li)) = (weak.upgrade(), obj.downcast_ref::<gtk::ListItem>()) else { return };
        let Some(boxed) = li.item().and_downcast::<glib::BoxedAnyObject>() else { return };
        let cell = p.cells.borrow().get(li).map(Rc::clone);
        if let Some(cell) = cell {
            let item = boxed.borrow::<FileItem>();
            cell.bind(&item, p.now(), &p.thumbs);
            li.set_accessible_label(&item.name);
            li.set_accessible_description(&if item.is_dir { "Folder".to_owned() } else { policy::format_bytes(item.size) });
        }
    });
    let weak = files.clone();
    f.connect_unbind(move |_, obj| {
        let (Some(p), Some(li)) = (weak.upgrade(), obj.downcast_ref::<gtk::ListItem>()) else { return };
        let cell = p.cells.borrow().get(li).map(Rc::clone);
        if let Some(cell) = cell {
            cell.unbind(&p.thumbs);
        }
    });
    let weak = files.clone();
    f.connect_teardown(move |_, obj| {
        if let (Some(p), Some(li)) = (weak.upgrade(), obj.downcast_ref::<gtk::ListItem>()) {
            p.cells.borrow_mut().remove(li);
        }
    });
    f
}

/// The line over the page that says what a drop does, and the ring around the page.
fn drop_hint(label: &gtk::Label, over: &gtk::Overlay) -> Hint {
    let (label, over) = (label.downgrade(), over.downgrade());
    Rc::new(move |s| {
        let (Some(l), Some(o)) = (label.upgrade(), over.upgrade()) else { return };
        l.set_text(s.unwrap_or_default());
        l.set_visible(s.is_some());
        if s.is_some() {
            o.add_css_class("mf-dropping");
        } else {
            o.remove_css_class("mf-dropping");
        }
    })
}

pub(super) fn drop_label() -> gtk::Label {
    let l = text("", &["mac-glass", "mf-drop-line"]);
    l.set_halign(gtk::Align::Center);
    l.set_valign(gtk::Align::End);
    l.set_can_target(false);
    l.set_visible(false);
    l
}

pub(super) fn drop_hint_for(label: &gtk::Label, over: &gtk::Overlay) -> Hint {
    drop_hint(label, over)
}

pub fn build(ctx: &Ctx) -> Rc<Page> {
    install_css();
    let ops = Ops::shared(ctx);
    let browser = Browser::new(&ops);
    let saved = ctx.settings.borrow().extra.get(KEY_VIEW).and_then(|v| v.as_str()).and_then(|s| view_of(Some(s)));
    browser.folder_view.set(saved);
    let ov = Overview::new(&ops);

    let root = gtk::Overlay::new();
    root.add_css_class("mf-page");
    let line = drop_label();
    let hint = drop_hint(&line, &root);

    // Set once the page exists.
    let slot: Rc<RefCell<Weak<Files>>> = Rc::new(RefCell::new(Weak::new()));
    let me = {
        let slot = Rc::clone(&slot);
        move || slot.borrow().upgrade()
    };

    // ---- Places ----
    let m = me.clone();
    let places = Places::new(
        &ops,
        &ov,
        move |to| {
            if let Some(p) = m() {
                p.places_pop.popdown();
                p.go(to);
            }
        },
        Rc::clone(&hint),
    );
    let side = gtk::Box::new(gtk::Orientation::Vertical, 0);
    side.add_css_class("mf-side");
    side.set_size_request(PLACES_W, -1);
    // The rows in it expand; the column does not.
    side.set_hexpand(false);
    places.root.set_vexpand(true);
    side.append(&places.root);

    // ---- Table head ----
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    head.add_css_class("mf-head");
    let sort_btn = |label: &str, width: i32, end: bool| {
        let b = gtk::Button::new();
        b.add_css_class("mf-col");
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        row.append(&gtk::Label::new(Some(label)));
        let arrow = icon(ic::DOWN, 11).weight(2.4);
        row.append(&arrow);
        row.set_halign(if end { gtk::Align::End } else { gtk::Align::Start });
        b.set_child(Some(&row));
        b.set_size_request(width, -1);
        set_accessible_label(&b, &format!("Sort by {}", label.to_lowercase()), true);
        (b, arrow)
    };
    let (by_name, name_arrow) = sort_btn("Name", -1, false);
    by_name.set_hexpand(true);
    let column_label = |s: &str| {
        let l = text(s, &["mf-col-label"]);
        l.set_size_request(cell::COL_KIND, -1);
        l
    };
    let (head_place, head_kind) = (column_label("Folder"), column_label("Kind"));
    let (by_date, date_arrow) = sort_btn("Date", cell::COL_DATE, false);
    let (by_size, size_arrow) = sort_btn("Size", cell::COL_SIZE, true);
    for w in [by_name.upcast_ref::<gtk::Widget>(), head_place.upcast_ref(), head_kind.upcast_ref(), by_date.upcast_ref(), by_size.upcast_ref()] {
        head.append(w);
    }

    // ---- The listing ----
    let list = gtk::ListView::new(None::<gtk::MultiSelection>, None::<gtk::SignalListItemFactory>);
    list.add_css_class("mf-list");
    list.set_enable_rubberband(true);
    let grid = gtk::GridView::new(None::<gtk::MultiSelection>, None::<gtk::SignalListItemFactory>);
    grid.add_css_class("mf-grid");
    grid.set_max_columns(24);
    grid.set_min_columns(2);
    grid.set_enable_rubberband(true);
    let list_col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    list_col.append(&head);
    let list_scroll = scrolled(&list);
    list_col.append(&list_scroll);
    let grid_scroll = scrolled(&grid);
    let columns = Columns::new(&browser, Rc::clone(&hint));
    let status_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    status_box.set_valign(gtk::Align::Center);
    let loading = gtk::Spinner::new();
    loading.add_css_class("mac-spin");
    loading.set_size_request(22, 22);
    loading.set_halign(gtk::Align::Center);
    loading.set_valign(gtk::Align::Center);
    loading.connect_map(|s| s.start());
    loading.connect_unmap(|s| s.stop());
    let body = gtk::Stack::new();
    body.set_vexpand(true);
    body.set_hexpand(true);
    body.add_named(&list_col, Some("list"));
    body.add_named(&grid_scroll, Some("icons"));
    body.add_named(&columns.root, Some("columns"));
    body.add_named(&status_box, Some("status"));
    body.add_named(&loading, Some("loading"));
    body.add_named(&gtk::Box::new(gtk::Orientation::Vertical, 0), Some("blank"));

    // ---- The way here, and how much is here ----
    let path_bar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    path_bar.add_css_class("mf-foot-bar");
    let crumbs = gtk::Box::builder().spacing(2).hexpand(true).accessible_role(gtk::AccessibleRole::Navigation).build();
    set_accessible_label(&crumbs, "Folder path", false);
    let foot = text("", &["mac-tiny", "mac-tnum"]);
    foot.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    foot.set_xalign(1.0);
    let busy = gtk::Spinner::new();
    busy.add_css_class("mac-spin");
    busy.set_visible(false);
    let all_btn = link("Select all");
    all_btn.set_tooltip_text(Some("Ctrl+A"));
    all_btn.set_action_name(Some("files.select-all"));
    // It goes once all are selected, and must not take the keyboard with it.
    all_btn.set_focus_on_click(false);
    all_btn.set_visible(false);
    path_bar.append(&crumbs);
    path_bar.append(&busy);
    path_bar.append(&foot);
    path_bar.append(&all_btn);
    let save_btn = link("Save to this computer");
    save_btn.set_action_name(Some("files.download"));
    save_btn.set_focus_on_click(false);
    save_btn.set_visible(false);
    path_bar.append(&save_btn);

    let main = gtk::Box::new(gtk::Orientation::Vertical, 0);
    main.set_hexpand(true);
    main.append(&body);
    main.append(&path_bar);
    let across = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    across.append(&side);
    across.append(&main);
    let offline = Offline::new(ctx, ic::FOLDER, "files");
    offline.root.set_visible(true);
    let whole = gtk::Stack::new();
    whole.set_vhomogeneous(false);
    whole.set_hhomogeneous(false);
    whole.add_named(&across, Some("files"));
    whole.add_named(&offline.root, Some("offline"));
    let look = Look::new(&ops, false);
    root.set_child(Some(&whole));
    root.add_overlay(&look.root);
    root.add_overlay(&line);
    let bin = adw::BreakpointBin::new();
    bin.set_size_request(300, 260);
    bin.set_child(Some(&root));

    // ---- Page and toolbar ----
    let page = Page::fill("Files", &bin, true);
    let leading = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
    holder.set_size_request(PLACES_W + 20, 480);
    let places_pop = mac::tool_popover(&holder);
    let places_group = ToolGroup::new();
    places_group.menu(ic::FOLDER, "Places", &places_pop);
    let way = ToolGroup::new();
    let press = |name: &'static str| {
        let m = me.clone();
        move || {
            if let Some(p) = m() {
                p.act(name);
            }
        }
    };
    let back_btn = way.button(ic::BACK, "Back (Alt+Left)", || {});
    let forward_btn = way.button(ic::FORWARD, "Forward (Alt+Right)", || {});
    back_btn.set_action_name(Some("files.back"));
    forward_btn.set_action_name(Some("files.forward"));
    leading.append(&places_group.root);
    leading.append(&way.root);
    page.set_leading(Some(leading.upcast_ref()));

    let view_group = ToolGroup::new();
    let views = [
        view_group.toggle(ic::LIST, "As a list"),
        view_group.toggle(ic::GRID, "As icons"),
        view_group.toggle(COLUMNS_ICON, "In columns"),
    ];
    views[1].set_group(Some(&views[0]));
    views[2].set_group(Some(&views[0]));
    page.add_group(&view_group);
    let change = ToolGroup::new();
    let upload_btn = change.button(ic::UP, "Upload files into this folder", press("upload"));
    let new_btn = change.button(NEW_FOLDER_ICON, "New folder (Ctrl+Shift+N)", press("new-folder"));
    let more_pop = menu_popover(&[]);
    let more = change.menu(ic::MORE, "More", &more_pop);
    page.add_group(&change);
    let transfers = Transfers::new(&ops);
    page.add_group(&transfers.group);
    let search = search_field("Filter this folder");
    search.set_size_request(200, -1);
    let tools_search = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    tools_search.append(&search);
    page.add_tool(&tools_search);
    let search_group = ToolGroup::new();
    let search_btn = search_group.toggle(ic::SEARCH, "Search (Ctrl+F)");
    page.add_group(&search_group);
    let search_row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    search_row.set_visible(false);
    let m = me.clone();
    let stale = Notice::new(move || {
        if let Some(p) = m() {
            p.refresh();
        }
    });
    let m = me.clone();
    let access = Notice::new(move || {
        if let Some(p) = m() {
            p.refresh();
        }
    });
    for w in [search_row.upcast_ref::<gtk::Widget>(), access.root.upcast_ref(), stale.root.upcast_ref()] {
        w.set_margin_bottom(4);
        page.add_top(w);
    }

    let files = Rc::new(Files {
        browser: Rc::clone(&browser),
        ov: Rc::clone(&ov),
        page: Rc::downgrade(&page),
        was_live: Cell::new(ops.live()),
        refocus: Cell::new(false),
        level: Cell::new(0),
        cells: RefCell::default(),
        crumb_key: RefCell::default(),
        actions: gio::SimpleActionGroup::new(),
        root: root.clone(),
        whole,
        offline,
        places,
        side,
        places_pop,
        places_group,
        way,
        change,
        listing: Cell::new(true),
        forward_btn,
        views,
        view_group,
        upload_btn,
        new_btn,
        search: search.clone(),
        search_group,
        search_under: Cell::new(false),
        search_btn: search_btn.clone(),
        search_row,
        tools_search,
        stale,
        access,
        head_btns: vec![(by_name, SortBy::Name, name_arrow), (by_date, SortBy::Date, date_arrow), (by_size, SortBy::Size, size_arrow)],
        head_place,
        head_kind,
        body: body.clone(),
        list: list.clone(),
        grid: grid.clone(),
        columns: Rc::clone(&columns),
        status_box,
        crumbs,
        foot,
        all_btn,
        save_btn,
        busy,
        drop_line: line,
        look: Rc::clone(&look),
    });
    *slot.borrow_mut() = Rc::downgrade(&files);
    let weak = Rc::downgrade(&files);
    list.set_factory(Some(&factory(&weak, View::List)));
    grid.set_factory(Some(&factory(&weak, View::Grid)));
    columns.last.set_factory(Some(&factory(&weak, View::Columns)));
    files.add_actions(&body, &page);

    // ---- Wiring ----
    let m = me.clone();
    more.set_create_popup_func(move |_| {
        if let Some(p) = m() {
            menu(&more_pop, &p.menu_items(true));
        }
    });
    for (b, v) in files.views.iter().zip([View::List, View::Grid, View::Columns]) {
        let m = me.clone();
        b.connect_clicked(move |_| {
            if let Some(p) = m() {
                p.show_as(v);
            }
        });
    }
    for (b, by, _) in &files.head_btns {
        let (m, by) = (me.clone(), *by);
        b.connect_clicked(move |_| {
            if let Some(p) = m() {
                p.sort_by(by);
            }
        });
    }
    {
        let m = me.clone();
        search.connect_search_changed(move |s| {
            if let Some(p) = m() {
                p.set_query(&s.text());
            }
        });
        let m = me.clone();
        search.connect_activate(move |s| {
            if let Some(p) = m() {
                p.set_query(&s.text());
                p.search_phone();
            }
        });
        let m = me.clone();
        search.connect_stop_search(move |s| {
            s.set_text("");
            if let Some(p) = m() {
                p.search_btn.set_active(false);
                p.focus_items();
            }
        });
        // Typing over the listing filters it.
        let m = me.clone();
        search.connect_search_started(move |_| {
            if let Some(p) = m() {
                p.search_btn.set_active(true);
            }
        });
        search.set_key_capture_widget(Some(&body));
        let m = me.clone();
        search_btn.connect_toggled(move |b| {
            let Some(p) = m() else { return };
            p.place_search();
            if b.is_active() {
                p.search.grab_focus();
            } else if !p.search.text().is_empty() {
                p.search.set_text("");
            }
        });
    }
    let m = me.clone();
    let activate = move |pos: u32| {
        if let Some(p) = m() {
            let item = p.shown.borrow().get(pos as usize).cloned();
            if let Some(i) = item {
                p.open(&i);
            }
        }
    };
    let f = activate.clone();
    list.connect_activate(move |_, pos| f(pos));
    let f = activate.clone();
    grid.connect_activate(move |_, pos| f(pos));
    columns.last.connect_activate(move |_, pos| activate(pos));
    for scroll in [&list_scroll, &grid_scroll] {
        let m = me.clone();
        scroll.vadjustment().connect_value_changed(move |a| {
            if a.value() + 2.0 * a.page_size() > a.upper() {
                if let Some(p) = m() {
                    p.load_more();
                }
            }
        });
        // A click beside the files clears the selection, a right click there is about the folder.
        let click = gtk::GestureClick::new();
        click.set_button(0);
        let m = me.clone();
        click.connect_pressed(move |g, _, x, y| {
            let (Some(p), Some(w)) = (m(), g.widget()) else { return };
            if on_item(&w, x, y) {
                return;
            }
            match g.current_button() {
                gdk::BUTTON_PRIMARY => {
                    p.selection.unselect_all();
                }
                gdk::BUTTON_SECONDARY => {
                    p.selection.unselect_all();
                    p.popup_menu(&w, x, y);
                }
                _ => {}
            }
        });
        scroll.add_controller(click);
    }
    let m = me.clone();
    browser.selection.connect_selection_changed(move |_, _, _| {
        if let Some(p) = m() {
            p.render_foot();
            p.columns.inspect(p.selected());
        }
    });
    let m = me.clone();
    look.connect_step(move |by| m().and_then(|p| p.step(by)));
    let m = me.clone();
    look.connect_closed(move || {
        if let Some(p) = m() {
            p.focus_items();
        }
    });
    let weak = Rc::downgrade(&files);
    ops.add_drop(&root, move || weak.upgrade()?.folder(), false, hint);

    // Density by the page's own width: the phone's pane takes some of the window.
    let set_level: Rc<dyn Fn(u8)> = {
        let m = me.clone();
        Rc::new(move |l| {
            if let Some(p) = m() {
                p.level.set(l);
                p.lay_out();
                p.render();
            }
        })
    };
    for (max, l) in [(PLACES_BESIDE_PX, 1u8), (COMPACT_PX, 2), (TINY_PX, 3)] {
        let bp = adw::Breakpoint::new(adw::BreakpointCondition::new_length(adw::BreakpointConditionLengthType::MaxWidth, max, adw::LengthUnit::Px));
        let f = Rc::clone(&set_level);
        bp.connect_apply(move |_| f(l));
        let f = Rc::clone(&set_level);
        bp.connect_unapply(move |_| f(0));
        bin.add_breakpoint(bp);
    }
    let m = me.clone();
    page.connect_narrow(move |_| {
        if let Some(p) = m() {
            p.lay_out();
        }
    });

    // ---- Live sources ----
    let m = me.clone();
    browser.connect(move |ev| {
        let Some(p) = m() else { return };
        match ev {
            BrowserEvent::Changed => p.render(),
            BrowserEvent::Leaving => p.refocus.set(p.body.focus_child().is_some()),
            BrowserEvent::QueryCleared => p.search.set_text(""),
        }
    });
    let m = me.clone();
    ops.connect(move |ev| {
        if let (OpsEvent::Changed, Some(p)) = (ev, m()) {
            p.reload();
            p.ov.load_storage();
        }
    });
    let m = me.clone();
    ov.connect(move || {
        if let Some(p) = m() {
            p.render_foot();
            p.render_access();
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
            p.refresh();
        }
        p.render();
        p.places.render();
    });
    let m = me.clone();
    ctx.state.listen(move |_, ch| {
        if ch.contains(crate::state::Changes::CAPS) {
            if let Some(p) = m() {
                p.places.render();
            }
        }
    });

    files.lay_out();
    if files.live() {
        files.refresh();
    }
    files.render();
    if ops.demo {
        files.scenes();
    }
    let keep = RefCell::new(Some((files, transfers)));
    page.root.connect_destroy(move |_| {
        keep.take();
    });
    page
}

impl Files {
    fn act(&self, name: &str) {
        if self.actions.is_action_enabled(name) {
            self.actions.activate_action(name, None);
        }
    }

    fn refresh(self: &Rc<Self>) {
        self.load();
        self.ov.load_storage();
        self.ov.load();
    }

    /// Another phone is the active one: nothing listed here is on it.
    fn forget_phone(self: &Rc<Self>) {
        if self.demo {
            return;
        }
        self.look.forget();
        self.forget();
        self.ov.forget();
        self.columns.forget();
        self.was_live.set(false);
        self.places.render();
        self.render();
    }

    /// Chooses how files are shown. Folders share the choice, a type of files has its own.
    fn show_as(self: &Rc<Self>, v: View) {
        if self.view() == v {
            return self.render();
        }
        if self.folder().is_none() {
            return self.set_view(v);
        }
        self.folder_view.set(Some(v));
        self.ctx.update_settings(|s| {
            s.extra.insert(KEY_VIEW.to_owned(), view_id(v).into());
        });
        self.render();
    }

    /// What the toolbar and the frame around the listing hold at this width.
    fn lay_out(&self) {
        let level = self.level.get();
        let window = self.page.upgrade().is_some_and(|p| p.is_narrow());
        let tight = window || level >= 2;
        let beside = level == 0;
        self.side.set_visible(beside);
        let on = self.listing.get();
        self.places_group.root.set_visible(on && !beside);
        // The smallest page keeps the places, the title and the menu, which has the rest.
        let tiny = level >= 3;
        self.way.root.set_visible(on && !tiny);
        self.upload_btn.set_visible(!tiny);
        self.change.root.set_visible(on);
        self.tools_search.set_visible(on && beside && !window);
        let holder = self.places_pop.child().and_downcast::<gtk::Box>();
        let home = if beside { Some(self.side.clone()) } else { holder };
        if let Some(to) = home.filter(|t| self.places.root.parent().as_ref() != Some(t.upcast_ref())) {
            self.places.root.unparent_from_box();
            to.append(&self.places.root);
        }
        self.forward_btn.set_visible(!tight);
        self.view_group.root.set_visible(on && !tight);
        self.new_btn.set_visible(!tight);
        self.search_group.root.set_visible(on && !tiny && (!beside || window));
        self.search_under.set(!beside || window);
        self.place_search();
    }

    fn show_listing(&self, on: bool) {
        self.whole.set_visible_child_name(if on { "files" } else { "offline" });
        if self.listing.replace(on) != on {
            self.lay_out();
        }
    }

    /// The field is in the toolbar, or under it once it was asked for.
    fn place_search(&self) {
        let under = self.search_under.get();
        let home = if under { &self.search_row } else { &self.tools_search };
        if self.search.parent().as_ref() != Some(home.upcast_ref()) {
            self.search.unparent_from_box();
            self.search.set_hexpand(under);
            home.append(&self.search);
        }
        self.search_row.set_visible(self.listing.get() && under && (self.search_btn.is_active() || !self.search.text().is_empty()));
    }

    // -----------------------------------------------------------------------------------------
    // Rendering
    // -----------------------------------------------------------------------------------------

    fn render(self: &Rc<Self>) {
        let link = self.link.get();
        let known = self.loaded.borrow().is_some();
        let on = link == Link::Live || (link == Link::Waiting && known);
        self.show_listing(on);
        self.update_actions();
        if !on {
            self.offline.update(link);
            self.look.close();
            self.stale.hide();
            self.access.hide();
            if let Some(p) = self.page.upgrade() {
                p.set_title("Files");
            }
            return;
        }
        let place = self.place.borrow().clone();
        self.places.select(&place);
        let title = match &place {
            Place::Folder(p) if p == "/" => "All files".to_owned(),
            Place::Folder(p) => folder_name(p),
            Place::Kind(k) => KINDS[*k].label.to_owned(),
        };
        if let Some(p) = self.page.upgrade() {
            p.set_title(&title);
        }
        self.render_crumbs(&place);
        self.render_access();
        let failed = self.error.borrow().clone().filter(|_| self.live() && self.is_current());
        match failed {
            Some(e) => self.stale.show(NoticeKind::Bad, &format!("Couldn't refresh, this is the last known list. {e}"), "Try again"),
            None => self.stale.hide(),
        }

        let in_folder = place.folder().is_some();
        // Search answers come from many folders: a table names them.
        let found = self.results.borrow().is_some();
        let view = match self.view() {
            View::Columns if !in_folder || found => View::List,
            v => v,
        };
        for (b, v) in self.views.iter().zip([View::List, View::Grid, View::Columns]) {
            if v == view && !b.is_active() {
                b.set_active(true);
            }
        }
        self.views[2].set_sensitive(in_folder && !found);
        let hint = match &place {
            Place::Folder(_) => "Filter this folder",
            Place::Kind(k) => search_hint(*k),
        };
        if self.search.placeholder_text().as_deref() != Some(hint) {
            self.search.set_placeholder_text(Some(hint));
            self.search.set_tooltip_text(Some(if in_folder { "Filters as you type. Enter searches the folders below too" } else { hint }));
        }
        let (by, down) = self.sort.get();
        let sortable = in_folder && !found;
        let level = self.level.get();
        self.head_place.set_visible(!sortable && level < 2);
        self.head_kind.set_visible(sortable && level < 2);
        self.head_btns[1].0.set_visible(level < 3);
        for (b, sort, arrow) in &self.head_btns {
            let on = sortable && *sort == by;
            arrow.set_visible(on);
            arrow.set_path(if down { ic::DOWN } else { "M6 15l6-6 6 6" });
            b.set_can_target(sortable);
            b.set_focusable(sortable);
            if on {
                b.add_css_class("on");
            } else {
                b.remove_css_class("on");
            }
        }

        let query = self.query.borrow().trim().to_owned();
        if !self.is_current() && !found {
            // The old place's rows must not be clickable under the new place's name.
            if view == View::Columns {
                self.columns.sync(&place, true);
            }
            match self.error.borrow().as_deref() {
                Some(e) => self.show_status(ic::WARN, "Couldn't read this", e, Some(("Try again", "refresh"))),
                None if view == View::Columns => {
                    self.use_model(View::Columns);
                    self.body.set_visible_child_name("columns");
                }
                None => self.body.set_visible_child_name(if self.slow.get() { "loading" } else { "blank" }),
            }
            self.apply(Vec::new());
            return self.render_foot();
        }
        let wanted = self.wanted();
        let none = wanted.is_empty();
        self.apply(wanted);
        self.use_model(view);
        if view == View::Columns {
            // An empty folder is an empty column.
            self.columns.sync(&place, self.loading.get() && none);
            self.body.set_visible_child_name("columns");
            self.settle_focus();
        } else if none && self.loading.get() {
            self.body.set_visible_child_name(if self.slow.get() { "loading" } else { "blank" });
        } else if none {
            match (found, in_folder, query.is_empty()) {
                (true, _, _) => self.show_status(ic::SEARCH, "Nothing found", "No name in this folder or below it has these words.", None),
                (_, true, false) => self.show_status(
                    ic::SEARCH,
                    "Not in this folder",
                    "The phone can also look inside every folder below this one.",
                    Some(("Search inside folders", "search")),
                ),
                (_, false, false) => self.show_status(ic::SEARCH, "Nothing found", "No name here has these words.", None),
                (_, true, true) => {
                    self.show_status(ic::FOLDER, "This folder is empty", "Drop files here to copy them to the phone.", Some(("Upload files", "upload")))
                }
                (_, false, true) => self.show_status(ic::DOC, "Nothing here yet", "The phone has no files of this kind.", None),
            }
        } else {
            self.body.set_visible_child_name(view_id(view));
            self.settle_focus();
        }
        self.render_foot();
    }

    /// Only the view on screen holds the model: the others would build cells for nothing.
    fn use_model(&self, view: View) {
        let model = Some(&self.selection);
        let none = None::<&gtk::MultiSelection>;
        for v in [View::List, View::Grid, View::Columns] {
            let on = v == view;
            let has = match v {
                View::List => self.list.model().is_some(),
                View::Grid => self.grid.model().is_some(),
                View::Columns => self.columns.last.model().is_some(),
            };
            if on == has {
                continue;
            }
            let m = if on { model } else { none };
            match v {
                View::List => self.list.set_model(m),
                View::Grid => self.grid.set_model(m),
                View::Columns => self.columns.last.set_model(m),
            }
        }
    }

    fn render_access(&self) {
        let off = self.live() && self.ov.storage.borrow().as_ref().is_some_and(|s| !s.all_files_access);
        if off {
            self.access.show(NoticeKind::Wait, ALL_FILES_TEXT, "Check again");
        } else {
            self.access.hide();
        }
    }

    /// The view on screen (a table stands in for columns where those make no sense).
    fn shown_view(&self) -> View {
        view_of(self.body.visible_child_name().as_deref()).unwrap_or_else(|| self.view())
    }

    /// Selects the folder just left, and keeps the keyboard in the listing across a navigation.
    fn settle_focus(self: &Rc<Self>) {
        let wanted = self.reveal.borrow().clone();
        let pos = wanted.as_ref().and_then(|w| self.shown.borrow().iter().position(|i| i.path == *w));
        if pos.is_none() && self.loading.get() {
            return; // it may be on a later page
        }
        self.reveal.replace(None);
        let refocus = self.refocus.replace(false);
        if (pos.is_none() && !refocus) || self.shown.borrow().is_empty() {
            return;
        }
        let at = pos.unwrap_or(0) as u32;
        let mut flags = gtk::ListScrollFlags::NONE;
        if pos.is_some() {
            flags |= gtk::ListScrollFlags::SELECT;
        }
        if refocus {
            flags |= gtk::ListScrollFlags::FOCUS;
        }
        let weak = Rc::downgrade(self);
        // After the view has laid out its new rows.
        glib::idle_add_local_once(move || {
            if let Some(p) = weak.upgrade() {
                p.scroll_to(at, flags);
            }
        });
    }

    fn scroll_to(&self, at: u32, flags: gtk::ListScrollFlags) {
        if at >= self.store.n_items() {
            return;
        }
        match self.shown_view() {
            View::List => self.list.scroll_to(at, flags, None),
            View::Grid => self.grid.scroll_to(at, flags, None),
            View::Columns => self.columns.last.scroll_to(at, flags, None),
        }
    }

    fn focus_items(&self) {
        match self.shown_view() {
            View::List => self.list.grab_focus(),
            View::Grid => self.grid.grab_focus(),
            View::Columns => self.columns.last.grab_focus(),
        };
    }

    fn show_status(self: &Rc<Self>, path: &'static str, title: &str, body: &str, action: Option<(&str, &'static str)>) {
        while let Some(c) = self.status_box.first_child() {
            self.status_box.remove(&c);
        }
        let b = action.map(|(label, name)| {
            let b = button(label, None, Kind::Normal);
            let weak = Rc::downgrade(self);
            b.connect_clicked(move |_| {
                if let Some(p) = weak.upgrade() {
                    p.act(name);
                }
            });
            b
        });
        self.status_box.append(&empty(path, title, body, b));
        self.body.set_visible_child_name("status");
    }

    fn render_crumbs(self: &Rc<Self>, place: &Place) {
        let phone = if self.demo { crate::design::demo::MAC_PHONE.to_owned() } else { self.ctx.state.with(|d| d.phone_name()) };
        let trail: Vec<(String, Option<String>)> = match place {
            Place::Kind(k) => vec![(phone, Some("/".to_owned())), (KINDS[*k].label.to_owned(), None)],
            Place::Folder(p) => policy::breadcrumbs(p, &phone).into_iter().map(|(l, p)| (l, Some(p))).collect(),
        };
        let key = format!("{trail:?}");
        if *self.crumb_key.borrow() == key {
            return;
        }
        self.crumb_key.replace(key);
        while let Some(c) = self.crumbs.first_child() {
            self.crumbs.remove(&c);
        }
        let hint = drop_hint(&self.drop_line, &self.root);
        let last = trail.len().saturating_sub(1);
        for (i, (label, path)) in trail.into_iter().enumerate() {
            if i > 0 {
                let sep = icon(ic::CHEVRON, 10).weight(2.4);
                sep.set_tint(Tint::Muted);
                self.crumbs.append(&sep);
            }
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 5);
            if i == 0 {
                row.append(&tinted(ic::PHONE, 13, Tint::Muted).weight(2.0));
            } else if path.is_some() {
                row.append(&tinted(ic::FOLDER, 13, Tint::Files).weight(2.0));
            }
            let l = text(&label, &[]);
            l.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
            l.set_width_chars(label.chars().count().min(5) as i32);
            row.append(&l);
            let b = gtk::Button::builder().child(&row).build();
            b.add_css_class("mf-crumb");
            set_accessible_label(&b, &label, false);
            if i == last {
                b.add_css_class("here");
            }
            if let Some(path) = path {
                let (weak, to) = (Rc::downgrade(self), path.clone());
                b.connect_clicked(move |_| {
                    if let Some(p) = weak.upgrade() {
                        p.go(Place::Folder(to.clone()));
                    }
                });
                self.add_drop(&b, move || Some(path.clone()), true, Rc::clone(&hint));
            } else {
                b.set_can_target(false);
                b.set_focusable(false);
            }
            self.crumbs.append(&b);
        }
    }

    fn render_foot(&self) {
        let picked = self.selected();
        let n = self.shown.borrow().len();
        let text = if !picked.is_empty() {
            selection_text(&picked).replace(" · ", ", ")
        } else if self.link.get() == Link::Waiting {
            "Reconnecting to the phone…".to_owned()
        } else if let Some((r, more)) = self.results.borrow().as_ref() {
            if *more {
                format!("First {} matches here and below; add words to narrow it", group_digits(r.len()))
            } else {
                format!("{} here and below", if r.len() == 1 { "1 match".to_owned() } else { format!("{} matches", group_digits(r.len())) })
            }
        } else if n == 0 {
            String::new()
        } else if self.folder().is_some() && !self.query.borrow().trim().is_empty() {
            format!("{} here. Enter looks inside folders too", items_text(n))
        } else if self.folder().is_none() && self.total.get() > n {
            format!("{} of {}", group_digits(n), items_text(self.total.get()))
        } else {
            // The space left is beside the listing; without room for that column it stands here.
            match self.ov.storage.borrow().as_ref().filter(|_| self.level.get() > 0) {
                Some(s) => format!("{}, {} free", items_text(n), policy::format_bytes(s.free_bytes)),
                None => items_text(n),
            }
        };
        self.foot.set_text(&text);
        tick::show_all(&self.grid, !picked.is_empty());
        let rest = select_all_text(picked.len(), n, self.has_more());
        self.all_btn.set_visible(rest.is_some());
        self.save_btn.set_visible(!picked.is_empty());
        if let Some(s) = rest.filter(|s| self.all_btn.label().as_deref() != Some(*s)) {
            self.all_btn.set_label(s);
        }
        let busy = (self.loading.get() && self.slow.get() && n > 0) || self.more.get();
        self.busy.set_visible(busy);
        self.busy.set_spinning(busy);
        self.update_actions();
    }

    // -----------------------------------------------------------------------------------------
    // Actions
    // -----------------------------------------------------------------------------------------

    fn add_actions(self: &Rc<Self>, body: &gtk::Stack, page: &Rc<Page>) {
        type Act = fn(&Rc<Files>);
        let all: [(&str, Act); 17] = [
            ("select-all", |p| {
                if p.all_btn.has_focus() {
                    p.focus_items();
                }
                p.selection.select_all();
            }),
            ("open", |p| {
                let picked = p.selected();
                match picked.as_slice() {
                    [one] => p.open(one),
                    many if many.iter().all(|i| !i.is_dir) && many.len() <= 10 => many.iter().for_each(|i| p.open(i)),
                    _ => p.ctx.toast("Open up to 10 files, or one folder, at a time"),
                }
            }),
            ("look", |p| p.look_at_selected()),
            ("download", |p| p.download(p.selected())),
            ("save-as", |p| {
                if let [one] = p.selected().as_slice() {
                    p.save_as(one);
                }
            }),
            ("rename", |p| {
                if let [one] = p.selected().as_slice() {
                    p.ask_rename(one);
                }
            }),
            ("delete", |p| p.ask_delete(p.selected())),
            ("locate", |p| {
                if let [one] = p.selected().as_slice() {
                    p.locate(one);
                }
            }),
            ("new-folder", |p| {
                if let Some(dir) = p.folder() {
                    p.ask_new_folder(dir);
                }
            }),
            ("upload", |p| p.pick_upload(false)),
            ("upload-folder", |p| p.pick_upload(true)),
            ("search", |p| p.search_phone()),
            ("refresh", Files::refresh),
            ("back", |p| p.travel(true)),
            ("forward", |p| p.travel(false)),
            ("up", |p| p.up()),
            ("find", |p| {
                if p.search_under.get() {
                    p.search_btn.set_active(true);
                }
                p.search.grab_focus();
            }),
        ];
        for (name, f) in all {
            let a = gio::SimpleAction::new(name, None);
            let weak = Rc::downgrade(self);
            a.connect_activate(move |_, _| {
                if let Some(p) = weak.upgrade() {
                    f(&p);
                }
            });
            self.actions.add_action(&a);
        }
        // The toolbar is not inside the page: it needs the actions as well.
        self.root.insert_action_group("files", Some(&self.actions));
        page.toolbar.insert_action_group("files", Some(&self.actions));

        let keys = |w: &gtk::Widget, scope: gtk::ShortcutScope, map: &[(&str, &'static str)]| {
            let c = gtk::ShortcutController::new();
            c.set_scope(scope);
            if scope == gtk::ShortcutScope::Local {
                // Before the listing: space would select there.
                c.set_propagation_phase(gtk::PropagationPhase::Capture);
            }
            for (trigger, action) in map {
                let (group, action, outer) = (self.actions.clone(), *action, self.root.downgrade());
                let space = *trigger == "space";
                c.add_shortcut(gtk::Shortcut::new(
                    gtk::ShortcutTrigger::parse_string(trigger),
                    Some(gtk::CallbackAction::new(move |w, _| {
                        // A file's circle keeps its own space.
                        if space && w.root().and_then(|r| r.focus()).is_some_and(|f| f.is::<gtk::CheckButton>()) {
                            return glib::Propagation::Proceed;
                        }
                        if !outer.upgrade().is_some_and(|o| o.is_mapped()) || !group.is_action_enabled(action) {
                            return glib::Propagation::Proceed;
                        }
                        group.activate_action(action, None);
                        glib::Propagation::Stop
                    })),
                ));
            }
            w.add_controller(c);
        };
        // Anywhere on the page; the second set only where a text field is not being edited.
        keys(
            self.root.upcast_ref(),
            gtk::ShortcutScope::Managed,
            &[
                ("<Control>f", "find"),
                ("F5", "refresh"),
                ("<Control>r", "refresh"),
                ("<Alt>Left", "back"),
                ("<Alt>Right", "forward"),
                ("<Alt>Up", "up"),
                ("<Control><Shift>n", "new-folder"),
            ],
        );
        keys(
            body.upcast_ref(),
            gtk::ShortcutScope::Local,
            &[
                ("space", "look"),
                ("Delete", "delete"),
                ("F2", "rename"),
                ("BackSpace", "up"),
                ("<Control>s", "save-as"),
                ("<Alt>Down", "open"),
            ],
        );
        keys(self.columns.last.upcast_ref(), gtk::ShortcutScope::Local, &[("Left", "up"), ("Right", "open")]);
        // The menu key opens the menu of the selection.
        let c = gtk::ShortcutController::new();
        for t in ["Menu", "<Shift>F10"] {
            let weak = Rc::downgrade(self);
            c.add_shortcut(gtk::Shortcut::new(
                gtk::ShortcutTrigger::parse_string(t),
                Some(gtk::CallbackAction::new(move |w, _| {
                    let Some(p) = weak.upgrade().filter(|p| !p.selected().is_empty()) else { return glib::Propagation::Proceed };
                    let focus = w.root().and_then(|r| r.focus());
                    let at = focus.and_then(|f| f.compute_bounds(w)).map(|b| (b.x() + 60.0, b.y() + b.height() / 2.0)).unwrap_or((60.0, 60.0));
                    p.popup_menu(w, f64::from(at.0), f64::from(at.1));
                    glib::Propagation::Stop
                })),
            ));
        }
        body.add_controller(c);
    }

    fn update_actions(&self) {
        let picked = self.selected();
        let free = |i: &FileItem| !policy::is_protected_root(&i.path);
        let folder = self.folder();
        let elsewhere = folder.is_none() || self.results.borrow().is_some();
        let link = self.link.get();
        let on_page = link == Link::Live || (link == Link::Waiting && self.loaded.borrow().is_some());
        let into = on_page && folder.is_some();
        for (name, on) in [
            ("open", !picked.is_empty()),
            ("look", picked.len() == 1),
            ("download", !picked.is_empty()),
            ("save-as", matches!(picked.as_slice(), [i] if !i.is_dir)),
            ("rename", matches!(picked.as_slice(), [i] if free(i))),
            ("delete", !picked.is_empty() && picked.iter().all(free)),
            ("locate", picked.len() == 1 && elsewhere),
            ("new-folder", into),
            ("upload", into),
            ("upload-folder", into),
            ("back", on_page && !self.back.borrow().is_empty()),
            ("forward", on_page && !self.forward.borrow().is_empty()),
            ("up", on_page && folder.as_deref().is_some_and(|f| f != "/")),
        ] {
            if let Some(a) = self.actions.lookup_action(name).and_downcast::<gio::SimpleAction>() {
                a.set_enabled(on);
            }
        }
        self.upload_btn.set_sensitive(into);
        self.new_btn.set_sensitive(into);
        let need = if on_page { "Open a folder to add something to it" } else { "Connect the phone first" };
        for (b, s) in [(&self.upload_btn, "Upload files into this folder"), (&self.new_btn, "New folder (Ctrl+Shift+N)")] {
            b.set_tooltip_text(Some(if into { s } else { need }));
        }
    }

    fn pick_upload(self: &Rc<Self>, folders: bool) {
        if let Some(dir) = self.folder() {
            self.choose_upload(dir, folders);
        }
    }

    fn look_at_selected(self: &Rc<Self>) {
        if let [one] = self.selected().as_slice() {
            self.look.show(one);
        }
    }

    /// Moves the selection by one, for Quick Look.
    fn step(self: &Rc<Self>, by: i32) -> Option<FileItem> {
        let set = self.selection.selection();
        let at = if set.is_empty() { 0 } else { set.nth(0) as i32 };
        let to = at + by;
        let item = usize::try_from(to).ok().and_then(|n| self.shown.borrow().get(n).cloned())?;
        self.selection.select_item(to as u32, true);
        self.scroll_to(to as u32, gtk::ListScrollFlags::NONE);
        Some(item)
    }

    /// Everything that can be done now: with the selection, else with the folder. The toolbar's
    /// menu has both, and what had no room beside it.
    fn menu_items(self: &Rc<Self>, whole: bool) -> Vec<MenuItem> {
        let item = |label: &str, path: Option<&'static str>, name: &'static str| {
            let weak = Rc::downgrade(self);
            MenuItem::new(label, path, move || {
                if let Some(p) = weak.upgrade() {
                    p.act(name);
                }
            })
            .enabled(self.actions.is_action_enabled(name))
        };
        let picked = self.selected();
        let mut v = Vec::new();
        if !picked.is_empty() {
            v.push(item("Open", None, "open"));
            if picked.len() == 1 {
                v.push(item("Quick Look", Some(ic::EYE), "look"));
            }
            v.push(item("Save to this computer", Some(ic::DOWNLOAD), "download"));
            if matches!(picked.as_slice(), [i] if !i.is_dir) {
                v.push(item("Save as…", None, "save-as"));
            }
            if self.actions.is_action_enabled("locate") {
                v.push(item("Show in its folder", Some(ic::FOLDER), "locate"));
            }
            v.push(MenuItem::Separator);
            if picked.len() == 1 {
                v.push(item("Rename…", Some(ic::EDIT), "rename"));
            }
            v.push(item("Delete…", Some(ic::TRASH), "delete").destructive());
            if !whole {
                return v;
            }
            v.push(MenuItem::Separator);
        }
        if whole && self.level.get() >= 3 {
            v.push(item("Back", Some(ic::BACK), "back"));
            v.push(item("Search", Some(ic::SEARCH), "find"));
            v.push(MenuItem::Separator);
        }
        if self.folder().is_some() {
            v.push(item("New folder…", Some(NEW_FOLDER_ICON), "new-folder"));
            v.push(item("Upload files…", Some(ic::UP), "upload"));
            v.push(item("Upload a folder…", None, "upload-folder"));
            v.push(MenuItem::Separator);
            let (by, _) = self.sort.get();
            for (label, s) in [("Sort by name", SortBy::Name), ("Sort by date", SortBy::Date), ("Sort by size", SortBy::Size)] {
                let weak = Rc::downgrade(self);
                let m = MenuItem::new(label, None, move || {
                    if let Some(p) = weak.upgrade() {
                        p.sort_by(s);
                    }
                });
                v.push(m.checked(s == by));
            }
            v.push(MenuItem::Separator);
        }
        if whole && !self.view_group.root.is_visible() {
            let now = self.shown_view();
            for (label, view) in [("As a list", View::List), ("As icons", View::Grid), ("In columns", View::Columns)] {
                if view == View::Columns && self.folder().is_none() {
                    continue;
                }
                let weak = Rc::downgrade(self);
                let m = MenuItem::new(label, None, move || {
                    if let Some(p) = weak.upgrade() {
                        p.show_as(view);
                    }
                });
                v.push(m.checked(view == now));
            }
            v.push(MenuItem::Separator);
        }
        v.push(item("Refresh", Some(ic::ROTATE), "refresh"));
        v
    }

    fn popup_menu(self: &Rc<Self>, on: &gtk::Widget, x: f64, y: f64) {
        popup_at(on, x, y, &self.menu_items(false));
    }

    /// The circle, the menu, drag out and drop on folders for one recycled cell.
    fn wire_cell(self: &Rc<Self>, cell: &Rc<FileCell>, li: &gtk::ListItem, view: View) {
        if let Some(t) = &cell.tick {
            tick::follow(t, li, &self.selection);
        }
        let click = gtk::GestureClick::new();
        click.set_button(gdk::BUTTON_SECONDARY);
        let (weak, item) = (Rc::downgrade(self), li.downgrade());
        click.connect_pressed(move |g, _, x, y| {
            let (Some(p), Some(li), Some(w)) = (weak.upgrade(), item.upgrade(), g.widget()) else { return };
            g.set_state(gtk::EventSequenceState::Claimed);
            // The menu speaks about the selection; a click outside it moves the selection here.
            if !p.selection.is_selected(li.position()) {
                p.selection.select_item(li.position(), true);
            }
            p.popup_menu(&w, x, y);
        });
        cell.root.add_controller(click);
        if view == View::Columns {
            // One click opens a folder's column.
            let into = gtk::GestureClick::new();
            into.set_button(gdk::BUTTON_PRIMARY);
            let (weak, c) = (Rc::downgrade(self), Rc::downgrade(cell));
            into.connect_released(move |g, _, _, _| {
                let plain = (g.current_event_state() & gtk::accelerator_get_default_mod_mask()).is_empty();
                let item = c.upgrade().and_then(|c| c.item.borrow().clone()).filter(|i| plain && i.is_dir);
                if let (Some(p), Some(i)) = (weak.upgrade(), item) {
                    p.go(Place::Folder(i.path));
                }
            });
            cell.root.add_controller(into);
        }

        let (weak, c, item) = (Rc::downgrade(self), Rc::downgrade(cell), li.downgrade());
        let what = move || {
            let (p, c, li) = (weak.upgrade()?, c.upgrade()?, item.upgrade()?);
            Some(if p.selection.is_selected(li.position()) { p.selected() } else { vec![c.item.borrow().clone()?] })
        };
        let c = Rc::downgrade(cell);
        drag_files(&self.browser, &cell.root, what, move || c.upgrade()?.drag_icon());
        let c = Rc::downgrade(cell);
        self.add_drop(
            &cell.root,
            move || {
                let c = c.upgrade()?;
                let i = c.item.borrow();
                i.as_ref().filter(|i| i.is_dir).map(|i| i.path.clone())
            },
            true,
            drop_hint(&self.drop_line, &self.root),
        );
    }
}

/// States for the design pictures (`linux/scripts/design-shots.sh`).
impl Files {
    fn scenes(self: &Rc<Self>) {
        let add = |name: &'static str, f: fn(&Rc<Files>)| {
            let weak = Rc::downgrade(self);
            crate::design::snapshot::scene(crate::ui::Section::Files, name, move || {
                if let Some(p) = weak.upgrade() {
                    f(&p);
                }
            });
        };
        add("selected", |p| {
            p.selection.select_range(8, 2, true);
        });
        add("folder", |p| p.go(Place::Folder("/DCIM/Camera".into())));
        add("icons", |p| p.show_as(View::Grid));
        add("columns", |p| p.show_as(View::Columns));
        add("columns-file", |p| p.pick_sample(".jpg"));
        add("look", |p| {
            p.show_as(View::List);
            p.pick_sample(".jpg");
            p.look_at_selected();
        });
        add("look-facts", |p| {
            p.pick_sample(".pdf");
            p.look_at_selected();
        });
        add("videos", |p| {
            p.look.close();
            p.go(Place::Kind(2));
        });
        add("recent", |p| p.go(Place::Kind(0)));
        add("nothing", |p| {
            p.go(Place::Folder("/Download".into()));
            p.search_btn.set_active(true);
            p.search.set_text("holiday");
        });
        add("notices", |p| {
            p.search.set_text("");
            p.search_btn.set_active(false);
            p.stale.show(NoticeKind::Bad, "Couldn't refresh, this is the last known list. The phone didn't answer in time", "Try again");
            p.access.show(NoticeKind::Wait, ALL_FILES_TEXT, "Check again");
        });
        add("offline", |p| {
            p.show_listing(false);
            p.stale.hide();
            p.access.hide();
            p.offline.update(Link::Unpaired);
        });
        add("again", |p| p.go(Place::root()));
    }

    fn pick_sample(&self, end: &str) {
        let at = self.shown.borrow().iter().position(|i| i.name.ends_with(end));
        if let Some(n) = at {
            self.selection.select_item(n as u32, true);
        }
    }
}

/// Lets the files `what` names be dragged out of `w`, onto a folder here or into another app.
pub(super) fn drag_files(
    ops: &Rc<Ops>,
    w: &impl IsA<gtk::Widget>,
    what: impl Fn() -> Option<Vec<FileItem>> + 'static,
    picture: impl Fn() -> Option<gdk::Paintable> + 'static,
) {
    let drag = gtk::DragSource::new();
    drag.set_actions(gdk::DragAction::COPY);
    let o = Rc::clone(ops);
    drag.connect_prepare(move |_, _, _| if o.demo || !o.live() { None } else { o.drag_content(what()?) });
    drag.connect_drag_begin(move |src, _| src.set_icon(picture().as_ref(), 0, 0));
    let o = Rc::clone(ops);
    drag.connect_drag_end(move |_, _, _| {
        o.dragging.replace(None);
    });
    w.add_controller(drag);
}

/// Whether a file of the listing in `w` is at this point.
fn on_item(w: &gtk::Widget, x: f64, y: f64) -> bool {
    let mut at = w.pick(x, y, gtk::PickFlags::DEFAULT);
    while let Some(c) = at.filter(|c| c != w) {
        if matches!(c.css_name().as_str(), "row" | "child") {
            return true;
        }
        at = c.parent();
    }
    false
}

/// A menu at a point of `on`.
pub(super) fn popup_at(on: &gtk::Widget, x: f64, y: f64, items: &[MenuItem]) {
    let pop = menu_popover(items);
    pop.set_halign(gtk::Align::Start);
    pop.set_hexpand(false);
    pop.set_parent(on);
    pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    pop.connect_closed(|pop| {
        let pop = pop.clone();
        glib::idle_add_local_once(move || pop.unparent());
    });
    pop.popup();
}

/// Takes a widget out of the box that holds it.
trait Unparent {
    fn unparent_from_box(&self);
}

impl<W: IsA<gtk::Widget>> Unparent for W {
    fn unparent_from_box(&self) {
        if let Some(b) = self.as_ref().parent().and_downcast::<gtk::Box>() {
            b.remove(self);
        }
    }
}

/// Styles of Files and Photos on top of the design's sheet (`@mac_*`).
const CSS: &str = r#"
.mf-side { border-right: 1px solid @mac_line; }
.mf-places { padding: 4px 10px 12px 14px; }
button.mac-nav.mf-place { min-height: 36px; padding: 0 12px; border-radius: 99px; font-size: 13.5px; }
button.mac-nav.fl-target, button.mf-crumb.fl-target { background-color: @mac_blue; color: @mac_on_blue; }
.mf-foot { padding: 10px 12px 4px 12px; }
.mf-free { font-size: 12.5px; font-weight: 600; }
button.mac-ib.mf-mini { min-width: 22px; min-height: 22px; }
.mf-head { padding: 0 34px 0 56px; min-height: 30px; border-bottom: 1px solid @mac_line; }
button.mf-col { min-height: 26px; padding: 0; border: none; border-radius: 5px; background: none; box-shadow: none; }
button.mf-col, .mf-col-label { font-size: 12px; font-weight: 500; color: @mac_mut; }
button.mf-col:hover, button.mf-col.on { color: @mac_ink; }
button.mf-col.on { font-weight: 600; }
listview.mf-list, gridview.mf-grid { background: none; color: @mac_ink; }
listview.mf-list { padding: 6px 16px 12px 16px; }
listview.mf-list > row { min-height: 44px; padding: 0; border-radius: 14px; background: none; outline-offset: -3px; }
listview.mf-list > row:hover { background-color: alpha(@mac_ink, 0.045); }
.mf-row { padding: 0 18px 0 10px; }
gridview.mf-grid { padding: 12px 16px 16px 16px; }
gridview.mf-grid > child { padding: 10px 6px; border-radius: 20px; background: none; outline-offset: -3px; }
gridview.mf-grid > child:hover { background-color: alpha(@mac_ink, 0.045); }
listview.mf-list > row:selected, gridview.mf-grid > child:selected, listview.mf-column > row:selected {
  background-color: @mac_sel; color: @mac_on_sel;
}
listview.mf-column.was > row:selected { background-color: @mac_ctl; color: @mac_ink; }
listview.mf-list > row:selected .mac-small { color: @mac_on_sel; }
listview.mf-list > row:focus-visible, gridview.mf-grid > child:focus-visible, listview.mf-column > row:focus-visible {
  outline: 2px solid alpha(@mac_blue, 0.75);
}
listview.mf-list > rubberband, gridview.mf-grid > rubberband, listview.mf-column > rubberband {
  background-color: alpha(@mac_blue, 0.18); border: 1px solid @mac_blue; border-radius: 4px;
}
/* The circle that selects. The room around it is its own: a miss doesn't land on the file. */
.mf-row checkbutton.fl-tick, .mf-tile checkbutton.fl-tick { padding: 8px; border-spacing: 0; border-radius: 99px; }
.mf-row checkbutton.fl-tick { margin: 0 -8px; }
.mf-tile checkbutton.fl-tick { opacity: 0; transition: opacity 120ms ease; }
gridview.mf-grid > child:hover checkbutton.fl-tick, gridview.mf-grid.fl-picking checkbutton.fl-tick,
.mf-tile checkbutton.fl-tick:focus-visible { opacity: 1; }
.mf-row checkbutton.fl-tick:focus-visible, .mf-tile checkbutton.fl-tick:focus-visible { outline: 2px solid alpha(@mac_blue, 0.75); outline-offset: -5px; }
.mf-row .fl-tick check, .mf-tile .fl-tick check {
  min-width: 14px; min-height: 14px; padding: 3px; border: none; border-radius: 99px;
  background: none; box-shadow: inset 0 0 0 1.5px @mac_mut; color: @mac_on_blue;
}
.mf-row .fl-tick:hover check { box-shadow: inset 0 0 0 1.5px @mac_ink; }
/* On any picture. */
.mf-tile .fl-tick check { background-color: alpha(@mac_bg, 0.72); box-shadow: inset 0 0 0 1.5px @mac_ink; }
.mf-row .fl-tick check:checked, .mf-tile .fl-tick check:checked { background-color: @mac_blue; box-shadow: none; }
.mf-row .mf-pic { border-radius: 8px; }
.mf-line .mf-pic { border-radius: 6px; }
.mf-tile .mf-pic { border-radius: 14px; }
.mf-pic.filled { background-color: @mac_ctl; }
.mf-tile .mf-name { font-size: 13px; }
.mf-play { min-width: 24px; min-height: 24px; border-radius: 99px; background-color: rgba(0,0,0,.55); color: white; }
.mf-row.fl-target, .mf-tile.fl-target, .mf-line.fl-target { background-color: alpha(@mac_blue, 0.35); border-radius: 14px; }
listview.mf-column { background: none; color: @mac_ink; padding: 6px 8px; }
listview.mf-column > row { min-height: 34px; padding: 0; border-radius: 12px; background: none; outline-offset: -3px; }
listview.mf-column > row:hover { background-color: alpha(@mac_ink, 0.045); }
.mf-line { padding: 0 8px; }
.mf-pane { border-right: 1px solid @mac_line; }
.mf-inspect { padding: 22px 18px; }
.mf-foot-bar { min-height: 32px; padding: 0 18px 0 16px; border-top: 1px solid @mac_line; }
button.mf-crumb { min-height: 22px; padding: 0 6px; border: none; border-radius: 99px; background: none; box-shadow: none; font-size: 12px; font-weight: 450; color: @mac_mut; }
button.mf-crumb:hover { background-color: @mac_hover; color: @mac_ink; }
button.mf-crumb.here { color: @mac_ink; }
button.mf-crumb:focus-visible, button.mf-col:focus-visible { outline: 2px solid alpha(@mac_blue, 0.75); outline-offset: 0; }
overlay.mf-dropping { box-shadow: inset 0 0 0 2px @mac_blue; }
.mf-drop-line { padding: 9px 16px; margin-bottom: 48px; border-radius: 99px; font-weight: 550; }
.mf-transfer { padding: 7px 0; }

/* Quick Look and the viewer */
.mf-look { background-color: @mac_raised; border-radius: 24px; box-shadow: 0 0 0 1px @mac_line, 0 18px 60px rgba(0,0,0,.45); outline: none; }
.mf-viewer { background-color: @mac_bg; outline: none; }
.mf-look-head { padding: 10px 14px 10px 10px; border-bottom: 1px solid @mac_line; }
.mf-viewer picture { margin: 8px 24px 20px 24px; }
.mf-words { padding: 16px 20px; }
.mf-words-more { padding: 0 20px 16px 20px; }
.mf-plain { padding: 26px 34px 30px 26px; }
.mf-note { padding: 7px 14px; margin-bottom: 18px; }
button.mac-ib.mf-arrow { min-width: 36px; min-height: 36px; margin: 0 14px; background-color: @mac_glass; }
button.mac-ib.mf-arrow:disabled { opacity: 0; }
button.mf-play-big { min-width: 60px; min-height: 60px; padding: 0; border: none; border-radius: 99px; background: none; background-color: rgba(0,0,0,.55); box-shadow: none; color: white; }
button.mf-play-big:hover { background-color: rgba(0,0,0,.7); }

/* Photos */
.mp-strip { padding: 0 24px 8px 24px; }
.mp-strip.narrow { padding: 0 18px 8px 18px; }
listview.mp-days { background: none; padding: 0 20px 16px 20px; outline: none; }
listview.mp-days > row, listview.mp-days > row:hover { background: none; padding: 0; border-radius: 0; }
.mp-day { padding: 16px 4px 8px 4px; }
.mp-first .mp-day { padding-top: 6px; }
.mp-shot { border-radius: 10px; background-color: @mac_ctl; }
.mp-ring { border-radius: 10px; }
.mp-shot.at .mp-ring { border: 2px solid alpha(@mac_blue, 0.75); }
.mp-shot.on .mp-ring { border: 4px solid @mac_blue; }
.mp-tick { min-width: 20px; min-height: 20px; margin: 7px; border-radius: 99px; background-color: @mac_blue; color: @mac_on_blue; }
.mp-film { margin: 7px; padding: 2px 6px; border-radius: 99px; background-color: rgba(0,0,0,.55); color: white; }
gridview.mp-albums { background: none; padding: 4px 18px 16px 18px; color: @mac_ink; }
gridview.mp-albums > child { padding: 8px; border-radius: 24px; background: none; outline-offset: -3px; }
gridview.mp-albums > child:hover { background-color: alpha(@mac_ink, 0.045); }
gridview.mp-albums > child:focus-visible { outline: 2px solid alpha(@mac_blue, 0.75); }
.mp-cover { border-radius: 18px; background-color: @mac_ctl; }
"#;

pub(super) fn install_css() {
    thread_local! {
        static DONE: Cell<bool> = const { Cell::new(false) };
    }
    if DONE.with(|d| d.replace(true)) {
        return;
    }
    let Some(display) = gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 7);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn views_have_names_that_come_back() {
        for v in [View::List, View::Grid, View::Columns] {
            assert_eq!(view_of(Some(view_id(v))), Some(v));
        }
        assert_eq!(view_of(Some("status")), None);
        assert_eq!(view_of(None), None);
    }

    #[test]
    fn the_sheet_is_whole() {
        assert_eq!(CSS.matches('{').count(), CSS.matches('}').count());
    }
}

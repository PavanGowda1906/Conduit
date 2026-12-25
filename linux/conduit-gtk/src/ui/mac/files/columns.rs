//! One column per folder on the way, the folder on screen last, and beside it what the chosen file
//! is. The last column has the page's selection; the ones before it only lead back.

use super::cell::{look_of, FileCell, Shape, COLUMN_W};
use super::look::facts_of;
use super::drag_files;
use crate::design::mac::{button, small, tinted, wrapped, ic, Icon, Kind, Tint};
use crate::design::widgets::text;
use crate::features::policy;
use crate::ui::phonefs::ops::Hint;
use crate::ui::phonefs::thumbs::{ThumbKey, ThumbSlot, THUMB_TILE_PX};
use crate::ui::phonefs::{sort_items, Browser, Place, MAX_ENTRIES};
use conduit_ffi::FileItem;
use gtk::{gdk, gio, glib, prelude::*};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Entries read for a folder that was passed over (opened from a place, not by walking there).
const LEAD_PAGE: u32 = 1000;

/// A folder on the way.
struct Lead {
    path: String,
    root: gtk::Box,
    list: gtk::ListView,
    store: gio::ListStore,
    selection: gtk::SingleSelection,
    /// What it lists, for telling a change.
    items: RefCell<Vec<FileItem>>,
}

/// The facts of the chosen file, behind the last column.
struct Inspector {
    root: gtk::Box,
    picture: gtk::Picture,
    glyph: Icon,
    name: gtk::Label,
    facts: gtk::Label,
    key: RefCell<Option<ThumbKey>>,
    item: RefCell<Option<FileItem>>,
}

impl ThumbSlot for Inspector {
    fn key(&self) -> Option<ThumbKey> {
        self.key.borrow().clone()
    }

    fn set_thumb(&self, t: Option<&gdk::Texture>) {
        self.picture.set_paintable(t);
        self.picture.set_visible(t.is_some());
        self.glyph.set_visible(t.is_none());
    }
}

pub struct Columns {
    pub root: gtk::ScrolledWindow,
    /// The folder on screen; the page gives it its factory and its model.
    pub last: gtk::ListView,
    b: Rc<Browser>,
    hint: Hint,
    row: gtk::Box,
    pane: gtk::Box,
    empty: gtk::Label,
    leads: RefCell<Vec<Rc<Lead>>>,
    /// Folders being read for a column.
    asked: RefCell<HashSet<String>>,
    inspector: Rc<Inspector>,
}

/// The folders above `path`, the root first, each with the one that leads on (pure).
fn way(path: &str) -> Vec<(String, String)> {
    let mut all = vec!["/".to_owned()];
    for part in path.split('/').filter(|s| !s.is_empty()) {
        let next = policy::join_path(all.last().map_or("/", String::as_str), part);
        all.push(next);
    }
    all.windows(2).map(|w| (w[0].clone(), w[1].clone())).collect()
}

fn pane_around(list: &gtk::ListView) -> gtk::Box {
    let s = gtk::ScrolledWindow::new();
    s.add_css_class("mac-scroll");
    s.set_hscrollbar_policy(gtk::PolicyType::Never);
    s.set_vexpand(true);
    s.set_child(Some(list));
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    b.add_css_class("mf-pane");
    b.set_size_request(COLUMN_W, -1);
    b.append(&s);
    b
}

impl Columns {
    pub fn new(b: &Rc<Browser>, hint: Hint) -> Rc<Columns> {
        let last = gtk::ListView::new(None::<gtk::MultiSelection>, None::<gtk::SignalListItemFactory>);
        last.add_css_class("mf-column");
        last.set_enable_rubberband(true);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let pane = pane_around(&last);
        let empty = small("Empty");
        empty.set_xalign(0.5);
        empty.set_margin_top(18);
        empty.set_visible(false);
        pane.prepend(&empty);
        row.append(&pane);

        let side = gtk::Box::new(gtk::Orientation::Vertical, 6);
        side.add_css_class("mf-inspect");
        side.set_size_request(COLUMN_W, -1);
        side.set_hexpand(true);
        side.set_visible(false);
        let art = gtk::Overlay::new();
        let base = gtk::Box::new(gtk::Orientation::Vertical, 0);
        base.set_size_request(188, 150);
        art.set_child(Some(&base));
        let glyph = tinted(ic::DOC, 84, Tint::Muted).weight(0.9);
        let picture = gtk::Picture::new();
        picture.set_can_shrink(true);
        art.add_overlay(&glyph);
        art.add_overlay(&picture);
        art.set_halign(gtk::Align::Center);
        side.append(&art);
        let name = wrapped(text("", &["mac-strong"]));
        name.set_xalign(0.5);
        name.set_justify(gtk::Justification::Center);
        name.set_max_width_chars(24);
        name.set_margin_top(8);
        let facts = wrapped(small(""));
        facts.set_xalign(0.5);
        facts.set_justify(gtk::Justification::Center);
        facts.set_max_width_chars(26);
        side.append(&name);
        side.append(&facts);
        let acts = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        acts.set_halign(gtk::Align::Center);
        acts.set_margin_top(10);
        let (open, save) = (button("Open", None, Kind::Normal), button("Save", Some(ic::DOWNLOAD), Kind::Normal));
        acts.append(&open);
        acts.append(&save);
        side.append(&acts);
        row.append(&side);
        let inspector = Rc::new(Inspector {
            root: side,
            picture,
            glyph,
            name,
            facts,
            key: RefCell::new(None),
            item: RefCell::new(None),
        });
        for (b_, save_it) in [(&open, false), (&save, true)] {
            let (i, b) = (Rc::downgrade(&inspector), Rc::clone(b));
            b_.connect_clicked(move |_| {
                let item = i.upgrade().and_then(|i| i.item.borrow().clone());
                match item {
                    Some(i) if save_it => b.download(vec![i]),
                    Some(i) => b.open(&i),
                    None => {}
                }
            });
        }

        let root = gtk::ScrolledWindow::new();
        root.add_css_class("mac-scroll");
        root.set_vscrollbar_policy(gtk::PolicyType::Never);
        root.set_child(Some(&row));
        // The newest column is the one that matters.
        root.hadjustment().connect_upper_notify(|a| {
            let a = a.clone();
            // Told during the layout, which still settles: move after it.
            glib::timeout_add_local_once(std::time::Duration::from_millis(60), move || a.set_value(a.upper() - a.page_size()));
        });
        Rc::new(Columns {
            root,
            last,
            b: Rc::clone(b),
            hint,
            row,
            pane,
            empty,
            leads: RefCell::default(),
            asked: RefCell::default(),
            inspector,
        })
    }

    pub fn forget(&self) {
        for l in self.leads.take() {
            self.row.remove(&l.root);
        }
        self.asked.borrow_mut().clear();
        self.inspect(Vec::new());
    }

    /// The columns for `place`; `waiting`: what the last one lists is still on its way.
    pub fn sync(self: &Rc<Self>, place: &Place, waiting: bool) {
        let Some(path) = place.folder() else { return };
        let none = self.b.shown.borrow().is_empty() && !waiting;
        self.empty.set_visible(none);
        self.empty.set_text(if self.b.query.borrow().trim().is_empty() { "This folder is empty" } else { "No name here has these words" });
        let way = way(path);
        let mut leads = self.leads.borrow_mut();
        let same = leads.iter().zip(&way).take_while(|(l, (p, _))| l.path == *p).count();
        for l in leads.drain(same..) {
            self.row.remove(&l.root);
        }
        for (p, _) in way.iter().skip(same) {
            let l = self.lead(p);
            self.row.insert_child_after(&l.root, leads.last().map(|l| &l.root));
            leads.push(l);
        }
        for (l, (_, next)) in leads.iter().zip(&way) {
            self.fill(l, next);
        }
    }

    /// Lists a folder on the way with `next` chosen in it: what is known, else asks the phone.
    fn fill(self: &Rc<Self>, l: &Rc<Lead>, next: &str) {
        let known = self.b.cache.borrow().iter().find(|(p, _)| *p == l.path).map(|(_, v)| v.clone());
        let mut items = match known {
            Some(v) => v,
            None => {
                self.ask(&l.path);
                l.items.borrow().clone()
            }
        };
        let (by, down) = self.b.sort.get();
        sort_items(&mut items, by, down);
        if *l.items.borrow() != items {
            let fresh: Vec<glib::BoxedAnyObject> = items.iter().map(|i| glib::BoxedAnyObject::new(i.clone())).collect();
            l.store.splice(0, l.store.n_items(), &fresh);
            l.items.replace(items);
        }
        let at = l.items.borrow().iter().position(|i| i.path == next).map_or(gtk::INVALID_LIST_POSITION, |n| n as u32);
        if l.selection.selected() != at {
            l.selection.set_selected(at);
            if at != gtk::INVALID_LIST_POSITION {
                let list = l.list.downgrade();
                glib::idle_add_local_once(move || {
                    if let Some(list) = list.upgrade().filter(|l| l.model().is_some_and(|m| at < m.n_items())) {
                        list.scroll_to(at, gtk::ListScrollFlags::NONE, None);
                    }
                });
            }
        }
    }

    fn ask(self: &Rc<Self>, path: &str) {
        if self.b.demo {
            self.b.remember(path, &crate::ui::phonefs::demo::demo_dir(path));
            // Drawn with the next change; sample folders are known at once.
            let (weak, place) = (Rc::downgrade(self), self.b.place.borrow().clone());
            glib::idle_add_local_once(move || {
                if let Some(c) = weak.upgrade().filter(|c| *c.b.place.borrow() == place) {
                    c.sync(&place, false);
                }
            });
            return;
        }
        if !self.b.live() || !self.asked.borrow_mut().insert(path.to_owned()) {
            return;
        }
        let (weak, phone, dir, of) = (Rc::downgrade(self), self.b.ctx.hub.for_this_phone(), path.to_owned(), path.to_owned());
        self.b.ctx.hub.call(
            move |c| async move {
                let (mut out, mut offset) = (Vec::new(), 0u32);
                loop {
                    let p = c.vfs_list(dir.clone(), offset, LEAD_PAGE).await?;
                    let n = p.entries.len() as u32;
                    out.extend(p.entries);
                    if !p.has_more || n == 0 || out.len() >= MAX_ENTRIES {
                        return Ok(out);
                    }
                    offset = offset.saturating_add(n);
                }
            },
            move |r| {
                let Some(c) = weak.upgrade().filter(|_| phone.is_current()) else { return };
                c.asked.borrow_mut().remove(&of);
                // A folder that can't be read stays an empty column; the way back is there.
                if let Ok(items) = r {
                    c.b.remember(&of, &items);
                    let place = c.b.place.borrow().clone();
                    c.sync(&place, c.b.loading.get());
                }
            },
        );
    }

    fn lead(self: &Rc<Self>, path: &str) -> Rc<Lead> {
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let selection = gtk::SingleSelection::new(Some(store.clone()));
        selection.set_autoselect(false);
        selection.set_can_unselect(true);
        let f = gtk::SignalListItemFactory::new();
        let cells: Rc<RefCell<HashMap<gtk::ListItem, Rc<FileCell>>>> = Rc::default();
        let (weak, c) = (Rc::downgrade(self), Rc::clone(&cells));
        f.connect_setup(move |_, obj| {
            let (Some(me), Some(li)) = (weak.upgrade(), obj.downcast_ref::<gtk::ListItem>()) else { return };
            let cell = FileCell::new(Shape::Line);
            // Chosen with a click only: the keyboard is in the last column (Left goes back).
            li.set_selectable(false);
            li.set_focusable(false);
            let click = gtk::GestureClick::new();
            let (b, of) = (Rc::clone(&me.b), Rc::downgrade(&cell));
            click.connect_released(move |_, _, _, _| {
                let item = of.upgrade().and_then(|c| c.item.borrow().clone());
                match item {
                    Some(i) if i.is_dir => b.go(Place::Folder(i.path)),
                    Some(i) => b.locate(&i),
                    None => {}
                }
            });
            cell.root.add_controller(click);
            let (of, pic) = (Rc::downgrade(&cell), Rc::downgrade(&cell));
            drag_files(&me.b, &cell.root, move || Some(vec![of.upgrade()?.item.borrow().clone()?]), move || pic.upgrade()?.drag_icon());
            let of = Rc::downgrade(&cell);
            me.b.add_drop(
                &cell.root,
                move || of.upgrade()?.item.borrow().as_ref().filter(|i| i.is_dir).map(|i| i.path.clone()),
                true,
                Rc::clone(&me.hint),
            );
            li.set_child(Some(&cell.root));
            c.borrow_mut().insert(li.clone(), cell);
        });
        let (b, c) = (Rc::clone(&self.b), Rc::clone(&cells));
        f.connect_bind(move |_, obj| {
            let Some(li) = obj.downcast_ref::<gtk::ListItem>() else { return };
            let cell = c.borrow().get(li).map(Rc::clone);
            if let (Some(cell), Some(o)) = (cell, li.item().and_downcast::<glib::BoxedAnyObject>()) {
                let item = o.borrow::<FileItem>();
                cell.bind(&item, b.now(), &b.thumbs);
                li.set_accessible_label(&item.name);
            }
        });
        let (b, c) = (Rc::clone(&self.b), Rc::clone(&cells));
        f.connect_unbind(move |_, obj| {
            let cell = obj.downcast_ref::<gtk::ListItem>().and_then(|li| c.borrow().get(li).map(Rc::clone));
            if let Some(cell) = cell {
                cell.unbind(&b.thumbs);
            }
        });
        f.connect_teardown(move |_, obj| {
            if let Some(li) = obj.downcast_ref::<gtk::ListItem>() {
                cells.borrow_mut().remove(li);
            }
        });
        let list = gtk::ListView::new(Some(selection.clone()), Some(f));
        list.add_css_class("mf-column");
        list.add_css_class("was");
        list.set_can_focus(false);
        let root = pane_around(&list);
        Rc::new(Lead { path: path.to_owned(), root, list, store, selection, items: RefCell::default() })
    }

    /// The facts of `picked`, when it is one file.
    pub fn inspect(&self, picked: Vec<FileItem>) {
        let i = &self.inspector;
        let one = match picked.as_slice() {
            [f] if !f.is_dir => Some(f.clone()),
            _ => None,
        };
        if *i.item.borrow() == one {
            return;
        }
        if let Some(k) = i.key.take() {
            self.b.thumbs.drop_wish(&k, i);
        }
        i.root.set_visible(one.is_some());
        self.pane.set_hexpand(false);
        i.item.replace(one.clone());
        let Some(f) = one else { return };
        i.name.set_text(&f.name);
        i.facts.set_text(&facts_of(&f, self.b.now()).replace(" · ", "\n"));
        let (path, tint) = look_of(&f);
        i.glyph.set_path(path);
        i.glyph.set_tint(tint);
        i.set_thumb(None);
        let key = ThumbKey::of(&f, THUMB_TILE_PX);
        i.key.replace(key.clone());
        if let Some(k) = key {
            self.b.thumbs.want(k, i);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_way_leads_from_the_root() {
        assert!(way("/").is_empty());
        let w = way("/DCIM/Camera");
        assert_eq!(w, [("/".to_owned(), "/DCIM".to_owned()), ("/DCIM".to_owned(), "/DCIM/Camera".to_owned())]);
    }
}

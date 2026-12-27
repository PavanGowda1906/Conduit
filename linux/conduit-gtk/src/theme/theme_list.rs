//! The bundled terminal themes in Settings: every one of them, with rows only for those near the ones in
//! sight ([`gtk::ListView`] uses its rows again), so several hundred cost no more than a few.

use super::color::Rgb;
use super::store::StaticTheme;
use super::studio::dots;
use super::terminal::{Catalog, ModeFilter, TerminalTheme};
use crate::design::icon::{self, sym};
use crate::design::widgets::pixel::toggle_class;
use crate::design::widgets::text;
use adw::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

/// "Aa" on a theme's background, 44 x 30.
pub(super) struct Paper {
    pub root: gtk::Overlay,
    area: gtk::DrawingArea,
    letters: gtk::Label,
    color: Rc<Cell<Rgb>>,
}

impl Paper {
    pub fn new() -> Paper {
        let color = Rc::new(Cell::new(Rgb::BLACK));
        let area = gtk::DrawingArea::new();
        area.set_content_width(44);
        area.set_content_height(30);
        let bg = Rc::clone(&color);
        area.set_draw_func(move |_, cr, w, h| {
            let (w, h, r, pi) = (f64::from(w), f64::from(h), 10.0, std::f64::consts::PI);
            let bg = bg.get();
            cr.arc(w - r, r, r, -0.5 * pi, 0.0);
            cr.arc(w - r, h - r, r, 0.0, 0.5 * pi);
            cr.arc(r, h - r, r, 0.5 * pi, pi);
            cr.arc(r, r, r, pi, 1.5 * pi);
            cr.close_path();
            cr.set_source_rgb(bg.r, bg.g, bg.b);
            let _ = cr.fill();
        });
        let letters = text("Aa", &["cg-numeric", "cg-label"]);
        letters.set_halign(gtk::Align::Center);
        let root = gtk::Overlay::new();
        root.set_child(Some(&area));
        root.add_overlay(&letters);
        root.set_valign(gtk::Align::Center);
        Paper { root, area, letters, color }
    }

    pub fn set(&self, t: &TerminalTheme) {
        let part = |v: f64| (v.clamp(0.0, 1.0) * 65535.0) as u16;
        let fg = t.foreground;
        let ink = gtk::pango::AttrList::new();
        ink.insert(gtk::pango::AttrColor::new_foreground(part(fg.r), part(fg.g), part(fg.b)));
        self.letters.set_attributes(Some(&ink));
        self.color.set(t.background);
        self.area.queue_draw();
    }
}

/// `Nord · dark background`.
pub(super) fn describe(t: &TerminalTheme) -> String {
    format!("{} · {} background", t.name, if t.is_dark() { "dark" } else { "light" })
}

/// One row: "Aa" in the theme's colours, its name, its six hues and a tick while it is in use.
struct Row {
    root: gtk::Box,
    paper: Paper,
    name: gtk::Label,
    hues: Rc<Cell<[Rgb; 6]>>,
    dots: gtk::DrawingArea,
}

impl Row {
    fn new() -> Row {
        let paper = Paper::new();
        let name = text("", &["cg-row-title"]);
        name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        name.set_hexpand(true);
        let hues = Rc::new(Cell::new([Rgb::BLACK; 6]));
        let dots = dots(11, 6, {
            let hues = Rc::clone(&hues);
            move |i| hues.get()[i]
        });
        let tick = icon::icon(sym::CHECK, 16, true);
        tick.add_css_class("cs-theme-tick");
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        root.add_css_class("cs-theme-line");
        for w in [paper.root.upcast_ref::<gtk::Widget>(), name.upcast_ref(), dots.upcast_ref(), &tick] {
            root.append(w);
        }
        Row { root, paper, name, hues, dots }
    }

    fn set(&self, t: &TerminalTheme) {
        self.paper.set(t);
        self.name.set_text(&t.name);
        let mut hues = [Rgb::BLACK; 6];
        for (h, c) in hues.iter_mut().zip(t.ansi.iter().skip(1)) {
            *h = *c;
        }
        self.hues.set(hues);
        self.dots.queue_draw();
        self.root.set_tooltip_text(Some(&describe(t)));
    }
}

/// The names to list: all that match, the theme in use when the list was opened first.
pub(super) fn names(catalog: &Catalog, query: &str, filter: ModeFilter, first: Option<&str>) -> Vec<String> {
    let mut hits = catalog.search(query, filter);
    hits.sort_by_key(|t| Some(t.name.as_str()) != first);
    hits.into_iter().map(|t| t.name.clone()).collect()
}

pub(super) struct ThemeListView {
    pub view: gtk::ListView,
    names: gtk::StringList,
    /// The catalog it was filled from, to fill it again only when that changes.
    built: RefCell<Weak<Catalog>>,
    rows: RefCell<HashMap<gtk::ListItem, Rc<Row>>>,
    current: RefCell<Option<String>>,
}

impl ThemeListView {
    /// The list and the well it scrolls in, `height` tall. `picked` gets the name of a chosen theme.
    pub fn new(height: i32, picked: impl Fn(&str) + 'static) -> (Rc<ThemeListView>, gtk::ScrolledWindow) {
        let names = gtk::StringList::new(&[]);
        let view = gtk::ListView::new(Some(gtk::NoSelection::new(Some(names.clone()))), None::<gtk::SignalListItemFactory>);
        view.set_single_click_activate(true);
        view.add_css_class("cs-theme-list");
        crate::design::widgets::set_accessible_label(&view, "Terminal themes", false);
        let well = gtk::ScrolledWindow::new();
        well.add_css_class("cs-well");
        well.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        well.set_min_content_height(height);
        well.set_child(Some(&view));
        let me = Rc::new(ThemeListView {
            view,
            names,
            built: RefCell::new(Weak::new()),
            rows: RefCell::default(),
            current: RefCell::default(),
        });
        me.view.set_factory(Some(&me.factory()));
        let list = me.names.clone();
        me.view.connect_activate(move |_, i| {
            if let Some(name) = list.string(i) {
                picked(&name);
            }
        });
        (me, well)
    }

    fn factory(self: &Rc<Self>) -> gtk::SignalListItemFactory {
        let f = gtk::SignalListItemFactory::new();
        let weak = Rc::downgrade(self);
        f.connect_setup(move |_, obj| {
            let (Some(l), Some(li)) = (weak.upgrade(), obj.downcast_ref::<gtk::ListItem>()) else { return };
            let row = Rc::new(Row::new());
            li.set_child(Some(&row.root));
            l.rows.borrow_mut().insert(li.clone(), row);
        });
        let weak = Rc::downgrade(self);
        f.connect_bind(move |_, obj| {
            let (Some(l), Some(li)) = (weak.upgrade(), obj.downcast_ref::<gtk::ListItem>()) else { return };
            let Some(name) = li.item().and_downcast::<gtk::StringObject>().map(|s| s.string()) else { return };
            let (row, catalog) = (l.rows.borrow().get(li).map(Rc::clone), l.built.borrow().upgrade());
            let (Some(row), Some(t)) = (row, catalog.as_ref().and_then(|c| c.find_bundled(&name))) else { return };
            row.set(t);
            toggle_class(&row.root, "cs-selected", l.current.borrow().as_deref() == Some(&*name));
            li.set_accessible_label(&name);
        });
        let weak = Rc::downgrade(self);
        f.connect_teardown(move |_, obj| {
            if let (Some(l), Some(li)) = (weak.upgrade(), obj.downcast_ref::<gtk::ListItem>()) {
                l.rows.borrow_mut().remove(li);
            }
        });
        f
    }

    pub fn stale(&self, catalog: &Rc<Catalog>) -> bool {
        self.built.borrow().upgrade().is_none_or(|c| !Rc::ptr_eq(&c, catalog))
    }

    pub fn fill(&self, catalog: &Rc<Catalog>, names: &[String]) {
        self.built.replace(Rc::downgrade(catalog));
        let new: Vec<&str> = names.iter().map(String::as_str).collect();
        self.names.splice(0, self.names.n_items(), &new);
        if !new.is_empty() {
            self.view.scroll_to(0, gtk::ListScrollFlags::NONE, None);
        }
    }

    /// Ticks the theme in use.
    pub fn mark(&self, current: &StaticTheme) {
        let name = match current {
            StaticTheme::Terminal(n) => Some(n.clone()),
            _ => None,
        };
        for row in self.rows.borrow().values() {
            toggle_class(&row.root, "cs-selected", name.as_deref() == Some(row.name.text().as_str()));
        }
        self.current.replace(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_bundled_theme_is_listed() {
        let c = Catalog::bundled();
        assert!(c.bundled_count() > 800);
        let all = names(&c, "", ModeFilter::All, None);
        assert_eq!(all.len(), c.bundled_count());
        let (dark, light) = (names(&c, "", ModeFilter::Dark, None), names(&c, "", ModeFilter::Light, None));
        assert_eq!(dark.len() + light.len(), all.len());
        assert!(all.iter().all(|n| c.find_bundled(n).is_some()));
    }

    #[test]
    fn the_theme_in_use_stands_first_and_only_among_the_matches() {
        let c = Catalog::bundled();
        let all = names(&c, "", ModeFilter::All, None);
        let last = all.last().expect("themes");
        let moved = names(&c, "", ModeFilter::All, Some(last));
        assert_eq!((&moved[0], &moved[1], moved.len()), (last, &all[0], all.len()));
        assert!(names(&c, "no theme is called this", ModeFilter::All, Some(last)).is_empty());
    }
}

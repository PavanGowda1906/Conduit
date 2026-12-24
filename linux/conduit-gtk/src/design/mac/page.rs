//! What a page is made of: [`Page`] (its toolbar and its content), [`ToolGroup`] (the glass capsules
//! in the toolbar), [`Section`] (a head and what belongs to it), [`Columns`] (equal columns that
//! become fewer when it gets narrow).

use super::controls::{heading_label, link};
use super::icon::icon;
use super::tokens::{CONTENT_W, GAP, GUTTER, GUTTER_NARROW, TOOLBAR_H};
use crate::design::widgets::set_accessible_label;
use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// One page. The window puts `toolbar` into its title bar and `root` under it.
///
/// ```ignore
/// pub fn build(ctx: &Ctx) -> Rc<Page> {
///     let page = Page::new("Home");
///     let tools = ToolGroup::new();
///     tools.button(ic::UP, "Send files", || ...);
///     page.add_group(&tools);
///     page.add(&card);
///     page
/// }
/// ```
pub struct Page {
    pub root: gtk::Widget,
    pub toolbar: gtk::Box,
    /// The content, top to bottom, [`GAP`] apart (empty in a [`Page::fill`] page).
    pub column: gtk::Box,
    /// The scroller of [`Page::new`].
    pub scroller: Option<gtk::ScrolledWindow>,
    title: gtk::Label,
    leading: gtk::Box,
    tools: gtk::Box,
    top: gtk::Box,
    /// The content, for its gutters.
    body: gtk::Widget,
    /// The child of [`Page::fill`] goes to the edges.
    bleed: bool,
    narrow: Cell<bool>,
    on_narrow: RefCell<Vec<Rc<dyn Fn(bool)>>>,
}

impl Page {
    /// A scrolling page.
    pub fn new(title: &str) -> Rc<Page> {
        Page::with_width(title, CONTENT_W)
    }

    /// A scrolling page whose content is at most `max` wide (settings: [`super::tokens::SETTINGS_W`]).
    pub fn with_width(title: &str, max: i32) -> Rc<Page> {
        let column = gtk::Box::new(gtk::Orientation::Vertical, GAP);
        column.set_margin_top(11);
        column.set_margin_bottom(24);
        let clamp = adw::Clamp::builder().maximum_size(max).tightening_threshold(max).child(&column).build();
        let scroller = gtk::ScrolledWindow::new();
        scroller.add_css_class("mac-scroll");
        scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroller.set_child(Some(&clamp));
        scroller.set_vexpand(true);
        Page::build(title, column, scroller.clone().upcast(), clamp.upcast(), Some(scroller), false)
    }

    /// A page whose `child` fills it and scrolls by itself (long lists and grids). It keeps the
    /// gutters unless `bleed`.
    pub fn fill(title: &str, child: &impl IsA<gtk::Widget>, bleed: bool) -> Rc<Page> {
        let child = child.as_ref();
        child.set_vexpand(true);
        let column = gtk::Box::new(gtk::Orientation::Vertical, GAP);
        Page::build(title, column, child.clone(), child.clone(), None, bleed)
    }

    fn build(
        title: &str,
        column: gtk::Box,
        fill: gtk::Widget,
        body: gtk::Widget,
        scroller: Option<gtk::ScrolledWindow>,
        bleed: bool,
    ) -> Rc<Page> {
        let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        toolbar.set_size_request(-1, TOOLBAR_H);
        toolbar.set_hexpand(true);
        let leading = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        leading.set_valign(gtk::Align::Center);
        leading.set_visible(false);
        let l = heading_label(title, "mac-title");
        l.set_ellipsize(gtk::pango::EllipsizeMode::End);
        l.set_hexpand(true);
        let tools = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        tools.set_valign(gtk::Align::Center);
        toolbar.append(&leading);
        toolbar.append(&l);
        toolbar.append(&tools);
        let top = gtk::Box::new(gtk::Orientation::Vertical, 8);
        top.set_visible(false);
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        // A hairline under the toolbar while content is scrolled beneath it.
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        line.add_css_class("mac-under");
        line.set_opacity(0.0);
        root.append(&line);
        if let Some(s) = &scroller {
            let line = line.downgrade();
            s.vadjustment().connect_value_changed(move |a| {
                if let Some(l) = line.upgrade() {
                    l.set_opacity(if a.value() > 1.0 { 1.0 } else { 0.0 });
                }
            });
        }
        root.append(&top);
        root.append(&fill);
        let p = Rc::new(Page {
            root: root.upcast(),
            toolbar,
            column,
            scroller,
            title: l,
            leading,
            tools,
            top,
            body,
            bleed,
            narrow: Cell::new(true),
            on_narrow: RefCell::default(),
        });
        p.set_narrow(false);
        p
    }

    pub fn set_title(&self, s: &str) {
        self.title.set_text(s);
    }

    pub fn title(&self) -> String {
        self.title.text().into()
    }

    /// Adds to the content.
    pub fn add(&self, w: &impl IsA<gtk::Widget>) {
        self.column.append(w);
    }

    /// Adds a capsule at the right of the toolbar, left of the window's own.
    pub fn add_group(&self, g: &ToolGroup) {
        self.tools.append(&g.root);
    }

    /// Adds any widget there (a search field, a button).
    pub fn add_tool(&self, w: &impl IsA<gtk::Widget>) {
        w.as_ref().set_valign(gtk::Align::Center);
        self.tools.append(w);
    }

    /// What stands before the title: a back button, a path. `None` takes it away.
    pub fn set_leading(&self, w: Option<&gtk::Widget>) {
        while let Some(c) = self.leading.first_child() {
            self.leading.remove(&c);
        }
        if let Some(w) = w {
            self.leading.append(w);
        }
        self.leading.set_visible(w.is_some());
    }

    /// Adds something that stays above the scrolling content, a [`super::Notice`] for example.
    pub fn add_top(&self, w: &impl IsA<gtk::Widget>) {
        self.top.append(w);
        self.top.set_visible(true);
    }

    /// The window is narrow: smaller gutters. Called by the window.
    pub(crate) fn set_narrow(&self, on: bool) {
        if self.narrow.replace(on) == on {
            return;
        }
        let g = if on { GUTTER_NARROW } else { GUTTER };
        if !self.bleed {
            self.body.set_margin_start(g);
            self.body.set_margin_end(g);
        }
        self.top.set_margin_start(g);
        self.top.set_margin_end(g);
        self.top.set_margin_top(11);
        let fs: Vec<Rc<dyn Fn(bool)>> = self.on_narrow.borrow().clone();
        for f in fs {
            f(on);
        }
    }

    pub fn is_narrow(&self) -> bool {
        self.narrow.get()
    }

    /// Runs when the window becomes narrow (under 860 px) or wide again. Hold widgets weakly.
    pub fn connect_narrow(&self, f: impl Fn(bool) + 'static) {
        self.on_narrow.borrow_mut().push(Rc::new(f));
    }
}

/// A glass capsule of icon buttons, 36 high.
#[derive(Clone)]
pub struct ToolGroup {
    pub root: gtk::Box,
}

impl Default for ToolGroup {
    fn default() -> ToolGroup {
        ToolGroup::new()
    }
}

impl ToolGroup {
    pub fn new() -> ToolGroup {
        let root = gtk::Box::builder().accessible_role(gtk::AccessibleRole::Toolbar).build();
        root.add_css_class("mac-group");
        root.set_valign(gtk::Align::Center);
        ToolGroup { root }
    }

    /// Adds a button; `label` is its tooltip and its name for screen readers.
    pub fn button(&self, path: &'static str, label: &str, run: impl Fn() + 'static) -> gtk::Button {
        let b = gtk::Button::new();
        b.set_child(Some(&icon(path, 18).weight(1.7)));
        b.add_css_class("mac-ib");
        set_accessible_label(&b, label, true);
        b.connect_clicked(move |_| run());
        self.root.append(&b);
        b
    }

    /// Adds a toggle button. Connect `toggled` or, when the truth is elsewhere, `clicked`.
    pub fn toggle(&self, path: &'static str, label: &str) -> gtk::ToggleButton {
        let b = gtk::ToggleButton::new();
        b.set_child(Some(&icon(path, 18).weight(1.7)));
        b.add_css_class("mac-ib");
        set_accessible_label(&b, label, true);
        self.root.append(&b);
        b
    }

    /// Adds a button that opens `popover` ([`super::tool_popover`], [`super::menu_popover`]).
    pub fn menu(&self, path: &'static str, label: &str, popover: &gtk::Popover) -> gtk::MenuButton {
        let b = gtk::MenuButton::new();
        b.set_child(Some(&icon(path, 18).weight(1.7)));
        b.set_popover(Some(popover));
        b.add_css_class("mac-ib");
        set_accessible_label(&b, label, true);
        self.root.append(&b);
        b
    }

    /// Adds any widget.
    pub fn add(&self, w: &impl IsA<gtk::Widget>) {
        self.root.append(w);
    }
}

/// A head ("Notifications", with a link at the right) and what belongs to it.
#[derive(Clone)]
pub struct Section {
    pub root: gtk::Box,
    pub title: gtk::Label,
    /// Hidden until it has a text ([`Section::set_link`]).
    pub link: gtk::Button,
}

/// A section without a link.
pub fn section(title: &str) -> Section {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    head.set_margin_start(4);
    head.set_margin_end(4);
    let t = heading_label(title, "mac-h2");
    t.set_hexpand(true);
    t.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let link = link("");
    link.set_visible(false);
    link.set_valign(gtk::Align::BaselineFill);
    head.append(&t);
    head.append(&link);
    root.append(&head);
    Section { root, title: t, link }
}

/// A section with a link at the right of its head.
pub fn section_link(title: &str, link: &str, run: impl Fn() + 'static) -> Section {
    let s = section(title);
    s.set_link(link);
    s.link.connect_clicked(move |_| run());
    s
}

impl Section {
    pub fn add(&self, w: &impl IsA<gtk::Widget>) -> &Section {
        self.root.append(w);
        self
    }

    /// The link's text; empty hides it.
    pub fn set_link(&self, s: &str) {
        self.link.set_label(s);
        self.link.set_visible(!s.is_empty());
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Columns {
        pub least: Cell<i32>,
        pub most: Cell<i32>,
        pub gap: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Columns {
        const NAME: &'static str = "ConduitMacColumns";
        type Type = super::Columns;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Columns {
        fn dispose(&self) {
            while let Some(c) = self.obj().first_child() {
                c.unparent();
            }
        }
    }

    impl Columns {
        fn shown(&self) -> Vec<gtk::Widget> {
            let mut v = Vec::new();
            let mut next = self.obj().first_child();
            while let Some(c) = next {
                next = c.next_sibling();
                if c.should_layout() {
                    v.push(c);
                }
            }
            v
        }

        /// The rows' heights for a width, with the columns and their width.
        fn rows(&self, kids: &[gtk::Widget], w: i32) -> (usize, i32, Vec<i32>) {
            let n = columns_for(w, self.least.get(), self.most.get(), self.gap.get(), kids.len());
            let each = ((w - self.gap.get() * (n as i32 - 1)) / n as i32).max(1);
            let rows = kids
                .chunks(n)
                .map(|r| {
                    r.iter()
                        .map(|k| {
                            let least = k.measure(gtk::Orientation::Horizontal, -1).0;
                            k.measure(gtk::Orientation::Vertical, each.max(least)).1
                        })
                        .max()
                        .unwrap_or(0)
                })
                .collect();
            (n, each, rows)
        }
    }

    impl WidgetImpl for Columns {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, o: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let kids = self.shown();
            if kids.is_empty() {
                return (0, 0, -1, -1);
            }
            let gap = self.gap.get();
            if o == gtk::Orientation::Horizontal {
                let least = kids.iter().map(|k| k.measure(o, -1).0).max().unwrap_or(0);
                let n = (self.most.get() as usize).min(kids.len()) as i32;
                return (least, least.max(self.least.get()) * n + gap * (n - 1), -1, -1);
            }
            let w = if for_size < 0 { self.measure(gtk::Orientation::Horizontal, -1).1 } else { for_size };
            let (_, _, rows) = self.rows(&kids, w);
            let h = rows.iter().sum::<i32>() + gap * (rows.len() as i32 - 1);
            (h, h, -1, -1)
        }

        fn size_allocate(&self, w: i32, _: i32, _: i32) {
            let kids = self.shown();
            if kids.is_empty() {
                return;
            }
            let gap = self.gap.get();
            let (n, each, rows) = self.rows(&kids, w);
            let rtl = self.obj().direction() == gtk::TextDirection::Rtl;
            let mut y = 0;
            for (r, h) in kids.chunks(n).zip(rows) {
                for (i, k) in r.iter().enumerate() {
                    let i = if rtl { n - 1 - i } else { i } as i32;
                    let least = k.measure(gtk::Orientation::Horizontal, -1).0;
                    k.size_allocate(&gtk::gdk::Rectangle::new(i * (each + gap), y, each.max(least), h), -1);
                }
                y += h + gap;
            }
        }
    }
}

/// How many columns `n` children get in `w`: each at least `least` wide, at most `most` of them.
fn columns_for(w: i32, least: i32, most: i32, gap: i32, n: usize) -> usize {
    let fit = (w + gap) / (least + gap).max(1);
    (fit.clamp(1, most.max(1)) as usize).min(n.max(1))
}

glib::wrapper! {
    /// Equal columns: as many as fit, never more than there are visible children, all cards of a row
    /// equally high.
    pub struct Columns(ObjectSubclass<imp::Columns>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Columns {
    /// Up to `most` columns of at least `least` pixels, `gap` apart.
    pub fn new(least: i32, most: i32, gap: i32) -> Columns {
        let c: Columns = glib::Object::new();
        c.imp().least.set(least.max(1));
        c.imp().most.set(most.max(1));
        c.imp().gap.set(gap.max(0));
        c.set_hexpand(true);
        c
    }

    pub fn add(&self, w: &impl IsA<gtk::Widget>) {
        w.as_ref().set_parent(self);
    }

    pub fn clear(&self) {
        while let Some(c) = self.first_child() {
            c.unparent();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_become_fewer_when_it_is_narrow() {
        assert_eq!(columns_for(1012, 200, 3, 12, 3), 3);
        assert_eq!(columns_for(668, 200, 3, 12, 3), 3);
        assert_eq!(columns_for(420, 200, 3, 12, 3), 2);
        assert_eq!(columns_for(300, 200, 3, 12, 3), 1);
        // A hidden card leaves no hole.
        assert_eq!(columns_for(1012, 200, 3, 12, 2), 2);
        assert_eq!(columns_for(0, 200, 3, 12, 0), 1);
    }
}

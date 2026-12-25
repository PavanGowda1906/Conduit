//! Dashboard building blocks.
//!
//! * [`DashboardGrid`]: an asymmetric layout with named regions, like CSS
//!   `grid-template-areas`, with a template per width tier ([`Tier`]: compact < 760 px <= medium
//!   < 1100 px <= large < 1400 px <= wide). The tier is chosen from the grid's own width (a
//!   container query), so it works inside split views and clamps. A tier without a template uses
//!   the next smaller one; with none at all, children stack in one column in attach order.
//!   Regions missing from the active template are hidden.
//! * [`StatTile`]: a big number in Google Sans Code with a label, a caption and an optional
//!   sparkline, on glass.

use crate::design::material::GlassSurface;
use crate::design::tokens::shape;
use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Width tiers (breakpoints at 760, 1100 and 1400 px).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Compact = 0,
    Medium = 1,
    Large = 2,
    Wide = 3,
}

impl Tier {
    pub const ALL: [Tier; 4] = [Tier::Compact, Tier::Medium, Tier::Large, Tier::Wide];

    pub fn for_width(w: i32) -> Tier {
        match w {
            w if w >= 1400 => Tier::Wide,
            w if w >= 1100 => Tier::Large,
            w if w >= 760 => Tier::Medium,
            _ => Tier::Compact,
        }
    }
}

/// A column track.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Track {
    /// A share of the free width.
    Fr(f32),
    /// Fixed pixels.
    Px(i32),
}

/// One tier's template.
#[derive(Debug, Clone, PartialEq)]
pub struct Template {
    pub columns: Vec<Track>,
    /// Rows of area names; `.` is an empty cell.
    pub areas: Vec<Vec<String>>,
}

impl Template {
    /// `columns` and rows like `"hero phone side"`. Rows shorter than the column count are
    /// padded with empty cells; longer rows are cut.
    pub fn new(columns: &[Track], rows: &[&str]) -> Template {
        let n = columns.len().max(1);
        let areas = rows
            .iter()
            .map(|r| {
                let mut cells: Vec<String> = r.split_whitespace().map(str::to_owned).collect();
                cells.resize(n, ".".to_owned());
                cells
            })
            .collect();
        Template { columns: columns.to_vec(), areas }
    }

    /// `(col0, col1, row0, row1)` inclusive bounds of `name`'s cells.
    pub fn area(&self, name: &str) -> Option<(usize, usize, usize, usize)> {
        let mut out: Option<(usize, usize, usize, usize)> = None;
        for (r, row) in self.areas.iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                if cell == name {
                    out = Some(match out {
                        None => (c, c, r, r),
                        Some((c0, c1, r0, r1)) => (c0.min(c), c1.max(c), r0.min(r), r1.max(r)),
                    });
                }
            }
        }
        out
    }
}

/// Column `(x, width)` pairs for `width` px with `gap` between columns.
pub fn solve_columns(tracks: &[Track], width: f32, gap: f32) -> Vec<(f32, f32)> {
    let n = tracks.len();
    if n == 0 {
        return Vec::new();
    }
    let fixed: f32 = tracks.iter().map(|t| if let Track::Px(p) = t { *p as f32 } else { 0.0 }).sum();
    let frs: f32 = tracks.iter().map(|t| if let Track::Fr(f) = t { f.max(0.0) } else { 0.0 }).sum();
    let free = (width - fixed - gap * (n as f32 - 1.0)).max(0.0);
    let mut x = 0.0;
    tracks
        .iter()
        .map(|t| {
            let w = match t {
                Track::Px(p) => *p as f32,
                Track::Fr(f) if frs > 0.0 => free * f.max(0.0) / frs,
                Track::Fr(_) => 0.0,
            };
            let out = (x, w);
            x += w + gap;
            out
        })
        .collect()
}

/// Row heights from `(row0, row1, height)` items: single-row items first, then spanning items
/// grow their last row by any deficit.
pub fn solve_rows(items: &[(usize, usize, f32)], rows: usize, gap: f32) -> Vec<f32> {
    let mut h = vec![0f32; rows];
    for &(r0, r1, ih) in items {
        if r0 == r1 && r0 < rows {
            h[r0] = h[r0].max(ih);
        }
    }
    let mut spans: Vec<&(usize, usize, f32)> = items.iter().filter(|(a, b, _)| a != b).collect();
    spans.sort_by_key(|(a, b, _)| b - a);
    for &&(r0, r1, ih) in &spans {
        if r1 >= rows {
            continue;
        }
        let have: f32 = h[r0..=r1].iter().sum::<f32>() + gap * (r1 - r0) as f32;
        if ih > have {
            h[r1] += ih - have;
        }
    }
    h
}

/// Callbacks for [`DashboardGrid::connect_tier_changed`].
type TierListeners = Vec<Box<dyn Fn(Tier)>>;

mod imp {
    use super::*;

    pub struct DashboardGrid {
        pub children: RefCell<Vec<(String, gtk::Widget)>>,
        pub templates: RefCell<[Option<Template>; 4]>,
        pub col_gap: Cell<i32>,
        pub row_gap: Cell<i32>,
        pub tier: Cell<Option<Tier>>,
        pub tier_listeners: RefCell<TierListeners>,
    }

    impl Default for DashboardGrid {
        fn default() -> Self {
            DashboardGrid {
                children: RefCell::new(Vec::new()),
                templates: RefCell::new([None, None, None, None]),
                col_gap: Cell::new(28),
                row_gap: Cell::new(24),
                tier: Cell::new(None),
                tier_listeners: RefCell::new(Vec::new()),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for DashboardGrid {
        const NAME: &'static str = "ConduitDashboardGrid";
        type Type = super::DashboardGrid;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("dashboard-grid");
        }
    }

    impl ObjectImpl for DashboardGrid {
        fn dispose(&self) {
            for (_, c) in self.children.take() {
                c.unparent();
            }
        }
    }

    impl WidgetImpl for DashboardGrid {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, o: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let obj = self.obj();
            match o {
                gtk::Orientation::Horizontal => {
                    // The narrowest child minimum (the compact tier stacks).
                    let min = self
                        .children
                        .borrow()
                        .iter()
                        .map(|(_, c)| c.measure(o, -1).0)
                        .max()
                        .unwrap_or(0);
                    (min, min, -1, -1)
                }
                _ => {
                    let w = if for_size >= 0 { for_size } else { obj.width().max(360) };
                    let (_, total) = obj.layout(w, false);
                    (total, total, -1, -1)
                }
            }
        }

        fn size_allocate(&self, width: i32, _height: i32, _baseline: i32) {
            let obj = self.obj();
            let (tier, _) = obj.layout(width, true);
            if self.tier.replace(Some(tier)) != Some(tier) {
                for f in self.tier_listeners.borrow().iter() {
                    f(tier);
                }
            }
        }
    }
}

glib::wrapper! {
    /// Named-region responsive grid (see the module docs).
    pub struct DashboardGrid(ObjectSubclass<imp::DashboardGrid>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for DashboardGrid {
    fn default() -> Self {
        Self::new()
    }
}

impl DashboardGrid {
    pub fn new() -> DashboardGrid {
        glib::Object::new()
    }

    /// Adds `child` as region `name`.
    pub fn attach(&self, name: &str, child: &impl IsA<gtk::Widget>) {
        let c = child.as_ref().clone();
        c.set_parent(self);
        self.imp().children.borrow_mut().push((name.to_owned(), c));
        self.queue_resize();
    }

    /// Removes a region's child.
    pub fn detach(&self, name: &str) {
        let mut kids = self.imp().children.borrow_mut();
        if let Some(i) = kids.iter().position(|(n, _)| n == name) {
            let (_, c) = kids.remove(i);
            c.unparent();
        }
        drop(kids);
        self.queue_resize();
    }

    /// Sets the template for `tier`: `columns` and rows of area names (`.` = empty).
    pub fn set_layout(&self, tier: Tier, columns: &[Track], rows: &[&str]) {
        self.imp().templates.borrow_mut()[tier as usize] = Some(Template::new(columns, rows));
        self.queue_resize();
    }

    pub fn set_gaps(&self, column: i32, row: i32) {
        self.imp().col_gap.set(column.max(0));
        self.imp().row_gap.set(row.max(0));
        self.queue_resize();
    }

    /// The tier of the last allocation.
    pub fn tier(&self) -> Option<Tier> {
        self.imp().tier.get()
    }

    /// Called when the active tier changes (after allocation): adapt content density here.
    pub fn connect_tier_changed(&self, f: impl Fn(Tier) + 'static) {
        self.imp().tier_listeners.borrow_mut().push(Box::new(f));
    }

    fn template_for(&self, tier: Tier) -> Option<Template> {
        let t = self.imp().templates.borrow();
        (0..=tier as usize).rev().find_map(|i| t[i].clone())
    }

    /// Lays out (or only measures) for `width`; returns the tier and total height.
    fn layout(&self, width: i32, allocate: bool) -> (Tier, i32) {
        let imp = self.imp();
        let tier = Tier::for_width(width);
        let kids = imp.children.borrow().clone();
        let (cg, rg) = (imp.col_gap.get() as f32, imp.row_gap.get() as f32);
        let template = self.template_for(tier).unwrap_or_else(|| {
            let rows: Vec<String> = kids.iter().map(|(n, _)| n.clone()).collect();
            let refs: Vec<&str> = rows.iter().map(String::as_str).collect();
            Template::new(&[Track::Fr(1.0)], &refs)
        });
        let cols = solve_columns(&template.columns, width as f32, cg);
        let mut placed = Vec::new();
        for (name, c) in &kids {
            let area = template.area(name).filter(|_| c.is_visible());
            match area {
                Some((c0, c1, r0, r1)) if c1 < cols.len() => {
                    let x = cols[c0].0;
                    let w = cols[c1].0 + cols[c1].1 - x;
                    let wi = w.round().max(0.0) as i32;
                    let (min, nat, _, _) = c.measure(gtk::Orientation::Vertical, wi);
                    let h = nat.max(min) as f32;
                    placed.push((c.clone(), x, w, r0, r1, h));
                }
                _ => {
                    if allocate {
                        c.set_child_visible(false);
                    }
                }
            }
        }
        let items: Vec<(usize, usize, f32)> = placed.iter().map(|p| (p.3, p.4, p.5)).collect();
        let rows = solve_rows(&items, template.areas.len(), rg);
        let mut ys = Vec::with_capacity(rows.len());
        let mut y = 0.0;
        for h in &rows {
            ys.push(y);
            y += h + rg;
        }
        // Empty rows contribute no gap.
        let used_rows = rows.iter().filter(|h| **h > 0.0).count();
        let total = rows.iter().sum::<f32>() + rg * used_rows.saturating_sub(1) as f32;
        if allocate {
            for (c, x, w, r0, r1, _) in placed {
                let top = ys[r0];
                let bottom = ys[r1] + rows[r1];
                c.set_child_visible(true);
                c.size_allocate(
                    &gtk::Allocation::new(x.round() as i32, top.round() as i32, w.round() as i32, (bottom - top).round().max(0.0) as i32),
                    -1,
                );
            }
        }
        (tier, total.ceil() as i32)
    }
}

/// A sparkline: a 2 px accent line with a soft fill, drawn from the caller's values.
pub fn sparkline(values: Rc<RefCell<Vec<f64>>>, height: i32) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    area.add_css_class("cg-spark");
    area.set_content_height(height);
    area.set_hexpand(true);
    area.set_accessible_role(gtk::AccessibleRole::Presentation);
    area.set_draw_func(move |a, cr, w, h| {
        let v = values.borrow();
        let pts = spark_points(&v, f64::from(w), f64::from(h), 2.0);
        if pts.len() < 2 {
            return;
        }
        let c = a.color();
        let (r, g, b) = (f64::from(c.red()), f64::from(c.green()), f64::from(c.blue()));
        cr.move_to(pts[0].0, f64::from(h));
        for p in &pts {
            cr.line_to(p.0, p.1);
        }
        cr.line_to(pts[pts.len() - 1].0, f64::from(h));
        cr.close_path();
        let grad = gtk::cairo::LinearGradient::new(0.0, 0.0, 0.0, f64::from(h));
        grad.add_color_stop_rgba(0.0, r, g, b, 0.18);
        grad.add_color_stop_rgba(1.0, r, g, b, 0.0);
        let _ = cr.set_source(&grad);
        let _ = cr.fill();
        cr.set_line_width(2.0);
        cr.set_line_join(gtk::cairo::LineJoin::Round);
        cr.set_line_cap(gtk::cairo::LineCap::Round);
        cr.set_source_rgba(r, g, b, 1.0);
        cr.move_to(pts[0].0, pts[0].1);
        for p in &pts[1..] {
            cr.line_to(p.0, p.1);
        }
        let _ = cr.stroke();
        let last = pts[pts.len() - 1];
        cr.arc(last.0, last.1, 3.0, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
    });
    area
}

/// Sparkline points for `values` in a `w` x `h` box with `pad` px inset (flat series sit in
/// the middle; non-finite values are skipped).
pub fn spark_points(values: &[f64], w: f64, h: f64, pad: f64) -> Vec<(f64, f64)> {
    let vals: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if vals.len() < 2 || w <= 2.0 * pad || h <= 2.0 * pad {
        return Vec::new();
    }
    let (lo, hi) = vals.iter().fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
    let span = hi - lo;
    let n = vals.len() - 1;
    vals.iter()
        .enumerate()
        .map(|(i, v)| {
            let x = pad + (w - 2.0 * pad) * i as f64 / n as f64;
            let t = if span > 0.0 { (v - lo) / span } else { 0.5 };
            (x, h - pad - (h - 2.0 * pad) * t)
        })
        .collect()
}

/// A stat on glass: label, a big Google Sans Code number with a unit, a caption, and an
/// optional sparkline. Values are the caller's live readings; `None` shows an en dash.
pub struct StatTile {
    pub root: GlassSurface,
    pub label: gtk::Label,
    pub value: gtk::Label,
    pub unit: gtk::Label,
    pub caption: gtk::Label,
    pub spark: gtk::DrawingArea,
    series: Rc<RefCell<Vec<f64>>>,
}

impl StatTile {
    pub fn new(label: &str) -> StatTile {
        let col = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let l = super::text(label, &["cg-stat-label"]);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let value = super::text("–", &["cg-stat", "cg-stat-value"]);
        let unit = super::text("", &["cg-stat-unit"]);
        unit.set_valign(gtk::Align::End);
        unit.set_margin_bottom(4);
        unit.set_visible(false);
        row.append(&value);
        row.append(&unit);
        let caption = super::text("", &["cg-stat-caption"]);
        caption.set_wrap(true);
        caption.set_visible(false);
        let series = Rc::new(RefCell::new(Vec::new()));
        let spark = sparkline(Rc::clone(&series), 36);
        spark.set_margin_top(8);
        spark.set_visible(false);
        col.append(&l);
        col.append(&row);
        col.append(&caption);
        col.append(&spark);
        let root = GlassSurface::with_child(&col);
        root.set_padding(16, 18, 18, 18);
        root.set_radius(shape::XL);
        root.set_accessible_role(gtk::AccessibleRole::Group);
        super::set_accessible_label(&root, label, false);
        StatTile {
            root,
            label: l,
            value,
            unit,
            caption,
            spark,
            series,
        }
    }

    /// The reading and its unit (`None` = no reading yet: an en dash, unit hidden).
    pub fn set_value(&self, value: Option<&str>, unit: Option<&str>) {
        self.value.set_text(value.unwrap_or("–"));
        self.unit.set_text(unit.unwrap_or(""));
        self.unit.set_visible(value.is_some() && unit.is_some());
    }

    pub fn set_caption(&self, text: Option<&str>) {
        self.caption.set_text(text.unwrap_or(""));
        self.caption.set_visible(text.is_some());
    }

    /// Sparkline values (fewer than two hides it).
    pub fn set_series(&self, values: &[f64]) {
        self.series.replace(values.to_vec());
        self.spark.set_visible(values.len() >= 2);
        self.spark.queue_draw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiers() {
        assert_eq!(Tier::for_width(759), Tier::Compact);
        assert_eq!(Tier::for_width(760), Tier::Medium);
        assert_eq!(Tier::for_width(1099), Tier::Medium);
        assert_eq!(Tier::for_width(1100), Tier::Large);
        assert_eq!(Tier::for_width(1400), Tier::Wide);
    }

    #[test]
    fn template_areas() {
        let t = Template::new(&[Track::Fr(1.0), Track::Px(280), Track::Fr(1.0)], &["hero phone side", "alerts phone side2", "alerts"]);
        assert_eq!(t.area("phone"), Some((1, 1, 0, 1)));
        assert_eq!(t.area("alerts"), Some((0, 0, 1, 2)));
        assert_eq!(t.area("missing"), None);
        assert_eq!(t.areas[2], vec!["alerts", ".", "."]);
        let span = Template::new(&[Track::Fr(1.0), Track::Fr(1.0)], &["a a", "b c"]);
        assert_eq!(span.area("a"), Some((0, 1, 0, 0)));
    }

    #[test]
    fn columns_share_free_space() {
        let c = solve_columns(&[Track::Fr(1.0), Track::Px(280), Track::Fr(1.0)], 1000.0, 20.0);
        assert_eq!(c[0], (0.0, 340.0));
        assert_eq!(c[1], (360.0, 280.0));
        assert_eq!(c[2], (660.0, 340.0));
        let tight = solve_columns(&[Track::Fr(2.0), Track::Fr(1.0)], 100.0, 10.0);
        assert_eq!(tight[0].1, 60.0);
        assert_eq!(tight[1].1, 30.0);
        assert!(solve_columns(&[], 10.0, 1.0).is_empty());
    }

    #[test]
    fn rows_grow_for_spans() {
        // a: row 0 h 100; b: row 1 h 50; tall: rows 0..1 needs 300 with 20 gap.
        let r = solve_rows(&[(0, 0, 100.0), (1, 1, 50.0), (0, 1, 300.0)], 2, 20.0);
        assert_eq!(r, vec![100.0, 180.0]);
        // A span that already fits changes nothing.
        let r = solve_rows(&[(0, 0, 100.0), (1, 1, 100.0), (0, 1, 150.0)], 2, 20.0);
        assert_eq!(r, vec![100.0, 100.0]);
    }

    #[test]
    fn sparkline_points() {
        let p = spark_points(&[1.0, 3.0, 2.0], 102.0, 22.0, 1.0);
        assert_eq!(p.len(), 3);
        assert_eq!(p[0], (1.0, 21.0));
        assert_eq!(p[1], (51.0, 1.0));
        assert_eq!(p[2].0, 101.0);
        assert!(spark_points(&[1.0], 100.0, 20.0, 1.0).is_empty());
        let flat = spark_points(&[2.0, 2.0, f64::NAN, 2.0], 100.0, 20.0, 0.0);
        assert_eq!(flat.len(), 3);
        assert!(flat.iter().all(|p| (p.1 - 10.0).abs() < 1e-9));
    }
}

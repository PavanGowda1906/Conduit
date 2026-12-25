//! Theme Studio for the Settings page (`UI/ThemeStudioCard.swift`), as a Lens glass panel:
//! appearance (system / light / dark), window glass, the colour source (the phone's Material You
//! palette), the five Monet seeds with a live palette strip, the bundled Ghostty terminal themes
//! with search and a dark/light filter, the accent hue for terminal themes, and the user theme
//! folders. Every control writes through [`ThemeStore`] (glass through the design store); the
//! stores re-apply and call back.

use super::color::Rgb;
use super::roles::{MonetPreset, ThemeAccent};
use super::store::{Appearance, DynamicSource, PhoneStatus, StaticTheme, ThemeStore};
use super::terminal::{self, Catalog, ModeFilter, ThemeOrigin};
use crate::design::glass::GlassMode;
use crate::design::icon::sym;
use crate::design::tokens::space;
use crate::design::widgets::lens::{glass_list_lens, icon_btn, SegmentedControl};
use crate::design::widgets::set_accessible_label;
use crate::design::DesignStore;
use crate::ui::settings::{ensure_css, panel as glass_panel, wrap_label, SettingRow};
use crate::ui::Ctx;
use adw::prelude::*;
use gtk::gio;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// Rows shown at once; the search narrows the rest.
const MAX_LIST_ROWS: usize = 250;
/// Short segment labels for [`GlassMode::ALL`] (the note under the control explains each).
const GLASS_LABELS: [&str; 4] = ["Auto", "Glass", "Reduced", "Solid"];
/// Short segment labels for [`DynamicSource::ALL`].
const SOURCE_LABELS: [&str; 2] = ["Theme", "Phone"];
const FILTER_LABELS: [&str; 3] = ["All", "Dark", "Light"];

struct Studio {
    store: Rc<ThemeStore>,
    design: Rc<DesignStore>,
    syncing: Cell<bool>,
    appearance: Rc<SegmentedControl>,
    appearance_note: gtk::Label,
    glass: Rc<SegmentedControl>,
    glass_note: gtk::Label,
    dynamic: Rc<SegmentedControl>,
    dynamic_note: gtk::Label,
    swatches: Vec<(MonetPreset, gtk::Button)>,
    seed_note: gtk::Label,
    terminal: gtk::ToggleButton,
    terminal_sub: gtk::Label,
    terminal_chevron: gtk::Image,
    revealer: gtk::Revealer,
    search: gtk::SearchEntry,
    filter: Rc<SegmentedControl>,
    list: gtk::ListBox,
    list_note: gtk::Label,
    keys: RefCell<Vec<StaticTheme>>,
    /// The catalog the list was built from, to rebuild only when it changes.
    listed: RefCell<Weak<Catalog>>,
    accent: gtk::DropDown,
    accent_row: SettingRow,
    mine: SettingRow,
    preview: gtk::DrawingArea,
}

/// The Theme Studio as a preferences group (legacy entry point: wraps [`panel_widget`]).
pub fn build(ctx: &Ctx, store: &Rc<ThemeStore>) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::new();
    group.add(&panel_widget(ctx, store).0);
    group
}

/// The "Appearance" glass panel for the Settings dashboard, and its two-column box (horizontal;
/// set it vertical on narrow pages).
pub fn panel_widget(ctx: &Ctx, store: &Rc<ThemeStore>) -> (gtk::Widget, gtk::Box) {
    ensure_css();
    let design = crate::design::install(ctx);
    let p = glass_panel("Appearance", None);
    p.meta.set_text("Glass, colour and theme");
    p.meta.set_visible(true);

    // ---- Modes column ----
    let modes = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let (appearance, appearance_note) = control_group(&modes, "Appearance", &Appearance::ALL.map(Appearance::display_name), 0);
    let (glass, glass_note) = control_group(&modes, "Window glass", &GLASS_LABELS, space::L);
    let (dynamic, dynamic_note) = control_group(&modes, "Colour source", &SOURCE_LABELS, space::L);

    // ---- Seeds column ----
    let seeds = gtk::Box::new(gtk::Orientation::Vertical, 0);
    seeds.append(&caption_title("Material You seed"));
    let swatch_box = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    swatch_box.set_margin_top(10);
    let swatches: Vec<(MonetPreset, gtk::Button)> = MonetPreset::ALL
        .into_iter()
        .map(|p| {
            let b = gtk::Button::new();
            b.add_css_class("cs-swatch");
            set_accessible_label(&b, p.display_name(), true);
            b.set_child(Some(&swatch_circle(p.swatch(), 44)));
            swatch_box.append(&b);
            (p, b)
        })
        .collect();
    seeds.append(&swatch_box);
    let seed_note = wrap_label("", &["cg-caption", "cg-ink-muted"]);
    seed_note.set_margin_top(8);
    seeds.append(&seed_note);
    let strip_title = caption_title("Active palette");
    strip_title.set_margin_top(space::L);
    seeds.append(&strip_title);
    let preview = gtk::DrawingArea::new();
    preview.set_content_height(32);
    preview.set_hexpand(true);
    preview.set_margin_top(10);
    preview.set_accessible_role(gtk::AccessibleRole::Presentation);
    seeds.append(&preview);

    // ---- Themes: terminal collection, accent, my themes ----
    let themes = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let terminal = gtk::ToggleButton::new();
    terminal.add_css_class("cs-disclosure");
    let t_line = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    let t_tile = crate::ui::settings::icon_tile(sym::DEVELOPER, false);
    let t_col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    t_col.set_hexpand(true);
    t_col.set_valign(gtk::Align::Center);
    t_col.append(&wrap_label("Terminal themes", &["cg-row-title", "cg-ink-strong"]));
    let terminal_sub = wrap_label("", &["cg-caption", "cg-ink-muted"]);
    t_col.append(&terminal_sub);
    let terminal_chevron = gtk::Image::from_icon_name("pan-end-symbolic");
    terminal_chevron.set_valign(gtk::Align::Center);
    t_line.append(&t_tile);
    t_line.append(&t_col);
    t_line.append(&terminal_chevron);
    terminal.set_child(Some(&t_line));
    set_accessible_label(&terminal, "Terminal themes", false);
    themes.append(&terminal);

    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Search themes"));
    search.set_hexpand(true);
    search.add_css_class("cs-entry");
    let filter = SegmentedControl::new(&FILTER_LABELS, 0);
    set_accessible_label(&filter.root, "Background", false);
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    bar.append(&search);
    bar.append(&filter.root);
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    list.add_css_class("cg-glass-list");
    list.add_css_class("cs-theme-list");
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroller.set_min_content_height(300);
    scroller.set_max_content_height(380);
    scroller.set_propagate_natural_height(true);
    scroller.set_child(Some(&list));
    // Rows on glass lists bleed 10 px into the gutter; give them room inside the scroller.
    list.set_margin_start(10);
    list.set_margin_end(10);
    let list_note = wrap_label("", &["cg-caption", "cg-ink-muted"]);
    let attribution = wrap_label(
        &format!("{} Each theme sets its own light or dark background.", terminal::ATTRIBUTION),
        &["cg-caption", "cg-ink-faint"],
    );
    let inner = gtk::Box::new(gtk::Orientation::Vertical, 10);
    inner.set_margin_top(10);
    inner.set_margin_bottom(6);
    inner.append(&bar);
    inner.append(&scroller);
    inner.append(&list_note);
    inner.append(&attribution);
    let revealer = gtk::Revealer::new();
    revealer.set_transition_type(gtk::RevealerTransitionType::SlideDown);
    revealer.set_child(Some(&inner));
    themes.append(&revealer);

    let rows = glass_list_lens();
    rows.set_margin_top(4);
    let accent_row = SettingRow::new(Some(sym::PALETTE), "Accent", "Which ANSI colour becomes the accent. Auto prefers blue.");
    accent_row.row.set_activatable(false);
    let accent = gtk::DropDown::from_strings(&ThemeAccent::ALL.map(ThemeAccent::display_name));
    accent.add_css_class("cs-dropdown");
    accent.set_valign(gtk::Align::Center);
    set_accessible_label(&accent, "Accent", false);
    accent_row.set_trailing(&accent);
    rows.append(&accent_row.row);
    let mine = SettingRow::new(Some(sym::FILES), "My themes", "");
    mine.row.set_activatable(false);
    let open = icon_btn(sym::FILES, "Open the themes folder", false);
    let reload = gtk::Button::from_icon_name("view-refresh-symbolic");
    reload.add_css_class("cg-ibtn");
    reload.set_valign(gtk::Align::Center);
    set_accessible_label(&reload, "Reload theme files", true);
    mine.set_trailing(&open);
    mine.append_trailing(&reload);
    rows.append(&mine.row);
    rows.append(&crate::ui::settings::home_player_row(ctx).row);
    themes.append(&rows);

    // Two columns side by side; the Settings page flips `columns` to vertical when narrow.
    let columns = gtk::Box::new(gtk::Orientation::Horizontal, 48);
    columns.set_margin_top(space::M);
    modes.set_hexpand(true);
    seeds.set_hexpand(true);
    columns.append(&modes);
    columns.append(&seeds);
    themes.set_margin_top(space::L);
    p.body.append(&columns);
    p.body.append(&themes);

    let studio = Rc::new(Studio {
        store: Rc::clone(store),
        design: Rc::clone(&design),
        syncing: Cell::new(false),
        appearance,
        appearance_note,
        glass,
        glass_note,
        dynamic,
        dynamic_note,
        swatches,
        seed_note,
        terminal,
        terminal_sub,
        terminal_chevron,
        revealer,
        search,
        filter,
        list,
        list_note,
        keys: RefCell::new(Vec::new()),
        listed: RefCell::new(Weak::new()),
        accent,
        accent_row,
        mine,
        preview,
    });
    studio.wire(ctx, &reload, &open);
    studio.sync();

    let weak = Rc::downgrade(&studio);
    store.connect_changed(move || {
        if let Some(s) = weak.upgrade() {
            s.sync();
        }
    });
    let weak = Rc::downgrade(&studio);
    design.connect_changed(move || {
        if let Some(s) = weak.upgrade() {
            s.sync_glass();
            s.preview.queue_draw();
        }
    });
    // The panel owns the studio: dropped with the panel's handlers when it is destroyed.
    let keep = RefCell::new(Some(studio));
    p.root.connect_destroy(move |_| {
        keep.borrow_mut().take();
    });
    (p.root.upcast(), columns)
}

fn caption_title(s: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(s));
    l.set_xalign(0.0);
    l.add_css_class("cg-label");
    l.add_css_class("cg-ink-muted");
    l
}

/// A labelled segmented control with a note under it.
fn control_group(into: &gtk::Box, title: &str, labels: &[&str], top: i32) -> (Rc<SegmentedControl>, gtk::Label) {
    let t = caption_title(title);
    t.set_margin_top(top);
    let seg = SegmentedControl::new(labels, 0);
    seg.root.set_margin_top(10);
    set_accessible_label(&seg.root, title, false);
    let note = wrap_label("", &["cg-caption", "cg-ink-muted"]);
    note.set_margin_top(8);
    into.append(&t);
    into.append(&seg.root);
    into.append(&note);
    (seg, note)
}

impl Studio {
    fn wire(self: &Rc<Self>, ctx: &Ctx, reload: &gtk::Button, open: &gtk::Button) {
        let w = Rc::downgrade(self);
        self.appearance.connect_changed(move |i| {
            let Some(s) = w.upgrade() else { return };
            if s.syncing.get() {
                return;
            }
            if let Some(a) = Appearance::ALL.get(i) {
                s.store.set_appearance(*a);
            }
        });

        let w = Rc::downgrade(self);
        self.glass.connect_changed(move |i| {
            let Some(s) = w.upgrade() else { return };
            if s.syncing.get() {
                return;
            }
            if let Some(m) = GlassMode::ALL.get(i) {
                s.design.set_mode(*m);
                s.sync_glass();
            }
        });

        let w = Rc::downgrade(self);
        self.dynamic.connect_changed(move |i| {
            let Some(s) = w.upgrade() else { return };
            if s.syncing.get() {
                return;
            }
            if let Some(d) = DynamicSource::ALL.get(i) {
                s.store.set_dynamic_source(*d);
            }
        });

        let w = Rc::downgrade(self);
        self.accent.connect_selected_notify(move |dd| {
            let Some(s) = w.upgrade() else { return };
            if s.syncing.get() {
                return;
            }
            if let Some(a) = ThemeAccent::ALL.get(dd.selected() as usize) {
                s.store.set_accent(*a);
            }
        });

        for (preset, button) in &self.swatches {
            let w = Rc::downgrade(self);
            let preset = *preset;
            button.connect_clicked(move |_| {
                if let Some(s) = w.upgrade() {
                    s.store.set_static_theme(StaticTheme::Monet(preset));
                }
            });
        }

        let w = Rc::downgrade(self);
        self.terminal.connect_toggled(move |b| {
            let Some(s) = w.upgrade() else { return };
            let open = b.is_active();
            s.revealer.set_reveal_child(open);
            s.terminal_chevron
                .set_icon_name(Some(if open { "pan-down-symbolic" } else { "pan-end-symbolic" }));
            b.update_state(&[gtk::accessible::State::Expanded(Some(open))]);
            if open {
                s.store.ensure_catalog();
                s.sync_list(true);
            }
        });

        let w = Rc::downgrade(self);
        self.search.connect_search_changed(move |_| {
            if let Some(s) = w.upgrade() {
                s.sync_list(true);
            }
        });

        let w = Rc::downgrade(self);
        self.filter.connect_changed(move |_| {
            if let Some(s) = w.upgrade() {
                s.sync_list(true);
            }
        });

        let w = Rc::downgrade(self);
        self.list.connect_row_activated(move |_, row| {
            let Some(s) = w.upgrade() else { return };
            let key = usize::try_from(row.index())
                .ok()
                .and_then(|i| s.keys.borrow().get(i).cloned());
            if let Some(k) = key {
                s.store.set_static_theme(k);
            }
        });

        let w = Rc::downgrade(self);
        reload.connect_clicked(move |_| {
            if let Some(s) = w.upgrade() {
                s.store.reload_catalog();
            }
        });

        let hub = Rc::clone(&ctx.hub);
        let ctx2 = ctx.clone();
        open.connect_clicked(move |_| {
            let Some(folder) = terminal::user_themes_folder() else {
                return;
            };
            let ctx3 = ctx2.clone();
            let target = folder.clone();
            hub.spawn_blocking(
                move || std::fs::create_dir_all(&target).is_ok(),
                move |ok| {
                    if !ok {
                        ctx3.toast("Couldn't create the themes folder");
                        return;
                    }
                    let launcher = gtk::FileLauncher::new(Some(&gio::File::for_path(&folder)));
                    let parent = ctx3.window();
                    let ctx4 = ctx3.clone();
                    launcher.launch(parent.as_ref(), gio::Cancellable::NONE, move |r| {
                        if r.is_err() {
                            ctx4.toast("No file manager could open the themes folder");
                        }
                    });
                },
            );
        });

        let w = Rc::downgrade(self);
        self.preview.set_draw_func(move |_, cr, width, height| {
            let Some(s) = w.upgrade() else { return };
            let Some(a) = s.store.active() else { return };
            let r = a.roles;
            let colors = [
                r.surface,
                r.surface_container_high,
                r.secondary_container,
                r.primary_container,
                r.primary,
            ];
            draw_strip(cr, &colors, f64::from(width), f64::from(height));
        });
    }

    /// The glass segment and its honest explanation for this desktop.
    fn sync_glass(&self) {
        let was = self.syncing.replace(true);
        let mode = self.design.mode();
        if let Some(i) = GlassMode::ALL.iter().position(|m| *m == mode) {
            if self.glass.selected() != Some(i) {
                self.glass.set_selected(i);
            }
        }
        self.glass_note
            .set_text(&format!("{}. {}", mode.display_name(), self.design.explanation()));
        self.syncing.set(was);
    }

    fn sync(&self) {
        self.syncing.set(true);
        let store = &self.store;
        let active = store.active();
        let forced = active.as_ref().and_then(|a| a.forced_dark);
        let static_theme = store.static_theme();

        if let Some(i) = Appearance::ALL.iter().position(|a| *a == store.appearance()) {
            if self.appearance.selected() != Some(i) {
                self.appearance.set_selected(i);
            }
        }
        self.appearance.root.set_sensitive(forced.is_none());
        let appearance_text = match (forced, active.as_ref()) {
            (Some(dark), Some(a)) => format!(
                "{} has a {} background, so it sets the appearance.",
                a.name,
                if dark { "dark" } else { "light" }
            ),
            _ => match store.appearance() {
                Appearance::System => "Follows your desktop's light or dark setting.".to_owned(),
                Appearance::Light => "Always light.".to_owned(),
                Appearance::Dark => "Always dark.".to_owned(),
            },
        };
        self.appearance_note.set_text(&appearance_text);

        let dynamic = store.dynamic_source();
        if let Some(i) = DynamicSource::ALL.iter().position(|d| *d == dynamic) {
            if self.dynamic.selected() != Some(i) {
                self.dynamic.set_selected(i);
            }
        }
        let dyn_text = match (dynamic, store.phone_status(), store.has_phone_palette()) {
            (DynamicSource::Off, _, _) => "Colours come from the seed or theme you pick.",
            (DynamicSource::Phone, PhoneStatus::Available, _) => "Following your phone's Material You palette.",
            (DynamicSource::Phone, PhoneStatus::Unsupported, _) => {
                "This phone doesn't share Material You colours (needs Android 12+ and a current companion). Showing the theme you pick."
            }
            (DynamicSource::Phone, PhoneStatus::Waiting, true) => "Using the last palette your phone shared.",
            (DynamicSource::Phone, PhoneStatus::Waiting, false) => {
                "Waiting for the phone to share its palette. Showing the theme you pick until then."
            }
        };
        self.dynamic_note.set_text(dyn_text);

        for (p, b) in &self.swatches {
            if static_theme == StaticTheme::Monet(*p) {
                b.add_css_class("cs-selected");
            } else {
                b.remove_css_class("cs-selected");
            }
        }
        let fallback_word = if dynamic == DynamicSource::Off { "" } else { "Fallback: " };
        self.seed_note.set_text(&match &static_theme {
            StaticTheme::Monet(p) => format!("{fallback_word}{}", p.display_name()),
            _ => "A terminal theme is active. Pick a seed to switch back.".to_owned(),
        });

        let catalog = store.catalog();
        let count = if store.catalog_loaded() { catalog.bundled_count() } else { 0 };
        let mut sub = if count > 0 { format!("{count} themes") } else { "Ghostty theme collection".to_owned() };
        let chosen = match &static_theme {
            StaticTheme::Monet(_) => None,
            StaticTheme::Terminal(n) => Some(n.clone()),
            StaticTheme::Custom(p) => Some(catalog.find_user(p).map(|t| t.name.clone()).unwrap_or_else(|| {
                p.file_stem()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            })),
        };
        if let Some(name) = chosen.filter(|n| !n.is_empty()) {
            sub = format!("{fallback_word}{name} · {sub}");
        }
        self.terminal_sub.set_text(&sub);

        self.accent_row.row.set_visible(static_theme.is_terminal_style());
        if let Some(i) = ThemeAccent::ALL.iter().position(|a| *a == store.accent()).and_then(|i| u32::try_from(i).ok()) {
            if self.accent.selected() != i {
                self.accent.set_selected(i);
            }
        }

        let users = catalog.user_count();
        let folder = terminal::user_themes_folder()
            .map(|p| tilde(&p))
            .unwrap_or_else(|| "~/.config/conduit/themes".to_owned());
        self.mine.set_subtitle(&if store.catalog_loaded() {
            format!(
                "{users} theme file{} from {folder}, ~/.config/ghostty/themes and pywal. Ghostty, kitty, pywal and Windows Terminal files work.",
                if users == 1 { "" } else { "s" }
            )
        } else {
            format!("Drop Ghostty, kitty or pywal theme files into {folder}.")
        });

        self.preview.queue_draw();
        self.syncing.set(false);
        self.sync_glass();
        self.sync_list(false);
    }

    /// Rebuilds the list when the query or the catalog changed (`force` for query edits),
    /// otherwise only moves the selection mark.
    fn sync_list(&self, force: bool) {
        if !self.terminal.is_active() {
            return;
        }
        let catalog = self.store.catalog();
        let stale = self
            .listed
            .borrow()
            .upgrade()
            .is_none_or(|c| !Rc::ptr_eq(&c, &catalog));
        if force || stale {
            self.rebuild_list(&catalog);
        }
        let current = self.store.static_theme();
        let keys = self.keys.borrow();
        let mut i = 0;
        while let Some(row) = self.list.row_at_index(i) {
            let selected = usize::try_from(i)
                .ok()
                .and_then(|i| keys.get(i))
                .is_some_and(|k| *k == current);
            if selected {
                row.add_css_class("cs-selected");
            } else {
                row.remove_css_class("cs-selected");
            }
            i += 1;
        }
    }

    fn rebuild_list(&self, catalog: &Rc<Catalog>) {
        self.list.remove_all();
        self.listed.replace(Rc::downgrade(catalog));
        let mut keys = Vec::new();
        if !self.store.catalog_loaded() && catalog.entries.is_empty() {
            self.list_note.set_text("Loading themes…");
            self.keys.replace(keys);
            return;
        }
        let filter = match self.filter.selected() {
            Some(1) => ModeFilter::Dark,
            Some(2) => ModeFilter::Light,
            _ => ModeFilter::All,
        };
        let query = self.search.text();
        let hits = catalog.search(query.as_str(), filter);
        for entry in hits.iter().take(MAX_LIST_ROWS) {
            let t = &entry.theme;
            let row = gtk::ListBoxRow::new();
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            line.set_margin_top(8);
            line.set_margin_bottom(8);
            line.set_margin_start(10);
            line.set_margin_end(10);
            let mut colors = vec![t.background, t.foreground];
            colors.extend([1usize, 2, 3, 4, 5, 6].iter().map(|i| t.ansi[*i]));
            line.append(&strip_area(colors, 96, 20));
            let name = gtk::Label::new(Some(&t.name));
            name.set_xalign(0.0);
            name.set_hexpand(true);
            name.set_ellipsize(gtk::pango::EllipsizeMode::End);
            name.add_css_class("cg-body");
            name.add_css_class("cg-ink");
            line.append(&name);
            let key = match &entry.origin {
                ThemeOrigin::Bundled => StaticTheme::Terminal(t.name.clone()),
                ThemeOrigin::User(p) => {
                    let tag = gtk::Label::new(Some("Yours"));
                    tag.add_css_class("cg-caption");
                    tag.add_css_class("cg-ink-muted");
                    line.append(&tag);
                    StaticTheme::Custom(p.clone())
                }
            };
            row.set_child(Some(&line));
            row.set_tooltip_text(Some(if t.is_dark() { "Dark background" } else { "Light background" }));
            set_accessible_label(&row, &t.name, false);
            self.list.append(&row);
            keys.push(key);
        }
        self.keys.replace(keys);
        let note = if hits.is_empty() {
            if query.trim().is_empty() {
                "No themes.".to_owned()
            } else {
                format!("No themes match “{}”.", query.trim())
            }
        } else if hits.len() > MAX_LIST_ROWS {
            format!("Showing {MAX_LIST_ROWS} of {}. Search to narrow the list.", hits.len())
        } else {
            format!("{} theme{}", hits.len(), if hits.len() == 1 { "" } else { "s" })
        };
        self.list_note.set_text(&note);
    }
}

fn tilde(p: &std::path::Path) -> String {
    let s = p.display().to_string();
    match std::env::var("HOME") {
        Ok(h) if !h.is_empty() && s.starts_with(&h) => format!("~{}", &s[h.len()..]),
        _ => s,
    }
}

/// A four-quadrant PixelOS seed circle.
fn swatch_circle(colors: [Rgb; 4], size: i32) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    area.set_content_width(size);
    area.set_content_height(size);
    area.set_accessible_role(gtk::AccessibleRole::Presentation);
    area.set_draw_func(move |_, cr, w, h| {
        let (cx, cy) = (f64::from(w) / 2.0, f64::from(h) / 2.0);
        let r = cx.min(cy);
        let pi = std::f64::consts::PI;
        // top-left, top-right, bottom-left, bottom-right
        let arcs = [(pi, 1.5 * pi), (1.5 * pi, 2.0 * pi), (0.5 * pi, pi), (0.0, 0.5 * pi)];
        for (c, (a0, a1)) in colors.iter().zip(arcs) {
            cr.set_source_rgb(c.r, c.g, c.b);
            cr.move_to(cx, cy);
            cr.arc(cx, cy, r, a0, a1);
            cr.close_path();
            let _ = cr.fill();
        }
    });
    area
}

fn strip_area(colors: Vec<Rgb>, width: i32, height: i32) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    area.set_content_width(width);
    area.set_content_height(height);
    area.set_valign(gtk::Align::Center);
    area.set_accessible_role(gtk::AccessibleRole::Presentation);
    area.set_draw_func(move |_, cr, w, h| draw_strip(cr, &colors, f64::from(w), f64::from(h)));
    area
}

/// A pill of equal color segments.
fn draw_strip(cr: &gtk::cairo::Context, colors: &[Rgb], w: f64, h: f64) {
    if colors.is_empty() || w <= 0.0 || h <= 0.0 {
        return;
    }
    let r = h / 2.0;
    let pi = std::f64::consts::PI;
    cr.new_path();
    cr.arc(r, r, r, 0.5 * pi, 1.5 * pi);
    cr.arc(w - r, r, r, 1.5 * pi, 0.5 * pi);
    cr.close_path();
    cr.clip();
    let seg = w / colors.len() as f64;
    for (i, c) in colors.iter().enumerate() {
        cr.set_source_rgb(c.r, c.g, c.b);
        cr.rectangle(seg * i as f64, 0.0, seg + 1.0, h);
        let _ = cr.fill();
    }
    cr.reset_clip();
}

//! Liquid Glass Expressive: the PixelOS Material 3 Expressive design system (`macos/DESIGN.md`)
//! with a liquid-glass layer for Linux compositors. Docs: `docs/linux/DESIGN.md`.
//!
//! * [`glass`]: compositor detection and `glass_mode` resolution (pure, tested).
//! * [`tokens`]: type, shape, motion, icon names and the glass colour tokens solved for 4.5:1
//!   text contrast over any desktop (pure, tested). Colours come from the theme crate's
//!   [`ThemeRoles`]; nothing here re-derives a palette.
//! * [`css`]: the stylesheet generator (pure, tested).
//! * [`widgets`]: builder functions for every component (`cg-*` classes).
//! * [`gallery`]: a window that shows every component for visual QA.
//! * [`fonts`]: loads the bundled Material Symbols Rounded and Plus Jakarta Sans for this process.
//! * [`icon()`] / [`icon`]: Material Symbols ligature icons with a FILL axis, Adwaita fallback.
//! * [`motion`]: PixelMotion springs (`adw::SpringParams`), page entry, the nav glide.
//! * [`snapshot`]: PNG snapshots for `linux/scripts/design-shots.sh` (`CONDUIT_SNAPSHOT_DIR`).
//! * [`demo`]: labelled sample content for the gallery.
//!
//! One translucent layer only: windows that call [`style_window`] get the Monet `surface` at a
//! solved alpha so blur-capable compositors (Hyprland by default) blur the desktop behind them;
//! everything on top is an `rgba()` fill. GTK has no backdrop-filter and nothing here fakes one.
//!
//! # Wiring
//!
//! ```ignore
//! // main.rs
//! mod design;
//! // app.rs startup(), right after crate::theme::install(&ctx) (already wired). It also loads
//! // the bundled fonts and, when CONDUIT_SNAPSHOT_DIR is set, runs the screenshot walk:
//! crate::design::install(&ctx);
//! // Page switches (ui/window.rs, where the section stack is built):
//! crate::design::motion::configure_stack(&stack);
//! // When a page becomes visible (e.g. in the navigator closure, after set_visible_child):
//! crate::design::motion::stagger_in(&page_content_box);
//! // ui/window.rs build(), after creating `win`:
//! crate::design::style_window(&win);
//! // ui/settings.rs, in the appearance group:
//! group.add(&crate::design::glass_mode_row(ctx));
//! ```

// Some builders and token accessors are only used by the gallery or by tests for now.
#![allow(dead_code)]

pub mod ambient;
pub mod backdrop;
pub mod css;
pub mod demo;
pub mod fonts;
pub mod gallery;
pub mod glass;
pub mod icon;
pub mod mac;
pub mod material;
pub mod motion;
pub mod phone;
pub mod picture;
pub mod snapshot;
pub mod tokens;
pub mod widgets;

pub use icon::icon;
// The Lens entry points page code uses (re-exported for short paths).
#[allow(unused_imports)]
pub use ambient::AmbientLayer;
#[allow(unused_imports)]
pub use material::{glass_panel, glass_surface, GlassSurface, GlassVariant};
#[allow(unused_imports)]
pub use phone::{HeroPhone, LockScreen, PhonePower};
#[allow(unused_imports)]
pub use tokens::LensTokens;

use crate::state::Changes;
use crate::theme::roles::{MonetPreset, ThemeRoles};
use crate::ui::Ctx;
use adw::prelude::*;
use glass::{Compositor, Environment, GlassLevel, GlassMode};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use tokens::GlassTokens;

/// `Settings::extra` key holding the look, a [`GlassMode`] id (`off` is Pixel, `on` Liquid Glass).
pub const KEY_GLASS_MODE: &str = "glass_mode";
/// `Settings::extra` key holding how tinted the glass is, 0 (clear) to 100 (tinted).
pub const KEY_GLASS_TINT: &str = "glass_tint";
/// The CSS class that opts a window into the translucent glass layer.
pub const WINDOW_CLASS: &str = "cg-glass-window";
/// Development overrides for the look (`on` | `off`) and the tint (0..100); the screenshot harness
/// sets them.
pub const ENV_GLASS_MODE: &str = "CONDUIT_GLASS_MODE";
pub const ENV_GLASS_TINT: &str = "CONDUIT_GLASS_TINT";

/// Where the palette comes from.
enum Source {
    /// The app's [`crate::theme::ThemeStore`] (follows presets, terminal and phone themes).
    Theme,
    /// No theme store (the standalone gallery): a seed preset in the current light/dark mode.
    Preset(MonetPreset),
}

/// Owns the display-wide CSS provider and regenerates it when an input changes.
pub struct DesignStore {
    provider: gtk::CssProvider,
    ctx: Option<Ctx>,
    source: RefCell<Source>,
    roles: RefCell<ThemeRoles>,
    lens: RefCell<Rc<tokens::LensTokens>>,
    /// Mode for the standalone store (with a `Ctx` the setting is the source of truth).
    local_mode: Cell<GlassMode>,
    local_tint: Cell<f64>,
    compositor: Compositor,
    loaded: RefCell<String>,
    listeners: RefCell<Vec<Rc<dyn Fn()>>>,
}

thread_local! {
    static STORE: RefCell<Option<Rc<DesignStore>>> = const { RefCell::new(None) };
}

/// The installed store, if any.
pub fn store() -> Option<Rc<DesignStore>> {
    STORE.with(|s| s.borrow().clone())
}

/// Installs the design system for the app (main thread, after [`crate::theme::install`]).
/// Follows the theme store's palette, the look and its tint, high contrast and
/// `gtk-enable-animations`. Later calls return the same store.
pub fn install(ctx: &Ctx) -> Rc<DesignStore> {
    if let Some(s) = store() {
        return s;
    }
    fonts::load();
    mac::install(Some(ctx));
    let theme = crate::theme::install(ctx);
    let roles = theme
        .active()
        .map(|a| a.roles)
        .unwrap_or_else(|| MonetPreset::PixelBlue.roles(adw::StyleManager::default().is_dark()));
    let s = DesignStore::new(Some(ctx.clone()), Source::Theme, roles);

    let weak = Rc::downgrade(&s);
    let theme_weak = Rc::downgrade(&theme);
    theme.connect_changed(move || {
        if let (Some(s), Some(t)) = (weak.upgrade(), theme_weak.upgrade()) {
            if let Some(active) = t.active() {
                s.roles.replace(active.roles);
                s.refresh();
            }
        }
    });
    let weak = Rc::downgrade(&s);
    ctx.state.listen(move |_, changes| {
        if changes.contains(Changes::SETTINGS) {
            if let Some(s) = weak.upgrade() {
                s.refresh();
            }
        }
    });
    snapshot::run_app(ctx);
    s
}

/// Installs a store without app state (the gallery run on its own): Pixel Blue (or `preset`)
/// in the style manager's light/dark mode, mode kept in memory. Returns the existing store if
/// one is installed.
pub fn install_standalone(preset: MonetPreset) -> Rc<DesignStore> {
    if let Some(s) = store() {
        return s;
    }
    fonts::load();
    let roles = preset.roles(adw::StyleManager::default().is_dark());
    DesignStore::new(None, Source::Preset(preset), roles)
}

/// Opts a window into the glass layer (adds [`WINDOW_CLASS`]).
pub fn style_window(win: &impl IsA<gtk::Widget>) {
    win.add_css_class(WINDOW_CLASS);
}

impl DesignStore {
    fn new(ctx: Option<Ctx>, source: Source, roles: ThemeRoles) -> Rc<DesignStore> {
        let provider = gtk::CssProvider::new();
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 2,
            );
        }
        let s = Rc::new(DesignStore {
            provider,
            ctx,
            source: RefCell::new(source),
            roles: RefCell::new(roles),
            lens: RefCell::new(Rc::new(tokens::LensTokens::new(&roles, GlassLevel::Glass))),
            local_mode: Cell::new(GlassMode::Off),
            local_tint: Cell::new(glass::DEFAULT_TINT),
            compositor: glass::detect_from_process(),
            loaded: RefCell::new(String::new()),
            listeners: RefCell::new(Vec::new()),
        });
        STORE.with(|cell| *cell.borrow_mut() = Some(Rc::clone(&s)));
        s.refresh();

        let sm = adw::StyleManager::default();
        let weak = Rc::downgrade(&s);
        sm.connect_high_contrast_notify(move |_| {
            if let Some(s) = weak.upgrade() {
                s.refresh();
            }
        });
        let weak = Rc::downgrade(&s);
        sm.connect_dark_notify(move |sm| {
            if let Some(s) = weak.upgrade() {
                let preset = match &*s.source.borrow() {
                    Source::Preset(p) => Some(*p),
                    Source::Theme => None, // the theme store re-applies and notifies us
                };
                if let Some(p) = preset {
                    s.roles.replace(p.roles(sm.is_dark()));
                    s.refresh();
                }
            }
        });
        if let Some(settings) = gtk::Settings::default() {
            let weak = Rc::downgrade(&s);
            settings.connect_gtk_enable_animations_notify(move |_| {
                if let Some(s) = weak.upgrade() {
                    s.refresh();
                }
            });
        }
        s
    }

    /// The look the user chose.
    pub fn mode(&self) -> GlassMode {
        if let Ok(v) = std::env::var(ENV_GLASS_MODE) {
            return GlassMode::from_id(&v);
        }
        match &self.ctx {
            Some(ctx) => ctx
                .settings
                .borrow()
                .extra
                .get(KEY_GLASS_MODE)
                .and_then(|v| v.as_str())
                .map(GlassMode::from_id)
                .unwrap_or_default(),
            None => self.local_mode.get(),
        }
    }

    /// Stores the mode (in settings when the app is running) and regenerates the CSS.
    pub fn set_mode(&self, mode: GlassMode) {
        match &self.ctx {
            Some(ctx) => {
                if self.mode() != mode {
                    ctx.update_settings(|s| {
                        s.extra
                            .insert(KEY_GLASS_MODE.to_owned(), mode.id().to_owned().into());
                    });
                }
            }
            None => self.local_mode.set(mode),
        }
        self.refresh();
    }

    /// How tinted the glass is, 0 (clear) to 1.
    pub fn tint(&self) -> f64 {
        if let Some(v) = std::env::var(ENV_GLASS_TINT).ok().and_then(|v| v.trim().parse().ok()) {
            return glass::tint_from(Some(v), None);
        }
        match &self.ctx {
            Some(ctx) => {
                let s = ctx.settings.borrow();
                glass::tint_from(
                    s.extra.get(KEY_GLASS_TINT).and_then(|v| v.as_f64()),
                    s.extra.get(KEY_GLASS_MODE).and_then(|v| v.as_str()),
                )
            }
            None => self.local_tint.get(),
        }
    }

    pub fn set_tint(&self, tint: f64) {
        let percent = (tint.clamp(0.0, 1.0) * 100.0).round();
        match &self.ctx {
            Some(ctx) => {
                if (self.tint() * 100.0).round() != percent {
                    ctx.update_settings(|s| {
                        s.extra.insert(KEY_GLASS_TINT.to_owned(), percent.into());
                    });
                }
            }
            None => self.local_tint.set(percent / 100.0),
        }
        self.refresh();
    }

    /// Standalone stores only: switches the seed preset (no-op when following the theme store).
    pub fn set_preview_preset(&self, preset: MonetPreset) {
        let is_preset = matches!(&*self.source.borrow(), Source::Preset(_));
        if is_preset {
            self.source.replace(Source::Preset(preset));
            self.roles
                .replace(preset.roles(adw::StyleManager::default().is_dark()));
            self.refresh();
        }
    }

    pub fn follows_theme(&self) -> bool {
        matches!(&*self.source.borrow(), Source::Theme)
    }

    pub fn environment(&self) -> Environment {
        Environment {
            compositor: self.compositor,
            composited: gtk::gdk::Display::default()
                .map(|d| d.is_composited())
                .unwrap_or(false),
            high_contrast: adw::StyleManager::default().is_high_contrast(),
        }
    }

    pub fn level(&self) -> GlassLevel {
        if mac::enabled() {
            return GlassLevel::Solid; // solid surfaces everywhere
        }
        glass::resolve(self.mode(), self.environment())
    }

    /// One honest sentence about what the look does on this desktop.
    pub fn explanation(&self) -> &'static str {
        glass::explain(self.environment(), self.mode())
    }

    pub fn roles(&self) -> ThemeRoles {
        *self.roles.borrow()
    }

    pub fn tokens(&self) -> GlassTokens {
        GlassTokens::tinted(&self.roles.borrow(), self.level(), self.tint())
    }

    /// The Lens tokens for the current palette and level (cached per stylesheet refresh).
    pub fn lens(&self) -> Rc<tokens::LensTokens> {
        Rc::clone(&self.lens.borrow())
    }

    fn animations(&self) -> bool {
        gtk::Settings::default()
            .map(|s| s.is_gtk_enable_animations())
            .unwrap_or(true)
    }

    /// Regenerates the stylesheet; reloads the provider only when it changed.
    pub fn refresh(&self) {
        let roles = *self.roles.borrow();
        let level = self.level();
        let tint = self.tint();
        let tokens = GlassTokens::tinted(&roles, level, tint);
        let mut lens = tokens::LensTokens::tinted(&roles, level, tint);
        if picture::is_shown() {
            lens = lens.over_picture();
        }
        let sheet = css::stylesheet_lens(
            &roles,
            &tokens,
            &lens,
            css::CssOptions {
                animations: self.animations(),
            },
        );
        self.lens.replace(Rc::new(lens));
        if *self.loaded.borrow() != sheet {
            self.provider.load_from_string(&sheet);
            self.loaded.replace(sheet);
            ambient::redraw_everything();
            let listeners: Vec<Rc<dyn Fn()>> = self.listeners.borrow().clone();
            for f in listeners {
                f();
            }
        }
    }

    /// Runs `f` after every stylesheet change. Hold widgets weakly inside `f`.
    pub fn connect_changed(&self, f: impl Fn() + 'static) {
        self.listeners.borrow_mut().push(Rc::new(f));
    }
}

/// A Settings row for the glass mode with an honest explanation of what it does here.
pub fn glass_mode_row(ctx: &Ctx) -> adw::ComboRow {
    let s = install(ctx);
    mode_row(&s)
}

/// The glass mode row for any store (used by the gallery too).
pub fn mode_row(s: &Rc<DesignStore>) -> adw::ComboRow {
    let names: Vec<&str> = GlassMode::ALL.iter().map(|m| m.display_name()).collect();
    let row = adw::ComboRow::builder()
        .title("Look")
        .model(&gtk::StringList::new(&names))
        .build();
    let index = GlassMode::ALL
        .iter()
        .position(|m| *m == s.mode())
        .unwrap_or(0);
    row.set_selected(u32::try_from(index).unwrap_or(0));
    row.set_subtitle(s.explanation());
    let weak = Rc::downgrade(s);
    row.connect_selected_notify(move |row| {
        let Some(s) = weak.upgrade() else { return };
        let i = usize::try_from(row.selected()).unwrap_or(0);
        if let Some(mode) = GlassMode::ALL.get(i) {
            s.set_mode(*mode);
        }
        row.set_subtitle(s.explanation());
    });
    let weak_row = row.downgrade();
    let weak = Rc::downgrade(s);
    s.connect_changed(move || {
        if let (Some(row), Some(s)) = (weak_row.upgrade(), weak.upgrade()) {
            row.set_subtitle(s.explanation());
        }
    });
    row
}

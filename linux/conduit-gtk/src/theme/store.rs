//! The live theme store (`PixelThemeStore.swift`): reads the choices from settings, resolves
//! the palette, drives `adw::StyleManager` (Light / Dark / System), loads the generated CSS into
//! one display-wide provider, follows the phone's Material You palette from telemetry, and
//! pushes the active palette to the phone companion ("Match Mac") with
//! `ConduitClient::set_mac_theme` once per session and on every change.
//!
//! Settings: `theme` (`system` | `light` | `dark`, an existing field) plus these keys kept in
//! `Settings::extra`: `theme_static` (`monet:<id>` | `terminal:<name>` | `custom:<path>`),
//! `theme_dynamic` (`off` | `phone`), `theme_accent` (`auto` | `red` …) and
//! `theme_phone_tones` (65 ints, the last phone palette so it survives offline starts).
//! Nothing here logs palette contents or theme names.

use super::css;
use super::roles::{roles_from_terminal, MonetPreset, PhonePalettes, ThemeAccent, ThemeRoles};
use super::terminal::Catalog;
use crate::client::HubEvent;
use crate::state::Changes;
use crate::ui::Ctx;
use adw::prelude::*;
use conduit_ffi::{ConnState, MacThemeInfo, PhoneThemeInfo, TelemetryUpdate};
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::Duration;

pub const KEY_STATIC: &str = "theme_static";
pub const KEY_DYNAMIC: &str = "theme_dynamic";
pub const KEY_ACCENT: &str = "theme_accent";
pub const KEY_PHONE_TONES: &str = "theme_phone_tones";
/// Byte limit of the theme name on the wire (`MAX_MAC_THEME_NAME_LEN`).
const MAX_NAME_BYTES: usize = 128;
/// Coalesces rapid changes (scrolling through themes) into one `theme.set`.
const PUSH_DELAY: Duration = Duration::from_millis(350);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Appearance {
    System,
    Light,
    Dark,
}

impl Appearance {
    pub const ALL: [Appearance; 3] = [Appearance::System, Appearance::Light, Appearance::Dark];

    pub fn id(self) -> &'static str {
        match self {
            Appearance::System => "system",
            Appearance::Light => "light",
            Appearance::Dark => "dark",
        }
    }

    pub fn from_id(id: &str) -> Appearance {
        Appearance::ALL
            .into_iter()
            .find(|a| a.id() == id)
            .unwrap_or(Appearance::System)
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Appearance::System => "System",
            Appearance::Light => "Light",
            Appearance::Dark => "Dark",
        }
    }
}

/// Where dynamic color comes from. When the source has nothing to offer, the static theme shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DynamicSource {
    Off,
    Phone,
}

impl DynamicSource {
    pub const ALL: [DynamicSource; 2] = [DynamicSource::Off, DynamicSource::Phone];

    pub fn id(self) -> &'static str {
        match self {
            DynamicSource::Off => "off",
            DynamicSource::Phone => "phone",
        }
    }

    pub fn from_id(id: &str) -> DynamicSource {
        DynamicSource::ALL
            .into_iter()
            .find(|d| d.id() == id)
            .unwrap_or(DynamicSource::Off)
    }

    pub fn display_name(self) -> &'static str {
        match self {
            DynamicSource::Off => "Off",
            DynamicSource::Phone => "Phone (Material You)",
        }
    }
}

/// A static theme: a Monet seed preset, a bundled terminal theme, or a user theme file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StaticTheme {
    Monet(MonetPreset),
    Terminal(String),
    Custom(PathBuf),
}

impl StaticTheme {
    pub fn storage_value(&self) -> String {
        match self {
            StaticTheme::Monet(p) => format!("monet:{}", p.id()),
            StaticTheme::Terminal(n) => format!("terminal:{n}"),
            StaticTheme::Custom(p) => format!("custom:{}", p.display()),
        }
    }

    pub fn from_storage(v: &str) -> Option<StaticTheme> {
        let (kind, value) = v.split_once(':')?;
        if value.is_empty() {
            return None;
        }
        match kind {
            "monet" => MonetPreset::from_id(value).map(StaticTheme::Monet),
            "terminal" => Some(StaticTheme::Terminal(value.to_owned())),
            "custom" if value.starts_with('/') => Some(StaticTheme::Custom(PathBuf::from(value))),
            _ => None,
        }
    }

    pub fn is_terminal_style(&self) -> bool {
        !matches!(self, StaticTheme::Monet(_))
    }
}

/// What the phone has told us about its Material You palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhoneStatus {
    /// No palette received this run (a saved one may still be in use).
    Waiting,
    Available,
    /// Older companion or Android without Material You colors.
    Unsupported,
}

/// The palette in use right now.
#[derive(Debug, Clone, PartialEq)]
pub struct ActiveTheme {
    pub roles: ThemeRoles,
    pub name: String,
    /// Set when a terminal / user theme defines its own background and so the appearance.
    pub forced_dark: Option<bool>,
    /// The chosen dynamic source had nothing to offer and the static theme is showing.
    pub fallback: bool,
}

pub struct ThemeStore {
    ctx: Ctx,
    provider: gtk::CssProvider,
    font: Option<String>,
    catalog: RefCell<Rc<Catalog>>,
    catalog_full: Cell<bool>,
    catalog_loading: Cell<bool>,
    phone: RefCell<Option<PhonePalettes>>,
    phone_status: Cell<PhoneStatus>,
    active: RefCell<Option<ActiveTheme>>,
    applying: Cell<bool>,
    applied_key: RefCell<String>,
    active_epoch: Cell<Option<u64>>,
    pushed: RefCell<Option<(u64, MacThemeInfo)>>,
    push_gen: Cell<u64>,
    listeners: RefCell<Vec<Rc<dyn Fn()>>>,
}

impl ThemeStore {
    /// Builds the store, installs the CSS provider for the default display, applies the saved
    /// theme and hooks the style manager, the hub and settings changes.
    pub fn new(ctx: &Ctx) -> Rc<ThemeStore> {
        let provider = gtk::CssProvider::new();
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
            );
        }
        let phone = read_phone_tones(ctx);
        let store = Rc::new(ThemeStore {
            ctx: ctx.clone(),
            provider,
            font: detect_font(),
            catalog: RefCell::new(Rc::new(Catalog::default())),
            catalog_full: Cell::new(false),
            catalog_loading: Cell::new(false),
            phone: RefCell::new(phone),
            phone_status: Cell::new(PhoneStatus::Waiting),
            active: RefCell::new(None),
            applying: Cell::new(false),
            applied_key: RefCell::new(String::new()),
            active_epoch: Cell::new(None),
            pushed: RefCell::new(None),
            push_gen: Cell::new(0),
            listeners: RefCell::new(Vec::new()),
        });
        if store.static_theme().is_terminal_style() {
            // CPU only (no I/O): the first frame already has the right colors for bundled
            // themes; user files arrive with the full load below.
            store.catalog.replace(Rc::new(Catalog::bundled()));
            store.ensure_catalog();
        }
        store.apply();

        let weak = Rc::downgrade(&store);
        adw::StyleManager::default().connect_dark_notify(move |_| {
            if let Some(s) = weak.upgrade() {
                s.apply();
            }
        });

        let weak = Rc::downgrade(&store);
        ctx.hub.subscribe(move |ev| {
            if let Some(s) = weak.upgrade() {
                s.on_hub_event(ev);
            }
        });

        let weak = Rc::downgrade(&store);
        ctx.state.listen(move |_, changes| {
            if !changes.contains(Changes::SETTINGS) {
                return;
            }
            if let Some(s) = weak.upgrade() {
                if *s.applied_key.borrow() != s.settings_key() {
                    s.apply();
                }
            }
        });
        store
    }

    // MARK: Choices

    fn extra_str(&self, key: &str) -> Option<String> {
        self.ctx
            .settings
            .borrow()
            .extra
            .get(key)
            .and_then(|v| v.as_str())
            .map(str::to_owned)
    }

    pub fn appearance(&self) -> Appearance {
        Appearance::from_id(self.ctx.settings.borrow().theme.trim())
    }

    pub fn static_theme(&self) -> StaticTheme {
        self.extra_str(KEY_STATIC)
            .and_then(|v| StaticTheme::from_storage(&v))
            .unwrap_or(StaticTheme::Monet(MonetPreset::PixelBlue))
    }

    pub fn dynamic_source(&self) -> DynamicSource {
        self.extra_str(KEY_DYNAMIC)
            .map(|v| DynamicSource::from_id(&v))
            .unwrap_or(DynamicSource::Off)
    }

    pub fn accent(&self) -> ThemeAccent {
        self.extra_str(KEY_ACCENT)
            .and_then(|v| ThemeAccent::from_id(&v))
            .unwrap_or(ThemeAccent::Auto)
    }

    pub fn phone_status(&self) -> PhoneStatus {
        self.phone_status.get()
    }

    pub fn has_phone_palette(&self) -> bool {
        self.phone.borrow().is_some()
    }

    pub fn set_appearance(self: &Rc<Self>, a: Appearance) {
        if self.appearance() == a {
            return;
        }
        self.ctx.update_settings(|s| s.theme = a.id().to_owned());
        self.apply();
    }

    pub fn set_static_theme(self: &Rc<Self>, t: StaticTheme) {
        if self.static_theme() == t {
            return;
        }
        if t.is_terminal_style() {
            self.ensure_catalog();
        }
        let v = t.storage_value();
        self.ctx.update_settings(|s| {
            s.extra.insert(KEY_STATIC.to_owned(), v.into());
        });
        self.apply();
    }

    pub fn set_dynamic_source(self: &Rc<Self>, d: DynamicSource) {
        if self.dynamic_source() == d {
            return;
        }
        self.ctx.update_settings(|s| {
            s.extra
                .insert(KEY_DYNAMIC.to_owned(), d.id().to_owned().into());
        });
        self.apply();
    }

    pub fn set_accent(self: &Rc<Self>, a: ThemeAccent) {
        if self.accent() == a {
            return;
        }
        self.ctx.update_settings(|s| {
            s.extra
                .insert(KEY_ACCENT.to_owned(), a.id().to_owned().into());
        });
        self.apply();
    }

    fn settings_key(&self) -> String {
        format!(
            "{}|{}|{}|{}",
            self.appearance().id(),
            self.static_theme().storage_value(),
            self.dynamic_source().id(),
            self.accent().id()
        )
    }

    // MARK: Catalog

    pub fn catalog(&self) -> Rc<Catalog> {
        Rc::clone(&self.catalog.borrow())
    }

    pub fn catalog_loaded(&self) -> bool {
        self.catalog_full.get()
    }

    /// Loads the full catalog (packaged copy + user theme files) off the main thread, once.
    pub fn ensure_catalog(self: &Rc<Self>) {
        if self.catalog_full.get() || self.catalog_loading.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        self.ctx.hub.spawn_blocking(Catalog::load, move |cat| {
            if let Some(s) = weak.upgrade() {
                s.catalog.replace(Rc::new(cat));
                s.catalog_full.set(true);
                s.catalog_loading.set(false);
                s.apply_forced();
            }
        });
    }

    /// Re-reads the user theme folders (and the packaged catalog).
    pub fn reload_catalog(self: &Rc<Self>) {
        if self.catalog_loading.get() {
            return;
        }
        self.catalog_full.set(false);
        self.ensure_catalog();
    }

    // MARK: Resolution

    /// The active palette (always `Some` after construction).
    pub fn active(&self) -> Option<ActiveTheme> {
        self.active.borrow().clone()
    }

    fn static_roles(&self, prefer_dark: bool) -> (ThemeRoles, String, Option<bool>) {
        let cat = self.catalog();
        let theme = match self.static_theme() {
            StaticTheme::Monet(p) => {
                return (p.roles(prefer_dark), p.display_name().to_owned(), None)
            }
            StaticTheme::Terminal(name) => cat.find_bundled(&name).cloned(),
            StaticTheme::Custom(path) => cat.find_user(&path).cloned(),
        };
        match theme {
            Some(t) => (
                roles_from_terminal(&t, self.accent()),
                t.name.clone(),
                Some(t.is_dark()),
            ),
            // Not loaded yet or the file vanished: Pixel Blue until it shows up.
            None => (
                MonetPreset::PixelBlue.roles(prefer_dark),
                MonetPreset::PixelBlue.display_name().to_owned(),
                None,
            ),
        }
    }

    fn resolve(&self, prefer_dark: bool) -> ActiveTheme {
        // The new look has one palette; only light and dark are a choice.
        if crate::design::mac::enabled() {
            return ActiveTheme {
                roles: crate::design::mac::roles(prefer_dark),
                name: "Conduit".to_owned(),
                forced_dark: None,
                fallback: false,
            };
        }
        if self.dynamic_source() == DynamicSource::Phone {
            if let Some(p) = self.phone.borrow().as_ref() {
                return ActiveTheme {
                    roles: p.roles(prefer_dark),
                    name: "Phone colors".to_owned(),
                    forced_dark: None,
                    fallback: false,
                };
            }
            let (roles, name, forced_dark) = self.static_roles(prefer_dark);
            return ActiveTheme {
                roles,
                name,
                forced_dark,
                fallback: true,
            };
        }
        let (roles, name, forced_dark) = self.static_roles(prefer_dark);
        ActiveTheme {
            roles,
            name,
            forced_dark,
            fallback: false,
        }
    }

    /// Whether the static theme (when it shows) forces the appearance.
    fn forced_dark(&self) -> Option<bool> {
        if crate::design::mac::enabled() {
            return None;
        }
        if self.dynamic_source() == DynamicSource::Phone && self.phone.borrow().is_some() {
            return None;
        }
        self.static_roles(true).2
    }

    fn apply_forced(self: &Rc<Self>) {
        self.applied_key.borrow_mut().clear();
        self.apply();
    }

    /// Resolves the palette, sets the color scheme, reloads the CSS, notifies listeners and
    /// schedules the phone push.
    pub fn apply(self: &Rc<Self>) {
        if self.applying.replace(true) {
            return;
        }
        let sm = adw::StyleManager::default();
        let scheme = match self.forced_dark() {
            Some(true) => adw::ColorScheme::ForceDark,
            Some(false) => adw::ColorScheme::ForceLight,
            None => match self.appearance() {
                Appearance::System => adw::ColorScheme::Default,
                Appearance::Light => adw::ColorScheme::ForceLight,
                Appearance::Dark => adw::ColorScheme::ForceDark,
            },
        };
        if sm.color_scheme() != scheme {
            sm.set_color_scheme(scheme);
        }
        let active = self.resolve(sm.is_dark());
        let changed = self.active.borrow().as_ref() != Some(&active);
        if changed {
            self.provider
                .load_from_string(&css::stylesheet(&active.roles, self.font.as_deref()));
            self.active.replace(Some(active));
        }
        self.applied_key.replace(self.settings_key());
        self.applying.set(false);
        if changed {
            self.schedule_push();
        }
        let listeners: Vec<Rc<dyn Fn()>> = self.listeners.borrow().clone();
        for f in listeners {
            f();
        }
    }

    /// Runs `f` after every apply (on the main loop). Listeners live as long as the store; hold
    /// widgets weakly inside `f`.
    pub fn connect_changed(&self, f: impl Fn() + 'static) {
        self.listeners.borrow_mut().push(Rc::new(f));
    }

    // MARK: Phone

    fn on_hub_event(self: &Rc<Self>, ev: &HubEvent) {
        match ev {
            HubEvent::Telemetry(TelemetryUpdate::Theme { theme }) => self.update_from_phone(theme),
            HubEvent::Session(snap) => {
                let epoch = matches!(snap.state, ConnState::Active).then_some(snap.epoch);
                if epoch != self.active_epoch.get() {
                    self.active_epoch.set(epoch);
                    if epoch.is_some() {
                        self.schedule_push();
                    }
                }
            }
            HubEvent::ClientChanged(false) => {
                self.active_epoch.set(None);
                self.pushed.replace(None);
            }
            _ => {}
        }
    }

    /// Feeds the phone's Material You palette (from `telemetry.theme`).
    pub fn update_from_phone(self: &Rc<Self>, info: &PhoneThemeInfo) {
        let Some(palettes) = PhonePalettes::from_info(info) else {
            self.set_phone_status(PhoneStatus::Unsupported);
            return;
        };
        let status_changed = self.phone_status.get() != PhoneStatus::Available;
        self.phone_status.set(PhoneStatus::Available);
        if self.phone.borrow().as_ref() == Some(&palettes) {
            if status_changed {
                self.notify_only();
            }
            return;
        }
        let flat = palettes.flatten();
        self.phone.replace(Some(palettes));
        self.ctx.update_settings(|s| {
            s.extra.insert(KEY_PHONE_TONES.to_owned(), flat.into());
        });
        self.apply_forced();
    }

    fn set_phone_status(&self, st: PhoneStatus) {
        if self.phone_status.replace(st) != st {
            self.notify_only();
        }
    }

    fn notify_only(&self) {
        let listeners: Vec<Rc<dyn Fn()>> = self.listeners.borrow().clone();
        for f in listeners {
            f();
        }
    }

    /// The palette for the phone companion's "Match Mac" theme.
    pub fn mac_theme_info(&self) -> Option<MacThemeInfo> {
        let active = self.active.borrow();
        let a = active.as_ref()?;
        Some(MacThemeInfo {
            name: truncate_bytes(&a.name, MAX_NAME_BYTES),
            is_dark: a.roles.is_dark,
            colors: a.roles.phone_colors(),
        })
    }

    fn schedule_push(self: &Rc<Self>) {
        let gen = self.push_gen.get().wrapping_add(1);
        self.push_gen.set(gen);
        let weak: Weak<ThemeStore> = Rc::downgrade(self);
        glib::timeout_add_local_once(PUSH_DELAY, move || {
            if let Some(s) = weak.upgrade() {
                if s.push_gen.get() == gen {
                    s.push_now();
                }
            }
        });
    }

    fn push_now(self: &Rc<Self>) {
        let Some(epoch) = self.active_epoch.get() else {
            return;
        };
        let Some(info) = self.mac_theme_info() else {
            return;
        };
        if self
            .pushed
            .borrow()
            .as_ref()
            .is_some_and(|(e, i)| *e == epoch && *i == info)
        {
            return;
        }
        self.pushed.replace(Some((epoch, info.clone())));
        let weak = Rc::downgrade(self);
        self.ctx.hub.call(
            move |c| async move { c.set_mac_theme(info).await },
            move |r: Result<(), conduit_ffi::ConduitError>| {
                if let Err(e) = r {
                    // Older companions answer 404; the next change or session retries.
                    log::debug!("phone theme not updated: {}", crate::client::error_text(&e));
                    if let Some(s) = weak.upgrade() {
                        s.pushed.replace(None);
                    }
                }
            },
        );
    }
}

fn read_phone_tones(ctx: &Ctx) -> Option<PhonePalettes> {
    let settings = ctx.settings.borrow();
    let arr = settings.extra.get(KEY_PHONE_TONES)?.as_array()?;
    let v: Option<Vec<u32>> = arr
        .iter()
        .map(|x| x.as_u64().and_then(|n| u32::try_from(n).ok()))
        .collect();
    PhonePalettes::unflatten(&v?)
}

/// `Plus Jakarta Sans` when fontconfig knows it, else `None` (system font).
fn detect_font() -> Option<String> {
    let label = gtk::Label::new(None);
    let families = label.pango_context().list_families();
    families
        .iter()
        .any(|f| f.name().eq_ignore_ascii_case(css::PREFERRED_FONT))
        .then(|| css::PREFERRED_FONT.to_owned())
}

/// Truncates to at most `max` bytes on a char boundary.
pub fn truncate_bytes(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_owned();
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_theme_storage_round_trips() {
        for t in [
            StaticTheme::Monet(MonetPreset::Lavender),
            StaticTheme::Terminal("3024 Night".into()),
            StaticTheme::Custom(PathBuf::from("/home/u/.config/conduit/themes/x.conf")),
        ] {
            assert_eq!(StaticTheme::from_storage(&t.storage_value()), Some(t));
        }
        assert_eq!(StaticTheme::from_storage("monet:nope"), None);
        assert_eq!(StaticTheme::from_storage("custom:relative/path"), None);
        assert_eq!(StaticTheme::from_storage("terminal:"), None);
        assert_eq!(StaticTheme::from_storage("garbage"), None);
    }

    #[test]
    fn enums_default_safely() {
        assert_eq!(Appearance::from_id("bogus"), Appearance::System);
        assert_eq!(Appearance::from_id("dark"), Appearance::Dark);
        assert_eq!(DynamicSource::from_id("phone"), DynamicSource::Phone);
        assert_eq!(DynamicSource::from_id("wallpaper"), DynamicSource::Off);
    }

    #[test]
    fn truncates_on_char_boundaries() {
        assert_eq!(truncate_bytes("abc", 128), "abc");
        let s = "é".repeat(100);
        let t = truncate_bytes(&s, 128);
        assert!(t.len() <= 128 && t.chars().all(|c| c == 'é'));
    }
}

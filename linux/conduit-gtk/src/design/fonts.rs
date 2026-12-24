//! Bundled fonts, loaded for this process only (nothing is installed system-wide): Inter
//! (`InterVariable.ttf`, variable: opsz 14-32, wght 100-900; OFL-1.1) as the default interface
//! face, Google Sans Flex (variable: wght, wdth, opsz, slnt, ROND; OFL-1.1) and Plus Jakarta Sans
//! (OFL-1.1) as interface choices, Google Sans Code (variable wght; OFL-1.1) for numerals and
//! codes, and Material Symbols Rounded (variable: FILL, wght, GRAD, opsz; Apache-2.0) for icons.
//!
//! The interface face is a user setting ([`UiFont`], `Settings.extra["ui_font"]`): one of the
//! bundled faces or any family fontconfig lists. [`set_ui_font`] applies it live by regenerating
//! a small override stylesheet (family plus per-face tracking and optical size for the Lens type
//! roles) that sits right after the design store's provider.
//!
//! Each file is looked up on its own, in order (plus `$XDG_DATA_HOME/conduit/fonts` for a per-user
//! install): every directory in `$CONDUIT_FONT_DIR` (a
//! `:`-separated list), `/usr/share/conduit/fonts` (the Arch package installs there),
//! `/usr/local/share/conduit/fonts`, then in debug builds the repository copies
//! (`linux/conduit-gtk/data/fonts` for the Google Sans files, `macos/Conduit/Resources/Fonts`
//! for the shared ones). The files are added with fontconfig's
//! `FcConfigAppFontAddFile`, which every GTK on Linux already links. Pango's own
//! `pango_font_map_add_font_file` needs pango 1.56, newer than Ubuntu 24.04's 1.52, so it is not
//! used. If Pango's font map already exists when [`load`] runs (the app builds some widgets
//! before `design::install`), it is told to re-read fontconfig (`pango_fc_font_map_config_changed`).
//! [`load`] is idempotent and cheap after the first call.

use gtk::prelude::*;
use std::cell::OnceCell;
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// The icon font family name.
pub const SYMBOLS_FAMILY: &str = "Material Symbols Rounded";
/// Plus Jakarta Sans (bundled interface choice).
pub const TEXT_FAMILY: &str = "Plus Jakarta Sans";
/// Google Sans Flex (bundled interface choice).
pub const UI_FAMILY: &str = "Google Sans Flex";
/// Inter, the default interface face (the family name inside `InterVariable.ttf`).
pub const INTER_FAMILY: &str = "Inter Variable";
/// The Lens numerals / code face.
pub const CODE_FAMILY: &str = "Google Sans Code";
/// Every bundled file.
pub const FILES: [&str; 5] = [
    "MaterialSymbolsRounded.ttf",
    "PlusJakartaSans.ttf",
    "GoogleSansFlex.ttf",
    "GoogleSansCode.ttf",
    "InterVariable.ttf",
];
/// `Settings.extra` key of the interface font: `"inter"`, `"google-sans-flex"`,
/// `"plus-jakarta-sans"` or `"system:<family>"`.
pub const KEY_UI_FONT: &str = "ui_font";
/// Overrides the saved interface font for this run (same values as [`KEY_UI_FONT`]).
pub const ENV_UI_FONT: &str = "CONDUIT_UI_FONT";
/// Overrides the font directory (tests, the screenshot harness, local installs).
pub const ENV_FONT_DIR: &str = "CONDUIT_FONT_DIR";

/// What [`load`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FontStatus {
    /// The directory the files came from, when one was found.
    pub dir: Option<PathBuf>,
    /// Files fontconfig accepted.
    pub added: usize,
    /// Material Symbols Rounded is usable (bundled or already installed on the system).
    pub symbols: bool,
    /// Plus Jakarta Sans is usable.
    pub text: bool,
    /// Google Sans Flex is usable.
    pub ui: bool,
    /// Google Sans Code is usable.
    pub code: bool,
    /// Inter is usable.
    pub inter: bool,
}

thread_local! {
    static STATUS: OnceCell<FontStatus> = const { OnceCell::new() };
}

#[link(name = "fontconfig")]
extern "C" {
    /// `FcBool FcConfigAppFontAddFile(FcConfig *config, const FcChar8 *file)`; a NULL config is
    /// the current one.
    fn FcConfigAppFontAddFile(config: *mut std::ffi::c_void, file: *const u8) -> i32;
}

#[link(name = "pangoft2-1.0")]
extern "C" {
    /// `void pango_fc_font_map_config_changed(PangoFcFontMap *fcfontmap)`.
    fn pango_fc_font_map_config_changed(fcfontmap: *mut std::ffi::c_void);
}

/// Tells an already-created fontconfig-backed font map to re-read its font set, so fonts
/// added after the first layout (the app builds widgets before `design::install`) show up.
fn refresh_font_map(map: &gtk::pango::FontMap) {
    use gtk::glib::translate::ToGlibPtr;
    let Some(fc) = gtk::glib::Type::from_name("PangoFcFontMap") else {
        return;
    };
    if !map.type_().is_a(fc) {
        return;
    }
    let ptr: *mut gtk::pango::ffi::PangoFontMap = map.to_glib_none().0;
    // SAFETY: `map` is a live PangoFcFontMap (checked with the GType above) borrowed for the
    // call; the function only resets the map's cached font set.
    unsafe { pango_fc_font_map_config_changed(ptr.cast()) }
}

/// Adds one font file to the process's fontconfig set.
fn add_app_font(path: &Path) -> bool {
    let Ok(c) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `c` is a valid NUL-terminated string that outlives the call; fontconfig copies
    // it. A NULL config selects the current configuration, initialising it if needed.
    unsafe { FcConfigAppFontAddFile(std::ptr::null_mut(), c.as_ptr().cast()) != 0 }
}

/// Candidate directories in lookup order. `env_dir` may hold several `:`-separated paths;
/// relative entries are ignored.
pub fn candidate_dirs(env_dir: Option<PathBuf>, include_repo: bool) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(d) = env_dir {
        for part in d.to_string_lossy().split(':') {
            let p = PathBuf::from(part.trim());
            if p.is_absolute() {
                v.push(p);
            }
        }
    }
    v.push(PathBuf::from("/usr/share/conduit/fonts"));
    v.push(PathBuf::from("/usr/local/share/conduit/fonts"));
    if include_repo {
        v.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("data/fonts"));
        v.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../macos/Conduit/Resources/Fonts"));
    }
    v
}

/// The first location of each bundled file.
fn find_files() -> Vec<PathBuf> {
    let env_dir = std::env::var_os(ENV_FONT_DIR).map(PathBuf::from);
    let mut dirs = candidate_dirs(env_dir, cfg!(debug_assertions));
    // A per-user install (`linux/scripts/install-user.sh`) puts them in `$XDG_DATA_HOME/conduit/fonts`.
    if let Ok(d) = conduit_platform::paths::data_dir() {
        dirs.push(d.join("fonts"));
    }
    FILES
        .iter()
        .filter_map(|f| dirs.iter().map(|d| d.join(f)).find(|p| p.is_file()))
        .collect()
}

/// Whether the default font map lists `family` (case-insensitive).
fn family_available(families: &[String], family: &str) -> bool {
    families.iter().any(|f| f.eq_ignore_ascii_case(family))
}

/// Loads the bundled fonts once and reports what is usable. Main thread, after GTK init.
pub fn load() -> FontStatus {
    STATUS.with(|s| s.get_or_init(load_uncached).clone())
}

/// The cached status ([`load`] runs on first use).
pub fn status() -> FontStatus {
    load()
}

fn load_uncached() -> FontStatus {
    let files = find_files();
    let dir = files.first().and_then(|p| p.parent().map(Path::to_path_buf));
    let mut added = 0;
    for p in &files {
        if add_app_font(p) {
            added += 1;
        }
    }
    let probe = gtk::Label::new(None);
    let map = probe.pango_context().font_map();
    let list = |m: &gtk::pango::FontMap| -> Vec<String> {
        m.list_families().iter().map(|f| f.name().to_string()).collect()
    };
    let mut families: Vec<String> = map.as_ref().map(list).unwrap_or_default();
    let all = |fams: &[String]| {
        [TEXT_FAMILY, SYMBOLS_FAMILY, UI_FAMILY, CODE_FAMILY, INTER_FAMILY]
            .iter()
            .all(|f| family_available(fams, f))
    };
    if added > 0 && !all(&families) {
        if let Some(m) = &map {
            refresh_font_map(m);
            families = list(m);
        }
    }
    let status = FontStatus {
        symbols: family_available(&families, SYMBOLS_FAMILY),
        text: family_available(&families, TEXT_FAMILY),
        ui: family_available(&families, UI_FAMILY),
        code: family_available(&families, CODE_FAMILY),
        inter: family_available(&families, INTER_FAMILY),
        dir,
        added,
    };
    log::info!(
        "design fonts: {} bundled file(s) added, inter {}, symbols {}, google sans flex {}, code {}, jakarta {}",
        status.added,
        status.inter,
        status.symbols,
        status.ui,
        status.code,
        status.text
    );
    let saved = UiFont::saved();
    CURRENT.with(|c| c.replace(saved));
    apply_current();
    // `design::install` loads the fonts before it creates its own provider; re-adding ours
    // once the main loop runs puts it after that provider, so the override wins.
    gtk::glib::idle_add_local_once(apply_current);
    status
}

// MARK: Interface font choice

/// The interface face the user picked.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum UiFont {
    /// Inter (bundled; the default).
    #[default]
    Inter,
    /// Google Sans Flex (bundled).
    GoogleSansFlex,
    /// Plus Jakarta Sans (bundled).
    PlusJakartaSans,
    /// Any installed family, by fontconfig family name.
    System(String),
}

impl UiFont {
    /// The bundled choices, in picker order.
    pub const BUNDLED: [UiFont; 3] = [UiFont::Inter, UiFont::GoogleSansFlex, UiFont::PlusJakartaSans];

    /// Parses a [`KEY_UI_FONT`] value. Unknown ids and unusable family names give Inter.
    pub fn from_id(id: &str) -> UiFont {
        let id = id.trim();
        match id {
            "inter" => UiFont::Inter,
            "google-sans-flex" => UiFont::GoogleSansFlex,
            "plus-jakarta-sans" => UiFont::PlusJakartaSans,
            _ => match id.strip_prefix("system:").map(str::trim) {
                Some(f) if valid_family(f) => UiFont::bundled_named(f).unwrap_or_else(|| UiFont::System(f.to_owned())),
                _ => UiFont::Inter,
            },
        }
    }

    /// A bundled face whose family name is `family` (so picking "Inter Variable" from the
    /// installed list is the same choice as the Inter card).
    fn bundled_named(family: &str) -> Option<UiFont> {
        UiFont::BUNDLED.into_iter().find(|f| f.family().eq_ignore_ascii_case(family))
    }

    /// A choice from an installed family name.
    pub fn from_family(family: &str) -> UiFont {
        UiFont::bundled_named(family).unwrap_or_else(|| {
            if valid_family(family) {
                UiFont::System(family.trim().to_owned())
            } else {
                UiFont::Inter
            }
        })
    }

    /// The stored [`KEY_UI_FONT`] value.
    pub fn id(&self) -> String {
        match self {
            UiFont::Inter => "inter".to_owned(),
            UiFont::GoogleSansFlex => "google-sans-flex".to_owned(),
            UiFont::PlusJakartaSans => "plus-jakarta-sans".to_owned(),
            UiFont::System(f) => format!("system:{f}"),
        }
    }

    /// The fontconfig family name.
    pub fn family(&self) -> &str {
        match self {
            UiFont::Inter => INTER_FAMILY,
            UiFont::GoogleSansFlex => UI_FAMILY,
            UiFont::PlusJakartaSans => TEXT_FAMILY,
            UiFont::System(f) => f,
        }
    }

    /// The name shown in Settings.
    pub fn display_name(&self) -> &str {
        match self {
            UiFont::Inter => "Inter",
            other => other.family(),
        }
    }

    /// The CSS `font-family` stack: the chosen face, then [`super::tokens::FONT_FALLBACK`].
    pub fn stack(&self) -> String {
        match self {
            UiFont::Inter => super::tokens::FONT_STACK.to_owned(),
            other => format!("\"{}\", {}", other.family(), super::tokens::FONT_FALLBACK),
        }
    }

    /// The choice in a settings map (`$CONDUIT_UI_FONT` wins).
    pub fn from_settings(s: &conduit_platform::settings::Settings) -> UiFont {
        if let Ok(v) = std::env::var(ENV_UI_FONT) {
            return UiFont::from_id(&v);
        }
        s.extra
            .get(KEY_UI_FONT)
            .and_then(|v| v.as_str())
            .map(UiFont::from_id)
            .unwrap_or_default()
    }

    /// The choice saved on disk (read once at startup, before `Ctx` exists here).
    fn saved() -> UiFont {
        if let Ok(v) = std::env::var(ENV_UI_FONT) {
            return UiFont::from_id(&v);
        }
        UiFont::from_settings(&conduit_platform::settings::Settings::load())
    }
}

/// Whether `name` can be a family in the generated stylesheet: non-empty, at most 128 chars, no
/// control characters, quotes, backslashes or CSS punctuation that could end the declaration.
pub fn valid_family(name: &str) -> bool {
    let n = name.trim();
    !n.is_empty()
        && n.chars().count() <= 128
        && !n.chars().any(|c| c.is_control() || matches!(c, '"' | '\'' | '\\' | ';' | '{' | '}' | '<' | '>'))
}

/// Inter's tracking (em) at `size` px: slightly open at caption sizes, tight for display.
/// Inter's own optical-size axis (opsz 14-32) already tightens the Display cut, so this is
/// gentler than the Google Sans Flex tokens. Interpolated linearly between the points.
pub fn inter_tracking_em(size: f32) -> f32 {
    const POINTS: [(f32, f32); 8] = [
        (12.0, 0.004),
        (14.0, 0.0),
        (16.0, -0.006),
        (20.0, -0.012),
        (28.0, -0.018),
        (44.0, -0.024),
        (72.0, -0.032),
        (88.0, -0.038),
    ];
    let (first, last) = (POINTS[0], POINTS[POINTS.len() - 1]);
    if size <= first.0 {
        return first.1;
    }
    if size >= last.0 {
        return last.1;
    }
    for w in POINTS.windows(2) {
        let ((x0, y0), (x1, y1)) = (w[0], w[1]);
        if size <= x1 {
            return y0 + (y1 - y0) * (size - x0) / (x1 - x0);
        }
    }
    last.1
}

/// Rounds to 2 decimals and prints without trailing zeros.
fn num(v: f32) -> String {
    let s = format!("{:.2}", (v * 100.0).round() / 100.0);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".to_owned() } else { s.to_owned() }
}

/// The override stylesheet for `font`: the family on the Lens window, `.cg-font` and every
/// Sans type role; Inter also gets its own tracking and optical size per role. Pure.
pub fn stylesheet(font: &UiFont) -> String {
    use super::tokens::{lens_type, Face};
    use std::fmt::Write;
    let stack = font.stack();
    let mut css = String::with_capacity(2048);
    let _ = writeln!(css, "/* Conduit interface font: {} */", font.display_name().replace("*/", ""));
    let _ = writeln!(
        css,
        "window.cg-glass-window, window.cg-glass-window.background, .cg-font {{ font-family: {stack}; }}"
    );
    for role in lens_type::ALL.iter().filter(|r| r.face == Face::Sans) {
        let mut decl = format!("font-family: {stack};");
        if *font == UiFont::Inter {
            let opsz = role.size.clamp(14.0, 32.0);
            let _ = write!(
                decl,
                " letter-spacing: {}px; font-variation-settings: \"opsz\" {};",
                num(inter_tracking_em(role.size) * role.size),
                num(opsz)
            );
        }
        let _ = writeln!(css, ".{} {{ {decl} }}", role.class);
    }
    if *font == UiFont::Inter {
        // The hero phone's lock-screen clock (88 px, design/css.rs).
        let _ = writeln!(
            css,
            ".cg-phone-clock {{ letter-spacing: {}px; font-variation-settings: \"opsz\" 32; }}",
            num(inter_tracking_em(88.0) * 88.0)
        );
    }
    css
}

thread_local! {
    static CURRENT: std::cell::RefCell<UiFont> = const { std::cell::RefCell::new(UiFont::Inter) };
    static PROVIDER: OnceCell<gtk::CssProvider> = const { OnceCell::new() };
}

/// The interface face in use.
pub fn ui_font() -> UiFont {
    CURRENT.with(|c| c.borrow().clone())
}

/// The CSS stack of the interface face in use (for page stylesheets that set `font-family`).
pub fn ui_stack() -> String {
    ui_font().stack()
}

/// Switches the interface face for this process and restyles every window now. Persisting the
/// choice is the caller's job (`Settings.extra[KEY_UI_FONT]`). Main thread.
pub fn set_ui_font(font: UiFont) {
    CURRENT.with(|c| c.replace(font));
    apply_current();
}

/// Loads the override stylesheet and (re-)adds its provider at the design store's priority,
/// after the store's own provider.
fn apply_current() {
    let Some(display) = gtk::gdk::Display::default() else { return };
    let css = stylesheet(&ui_font());
    PROVIDER.with(|p| {
        let provider = p.get_or_init(gtk::CssProvider::new);
        provider.load_from_string(&css);
        gtk::style_context_remove_provider_for_display(&display, provider);
        gtk::style_context_add_provider_for_display(&display, provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 2);
    });
}

/// Font families fontconfig lists for this process (bundled faces included), sorted
/// case-insensitively, without duplicates, icon fonts or names [`valid_family`] rejects.
pub fn installed_families() -> Vec<String> {
    let probe = gtk::Label::new(None);
    let Some(map) = probe.pango_context().font_map() else {
        return Vec::new();
    };
    let names: Vec<String> = map.list_families().iter().map(|f| f.name().to_string()).collect();
    clean_families(names)
}

/// Sorts, de-duplicates (case-insensitive) and filters family names. Pure.
pub fn clean_families(mut names: Vec<String>) -> Vec<String> {
    names.retain(|n| {
        let l = n.to_lowercase();
        valid_family(n) && !l.contains("symbols") && !l.contains("emoji") && !l.starts_with("material icons")
    });
    names.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b)));
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_order_prefers_env_then_system_then_repo() {
        let dirs = candidate_dirs(Some(PathBuf::from("/opt/x")), true);
        assert_eq!(dirs[0], PathBuf::from("/opt/x"));
        assert_eq!(dirs[1], PathBuf::from("/usr/share/conduit/fonts"));
        assert!(dirs.last().is_some_and(|d| d.ends_with("macos/Conduit/Resources/Fonts")));
        assert!(dirs.iter().any(|d| d.ends_with("data/fonts")));
        // Relative overrides are ignored; release builds skip the repo copy.
        let dirs = candidate_dirs(Some(PathBuf::from("rel")), false);
        assert_eq!(dirs.len(), 2);
        // Several override directories, in order.
        let dirs = candidate_dirs(Some(PathBuf::from("/a:rel:/b")), false);
        assert_eq!(dirs[..2], [PathBuf::from("/a"), PathBuf::from("/b")]);
    }

    #[test]
    fn repo_fonts_exist_and_are_real_fonts() {
        let dirs = candidate_dirs(None, true);
        for f in FILES {
            let p = dirs.iter().map(|d| d.join(f)).find(|p| p.is_file());
            let Some(p) = p else { panic!("{f} missing") };
            let head = std::fs::read(&p).unwrap_or_default();
            // TrueType (0x00010000) or OpenType CFF ("OTTO") signature.
            assert!(head.starts_with(&[0, 1, 0, 0]) || head.starts_with(b"OTTO"), "{f}");
        }
    }

    #[test]
    fn ui_font_ids_round_trip() {
        for f in UiFont::BUNDLED {
            assert_eq!(UiFont::from_id(&f.id()), f);
        }
        let sys = UiFont::from_id("system:Noto Sans");
        assert_eq!(sys, UiFont::System("Noto Sans".to_owned()));
        assert_eq!(sys.id(), "system:Noto Sans");
        assert_eq!(UiFont::default(), UiFont::Inter);
        // Unknown, empty and unsafe values fall back to Inter.
        for bad in ["", "sf-pro", "system:", "system:  ", "system:a\";}x{", "system:a\nb"] {
            assert_eq!(UiFont::from_id(bad), UiFont::Inter, "{bad:?}");
        }
        // Picking a bundled family from the installed list is the bundled choice.
        assert_eq!(UiFont::from_id("system:Inter Variable"), UiFont::Inter);
        assert_eq!(UiFont::from_family("google sans flex"), UiFont::GoogleSansFlex);
        assert_eq!(UiFont::from_family("Cantarell"), UiFont::System("Cantarell".to_owned()));
    }

    #[test]
    fn stacks_lead_with_the_choice_and_keep_inter_as_fallback() {
        assert_eq!(UiFont::Inter.stack(), crate::design::tokens::FONT_STACK);
        assert!(UiFont::Inter.stack().starts_with("\"Inter Variable\""));
        let g = UiFont::GoogleSansFlex.stack();
        assert!(g.starts_with("\"Google Sans Flex\", \"Inter Variable\""), "{g}");
        assert!(g.ends_with("sans-serif"));
        let s = UiFont::System("Noto Sans".to_owned()).stack();
        assert!(s.starts_with("\"Noto Sans\", "), "{s}");
    }

    #[test]
    fn stylesheet_covers_every_sans_role_and_tunes_inter() {
        use crate::design::tokens::{lens_type, Face};
        let css = stylesheet(&UiFont::Inter);
        for r in lens_type::ALL {
            let present = css.contains(&format!(".{} {{", r.class));
            assert_eq!(present, r.face == Face::Sans, "{}", r.class);
        }
        assert!(css.contains("window.cg-glass-window"));
        // The hero headline is tight; captions are not.
        assert!(css.contains(".cg-hero-title { font-family: \"Inter Variable\""));
        assert!(css.contains("letter-spacing: -1.13px; font-variation-settings: \"opsz\" 32;"), "{css}");
        assert!(css.contains(".cg-caption { font-family: \"Inter Variable\", \"Inter\", \"Google Sans Flex\", \"Plus Jakarta Sans\", \"Cantarell\", sans-serif; letter-spacing: 0.04px; font-variation-settings: \"opsz\" 14; }"), "{css}");
        // Other faces only change the family (the tokens are tuned for Google Sans Flex).
        let g = stylesheet(&UiFont::GoogleSansFlex);
        assert!(!g.contains("letter-spacing"));
        assert!(g.contains(".cg-display { font-family: \"Google Sans Flex\""));
        // Balanced braces: nothing in a family name can break out of a rule.
        let s = stylesheet(&UiFont::from_id("system:Odd */ Name"));
        assert_eq!(s.matches('{').count(), s.matches('}').count());
    }

    #[test]
    fn inter_tracking_is_monotonic_and_clamped() {
        assert!((inter_tracking_em(10.0) - 0.004).abs() < 1e-6);
        assert!((inter_tracking_em(200.0) + 0.038).abs() < 1e-6);
        assert!((inter_tracking_em(72.0) * 72.0 + 2.304).abs() < 1e-3);
        let mut prev = f32::MAX;
        for px in 10..100 {
            let t = inter_tracking_em(px as f32);
            assert!(t <= prev + 1e-6, "{px}");
            prev = t;
        }
    }

    #[test]
    fn family_list_is_sorted_unique_and_safe() {
        let raw = ["Noto Sans", "cantarell", "Cantarell", "Material Symbols Rounded", "Abc\"def", "Noto Color Emoji", "inter variable"]
            .map(str::to_owned)
            .to_vec();
        assert_eq!(clean_families(raw), ["Cantarell", "inter variable", "Noto Sans"].map(str::to_owned).to_vec());
    }

    #[test]
    fn inter_is_the_official_variable_release() {
        let dirs = candidate_dirs(None, true);
        let p = dirs.iter().map(|d| d.join("InterVariable.ttf")).find(|p| p.is_file());
        let Some(p) = p else { panic!("InterVariable.ttf missing") };
        let bytes = std::fs::read(&p).unwrap_or_default();
        // An fvar table (variable font) and the family name in the name table (UTF-16BE).
        assert!(bytes.windows(4).any(|w| w == b"fvar"));
        let utf16: Vec<u8> = "Inter Variable".encode_utf16().flat_map(u16::to_be_bytes).collect();
        assert!(bytes.windows(utf16.len()).any(|w| w == utf16.as_slice()));
        let ofl = p.with_file_name("OFL-Inter.txt");
        let licence = std::fs::read_to_string(ofl).unwrap_or_default();
        assert!(licence.contains("SIL Open Font License, Version 1.1"));
    }

    #[test]
    fn family_match_is_case_insensitive() {
        let fams = vec!["Cantarell".to_owned(), "material symbols rounded".to_owned()];
        assert!(family_available(&fams, SYMBOLS_FAMILY));
        assert!(!family_available(&fams, TEXT_FAMILY));
    }
}

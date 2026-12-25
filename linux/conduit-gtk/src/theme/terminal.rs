//! Terminal color themes: the 819 Ghostty themes bundled with the Mac app
//! (`macos/Conduit/Resources/Themes/terminal-themes.json`), an optional packaged copy under
//! `$XDG_DATA_DIRS/conduit/themes/`, and user theme files (read by [`super::theme_file`]) from
//! `~/.config/conduit/themes`, `~/.config/ghostty/themes` and `~/.cache/wal/colors.json`. Port of `Helpers/TerminalTheme.swift` and `ThemeLibrary.swift`.
//!
//! The JSON reader is a small self-contained parser so this module needs no new dependency.

use super::color::Rgb;
use super::library::{self, Found, Places};
use super::theme_file;
use std::path::{Path, PathBuf};

/// The catalog shipped inside the binary (185 KiB).
pub const BUNDLED_JSON: &[u8] =
    include_bytes!("../../../../macos/Conduit/Resources/Themes/terminal-themes.json");
/// Attribution for the bundled themes (shown in the Theme Studio).
pub const ATTRIBUTION: &str = "Themes bundled from Ghostty (iTerm2-Color-Schemes, MIT).";
const MAX_CATALOG_FILE: u64 = 8 * 1024 * 1024;
const MAX_USER_FILES: usize = 400;

/// Background, foreground and the 16 ANSI colors.
#[derive(Debug, Clone, PartialEq)]
pub struct TerminalTheme {
    pub name: String,
    pub background: Rgb,
    pub foreground: Rgb,
    /// Exactly 16 colors: 0–7 normal, 8–15 bright.
    pub ansi: Vec<Rgb>,
}

impl TerminalTheme {
    /// Pads or trims `ansi` to 16 colors (xterm-ish defaults for missing normal colors, the
    /// normal twin for missing bright colors).
    pub fn new(name: String, background: Rgb, foreground: Rgb, ansi: Vec<Rgb>) -> TerminalTheme {
        let partial: Vec<Option<Rgb>> = ansi.into_iter().take(16).map(Some).collect();
        TerminalTheme {
            name,
            background,
            foreground,
            ansi: filled_ansi(&partial, background, foreground),
        }
    }

    pub fn is_dark(&self) -> bool {
        self.background.is_dark()
    }
}

pub(super) fn filled_ansi(partial: &[Option<Rgb>], background: Rgb, foreground: Rgb) -> Vec<Rgb> {
    const DEFAULTS: [u32; 8] = [
        0x000000, 0xCD3131, 0x0DBC79, 0xE5E510, 0x2472C8, 0xBC3FBC, 0x11A8CD, 0xE5E5E5,
    ];
    let mut out: Vec<Rgb> = Vec::with_capacity(16);
    for i in 0..16 {
        let c = match partial.get(i).copied().flatten() {
            Some(c) => c,
            None if i >= 8 => out[i - 8],
            None if i == 0 => background.mix(Rgb::BLACK, 0.2),
            None if i == 7 => foreground,
            None => Rgb::from_u32(DEFAULTS[i]),
        };
        out.push(c);
    }
    out
}

/// Light/dark filter for [`Catalog::search`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeFilter {
    All,
    Dark,
    Light,
}

/// Every theme the app knows: the bundled ones (sorted as shipped) and the user's files.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Catalog {
    pub entries: Vec<TerminalTheme>,
    pub user: Found,
}

impl Catalog {
    /// Parses the bundled JSON only (no I/O).
    pub fn bundled() -> Catalog {
        Catalog {
            entries: parse_catalog_json(BUNDLED_JSON),
            user: Found::default(),
        }
    }

    /// Blocking: the packaged catalog if present (else the bundled one) plus user theme files.
    /// Call off the main thread.
    pub fn load() -> Catalog {
        let mut bundled = packaged_catalog_paths()
            .iter()
            .find_map(|p| {
                read_capped(p, MAX_CATALOG_FILE)
                    .map(|b| parse_catalog_json(&b))
                    .filter(|t| !t.is_empty())
            })
            .unwrap_or_else(|| parse_catalog_json(BUNDLED_JSON));
        bundled.dedup_by(|a, b| a.name == b.name);
        Catalog { entries: bundled, user: library::scan(&user_places()) }
    }

    pub fn bundled_count(&self) -> usize {
        self.entries.len()
    }

    pub fn user_count(&self) -> usize {
        self.user.themes.len()
    }

    pub fn find_bundled(&self, name: &str) -> Option<&TerminalTheme> {
        self.entries
            .iter()
            .find(|t| t.name == name)
    }

    pub fn find_user(&self, path: &Path) -> Option<&TerminalTheme> {
        let file = self.user.themes.iter().find(|t| t.path == path)?;
        file.theme.as_ref().ok().map(|(t, _)| t)
    }

    /// Case-insensitive search: every whitespace-separated word must appear in the name.
    pub fn search(&self, query: &str, filter: ModeFilter) -> Vec<&TerminalTheme> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        self.entries
            .iter()
            .filter(|e| match filter {
                ModeFilter::All => true,
                ModeFilter::Dark => e.is_dark(),
                ModeFilter::Light => !e.is_dark(),
            })
            .filter(|e| {
                let name = e.name.to_lowercase();
                words.iter().all(|w| name.contains(w.as_str()))
            })
            .collect()
    }
}

fn read_capped(path: &Path, cap: u64) -> Option<Vec<u8>> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > cap || meta.len() == 0 {
        return None;
    }
    std::fs::read(path).ok()
}

/// Blocking: copies the theme file `source` into `folder`, under a name that is free there, if this app can
/// read it. A file that is there already stays the only one.
pub fn import_theme(source: &Path, folder: &Path) -> Result<PathBuf, String> {
    let bytes = library::read(source).map_err(|e| e.to_string())?;
    let name = |p: Option<&std::ffi::OsStr>| p.and_then(|n| n.to_str()).unwrap_or_default().trim_start_matches('.').to_owned();
    let stem = Some(name(source.file_stem())).filter(|s| !s.is_empty()).unwrap_or_else(|| "Theme".to_owned());
    theme_file::parse(&bytes, &stem).map_err(|e| e.to_string())?;
    let failed = "The themes folder can't be written.".to_owned();
    std::fs::create_dir_all(folder).map_err(|_| failed.clone())?;
    let end = source.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    for n in 1..=MAX_USER_FILES {
        let to = folder.join(if n == 1 { format!("{stem}{end}") } else { format!("{stem} {n}{end}") });
        match std::fs::File::create_new(&to) {
            Ok(mut f) => return std::io::Write::write_all(&mut f, &bytes).map(|()| to).map_err(|_| failed),
            Err(_) if std::fs::read(&to).is_ok_and(|old| old == bytes) => return Ok(to),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err(failed),
        }
    }
    Err(failed)
}

/// `$XDG_DATA_HOME/conduit/themes/terminal-themes.json`, then each `$XDG_DATA_DIRS` entry.
fn packaged_catalog_paths() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(home) = data_home() {
        dirs.push(home);
    }
    let sys = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let sys = sys.unwrap_or_else(|| "/usr/local/share:/usr/share".to_owned());
    dirs.extend(
        sys.split(':')
            .filter(|s| s.starts_with('/'))
            .map(PathBuf::from),
    );
    dirs.into_iter()
        .map(|d| d.join("conduit/themes/terminal-themes.json"))
        .collect()
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

fn data_home() -> Option<PathBuf> {
    match std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        Some(v) => Some(PathBuf::from(v)),
        None => home().map(|h| h.join(".local/share")),
    }
}

fn config_home() -> Option<PathBuf> {
    match std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        Some(v) => Some(PathBuf::from(v)),
        None => home().map(|h| h.join(".config")),
    }
}

/// `~/.config/conduit/themes`, the folder users drop theme files into.
pub fn user_themes_folder() -> Option<PathBuf> {
    config_home().map(|c| c.join("conduit/themes"))
}

/// Ghostty's own themes are read too, so a riced Ghostty setup carries over.
pub fn ghostty_themes_folder() -> Option<PathBuf> {
    config_home().map(|c| c.join("ghostty/themes"))
}

fn user_places() -> Places {
    let folders = [(user_themes_folder(), "Conduit themes folder"), (ghostty_themes_folder(), "Ghostty themes")];
    let folders = folders.into_iter().filter_map(|(f, source)| Some((f?, source))).collect();
    let wal = std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join(".cache")))
        .map(|c| c.join("wal/colors.json"));
    Places { folders, wal }
}

/// Parses the bundled catalog format: `{"themes":[{"n","p":[16 hex],"bg","fg",...}]}`.
/// Malformed entries are skipped; a malformed document yields an empty list.
pub fn parse_catalog_json(bytes: &[u8]) -> Vec<TerminalTheme> {
    let Some(doc) = std::str::from_utf8(bytes).ok().and_then(json::parse) else {
        return Vec::new();
    };
    let Some(list) = doc.get("themes").and_then(json::Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|e| {
            let name = e.get("n")?.as_str()?.trim();
            if name.is_empty() {
                return None;
            }
            let bg = Rgb::parse(e.get("bg")?.as_str()?)?;
            let fg = Rgb::parse(e.get("fg")?.as_str()?)?;
            let ansi: Vec<Rgb> = e
                .get("p")
                .and_then(json::Value::as_array)
                .map(|p| {
                    p.iter()
                        .filter_map(|v| v.as_str().and_then(Rgb::parse))
                        .collect()
                })
                .unwrap_or_default();
            Some(TerminalTheme::new(
                name.chars().take(128).collect(),
                bg,
                fg,
                ansi,
            ))
        })
        .collect()
}

/// Minimal JSON reader (RFC 8259 values, depth-limited). Objects keep key order.
pub mod json {
    #[derive(Debug, Clone, PartialEq)]
    pub enum Value {
        Null,
        Bool(bool),
        Num(f64),
        Str(String),
        Arr(Vec<Value>),
        Obj(Vec<(String, Value)>),
    }

    impl Value {
        pub fn get(&self, key: &str) -> Option<&Value> {
            match self {
                Value::Obj(kv) => kv.iter().find(|(k, _)| k == key).map(|(_, v)| v),
                _ => None,
            }
        }
        pub fn as_str(&self) -> Option<&str> {
            match self {
                Value::Str(s) => Some(s),
                _ => None,
            }
        }
        pub fn as_array(&self) -> Option<&[Value]> {
            match self {
                Value::Arr(a) => Some(a),
                _ => None,
            }
        }
    }

    const MAX_DEPTH: usize = 64;

    /// `None` for anything that is not exactly one JSON value (plus whitespace).
    pub fn parse(text: &str) -> Option<Value> {
        let mut p = Parser {
            s: text.as_bytes(),
            i: 0,
        };
        let v = p.value(0)?;
        p.ws();
        (p.i == p.s.len()).then_some(v)
    }

    struct Parser<'a> {
        s: &'a [u8],
        i: usize,
    }

    impl Parser<'_> {
        fn ws(&mut self) {
            while matches!(self.s.get(self.i), Some(b' ' | b'\t' | b'\n' | b'\r')) {
                self.i += 1;
            }
        }

        fn eat(&mut self, b: u8) -> bool {
            self.ws();
            if self.s.get(self.i) == Some(&b) {
                self.i += 1;
                true
            } else {
                false
            }
        }

        fn lit(&mut self, word: &str, v: Value) -> Option<Value> {
            if self.s.get(self.i..self.i + word.len()) == Some(word.as_bytes()) {
                self.i += word.len();
                Some(v)
            } else {
                None
            }
        }

        fn value(&mut self, depth: usize) -> Option<Value> {
            if depth > MAX_DEPTH {
                return None;
            }
            self.ws();
            match *self.s.get(self.i)? {
                b'{' => {
                    self.i += 1;
                    let mut kv = Vec::new();
                    if self.eat(b'}') {
                        return Some(Value::Obj(kv));
                    }
                    loop {
                        self.ws();
                        let k = self.string()?;
                        if !self.eat(b':') {
                            return None;
                        }
                        kv.push((k, self.value(depth + 1)?));
                        if self.eat(b',') {
                            continue;
                        }
                        return self.eat(b'}').then_some(Value::Obj(kv));
                    }
                }
                b'[' => {
                    self.i += 1;
                    let mut a = Vec::new();
                    if self.eat(b']') {
                        return Some(Value::Arr(a));
                    }
                    loop {
                        a.push(self.value(depth + 1)?);
                        if self.eat(b',') {
                            continue;
                        }
                        return self.eat(b']').then_some(Value::Arr(a));
                    }
                }
                b'"' => self.string().map(Value::Str),
                b't' => self.lit("true", Value::Bool(true)),
                b'f' => self.lit("false", Value::Bool(false)),
                b'n' => self.lit("null", Value::Null),
                _ => self.number(),
            }
        }

        fn number(&mut self) -> Option<Value> {
            let start = self.i;
            while matches!(
                self.s.get(self.i),
                Some(b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
            ) {
                self.i += 1;
            }
            let t = std::str::from_utf8(self.s.get(start..self.i)?).ok()?;
            if t.is_empty() {
                return None;
            }
            t.parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .map(Value::Num)
        }

        fn hex4(&mut self) -> Option<u32> {
            let h = std::str::from_utf8(self.s.get(self.i..self.i + 4)?).ok()?;
            self.i += 4;
            u32::from_str_radix(h, 16).ok()
        }

        fn string(&mut self) -> Option<String> {
            if self.s.get(self.i) != Some(&b'"') {
                return None;
            }
            self.i += 1;
            let mut out: Vec<u8> = Vec::new();
            loop {
                let b = *self.s.get(self.i)?;
                self.i += 1;
                match b {
                    b'"' => return String::from_utf8(out).ok(),
                    b'\\' => {
                        let e = *self.s.get(self.i)?;
                        self.i += 1;
                        let ch = match e {
                            b'"' => '"',
                            b'\\' => '\\',
                            b'/' => '/',
                            b'b' => '\u{8}',
                            b'f' => '\u{c}',
                            b'n' => '\n',
                            b'r' => '\r',
                            b't' => '\t',
                            b'u' => {
                                let hi = self.hex4()?;
                                let cp = if (0xD800..0xDC00).contains(&hi) {
                                    if self.s.get(self.i..self.i + 2) != Some(&b"\\u"[..]) {
                                        return None;
                                    }
                                    self.i += 2;
                                    let lo = self.hex4()?;
                                    if !(0xDC00..0xE000).contains(&lo) {
                                        return None;
                                    }
                                    0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
                                } else {
                                    hi
                                };
                                char::from_u32(cp)?
                            }
                            _ => return None,
                        };
                        let mut buf = [0u8; 4];
                        out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                    }
                    0x00..=0x1F => return None,
                    _ => out.push(b),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_catalog_parses_completely() {
        let c = Catalog::bundled();
        assert!(c.entries.len() >= 800, "only {} themes", c.entries.len());
        assert!(c.entries.iter().all(|t| t.ansi.len() == 16));
        assert!(c.find_bundled("0x96f").is_some());
        let dark = c.search("", ModeFilter::Dark).len();
        let light = c.search("", ModeFilter::Light).len();
        assert_eq!(dark + light, c.entries.len());
        assert!(dark > 0 && light > 0);
    }

    #[test]
    fn an_imported_theme_is_checked_and_never_replaces_another() {
        let dir = std::env::temp_dir().join(format!("conduit-import-{}", std::process::id()));
        let (from, to) = (dir.join("from"), dir.join("themes"));
        std::fs::create_dir_all(&from).unwrap();
        let file = from.join("Mine.conf");
        std::fs::write(&file, "background = #101010\nforeground = #eeeeee\n").unwrap();
        assert_eq!(import_theme(&file, &to), Ok(to.join("Mine.conf")));
        assert_eq!(import_theme(&file, &to), Ok(to.join("Mine.conf")), "the same file is there once");
        std::fs::write(&file, "background = #202020\nforeground = #eeeeee\n").unwrap();
        assert_eq!(import_theme(&file, &to), Ok(to.join("Mine 2.conf")));
        std::fs::write(&file, "not a theme").unwrap();
        assert_eq!(import_theme(&file, &to), Err("No usable colors found (expected background and foreground).".to_owned()));
        assert!(import_theme(&from.join("none"), &to).is_err());
        assert_eq!(std::fs::read_dir(&to).unwrap().count(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn search_matches_all_words_case_insensitively() {
        let c = Catalog::bundled();
        let hits = c.search("3024 NIGHT", ModeFilter::All);
        assert!(hits.iter().any(|t| t.name == "3024 Night"));
        assert!(hits
            .iter()
            .all(|t| t.name.to_lowercase().contains("night")));
        assert!(c
            .search("3024", ModeFilter::Light)
            .iter()
            .all(|t| !t.is_dark()));
        assert!(c.search("zzzz-no-such-theme", ModeFilter::All).is_empty());
    }

    #[test]
    fn json_reader_handles_escapes_and_rejects_garbage() {
        let v = json::parse(r#"{"a":[1,-2.5e1,true,null,"x\u00e9\ud83d\ude00\n"],"b":{}}"#)
            .expect("valid");
        let a = v.get("a").and_then(json::Value::as_array).expect("array");
        assert_eq!(a[1], json::Value::Num(-25.0));
        assert_eq!(a[4].as_str(), Some("x\u{e9}\u{1F600}\n"));
        for bad in ["", "{", "[1,]", "{\"a\" 1}", "\"\\ud800\"", "[1] 2", "nul"] {
            assert!(json::parse(bad).is_none(), "accepted {bad:?}");
        }
        let deep = "[".repeat(200) + &"]".repeat(200);
        assert!(json::parse(&deep).is_none());
        assert!(parse_catalog_json(b"not json").is_empty());
    }
}

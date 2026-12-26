//! Reads one theme file: Ghostty, kitty, Alacritty (TOML and YAML), pywal `colors.json`, base16 and
//! base24 YAML, Xresources, iTerm2 `.itermcolors` and Windows Terminal JSON. Port of
//! `TerminalThemeParser` in `Helpers/TerminalTheme.swift`: the same rules and the same words.

use super::color::Rgb;
use super::terminal::{filled_ansi, json, TerminalTheme};
use std::collections::HashMap;
use std::fmt;

/// Theme files are tiny; anything bigger is rejected before parsing.
pub const MAX_BYTES: u64 = 512 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Ghostty,
    Kitty,
    Alacritty,
    Pywal,
    Base16,
    Xresources,
    ITerm2,
    WindowsTerminal,
    KeyValue,
}

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Format::Ghostty => "Ghostty",
            Format::Kitty => "kitty",
            Format::Alacritty => "Alacritty",
            Format::Pywal => "pywal",
            Format::Base16 => "base16",
            Format::Xresources => "Xresources",
            Format::ITerm2 => "iTerm2",
            Format::WindowsTerminal => "Windows Terminal",
            Format::KeyValue => "Key/value",
        }
    }
}

/// Why a file is not a theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    Empty,
    TooLarge,
    Unreadable,
    MissingColors(&'static str),
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Problem::Empty => f.write_str("The file is empty."),
            Problem::TooLarge => f.write_str("The file is too large to be a color theme."),
            Problem::Unreadable => f.write_str("Couldn't read this file"),
            Problem::MissingColors(what) => write!(f, "No usable colors found ({what})."),
        }
    }
}

type Parsed = Result<(TerminalTheme, Format), Problem>;

/// `fallback` is the theme's name when the file has none.
pub fn parse(bytes: &[u8], fallback: &str) -> Parsed {
    if bytes.len() as u64 > MAX_BYTES {
        return Err(Problem::TooLarge);
    }
    let text = String::from_utf8_lossy(bytes);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(Problem::Empty);
    }
    if ["<?xml", "<plist", "<!DOCTYPE plist"].iter().any(|p| trimmed.starts_with(p)) {
        return iterm(trimmed, fallback);
    }
    match trimmed.starts_with('{').then(|| json::parse(trimmed)).flatten() {
        Some(doc) => from_json(&doc, fallback),
        None => lines(&text, fallback),
    }
}

/// The name of a theme, as long as it may be.
fn named(s: &str) -> String {
    s.chars().take(128).collect()
}

// MARK: JSON (pywal, Windows Terminal)

fn from_json(doc: &json::Value, fallback: &str) -> Parsed {
    let color = |v: Option<&json::Value>| v.and_then(json::Value::as_str).and_then(Rgb::parse);
    if let Some(colors @ json::Value::Obj(_)) = doc.get("colors") {
        // {"special": {"background", "foreground", "cursor"}, "colors": {"color0" …}}
        let special = |k: &str| color(doc.get("special").and_then(|s| s.get(k)));
        let ansi: Vec<Rgb> = (0..16).filter_map(|i| color(colors.get(&format!("color{i}")))).collect();
        let bg = special("background").or_else(|| ansi.first().copied());
        let fg = special("foreground").or_else(|| ansi.get(7).copied());
        let (Some(bg), Some(fg)) = (bg, fg) else {
            return Err(Problem::MissingColors("pywal JSON without background/foreground"));
        };
        return Ok((TerminalTheme::new(fallback.to_owned(), bg, fg, ansi), Format::Pywal));
    }
    // One scheme, or the first of {"schemes": […]}.
    let scheme = doc.get("schemes").and_then(json::Value::as_array).and_then(<[_]>::first).unwrap_or(doc);
    let (Some(bg), Some(fg)) = (color(scheme.get("background")), color(scheme.get("foreground"))) else {
        return Err(Problem::MissingColors("JSON without background/foreground"));
    };
    let eight = |names: [&str; 8]| names.iter().filter_map(|n| color(scheme.get(n))).collect::<Vec<_>>();
    let mut ansi = eight(["black", "red", "green", "yellow", "blue", "purple", "cyan", "white"]);
    let bright = eight([
        "brightBlack",
        "brightRed",
        "brightGreen",
        "brightYellow",
        "brightBlue",
        "brightPurple",
        "brightCyan",
        "brightWhite",
    ]);
    if ansi.len() < 8 {
        ansi.clear();
    } else if bright.len() == 8 {
        ansi.extend(bright);
    }
    let name = scheme.get("name").and_then(json::Value::as_str).filter(|n| !n.is_empty()).unwrap_or(fallback);
    Ok((TerminalTheme::new(named(name), bg, fg, ansi), Format::WindowsTerminal))
}

// MARK: iTerm2 .itermcolors (XML property list)

fn iterm(text: &str, fallback: &str) -> Parsed {
    let Some(plist) = plist::parse(text) else {
        return Err(Problem::MissingColors("unreadable property list"));
    };
    let color = |key: &str| {
        let c = plist.get(key)?;
        let part = |k: &str| c.get(k).and_then(plist::Value::number);
        Some(Rgb::new(part("Red Component")?, part("Green Component")?, part("Blue Component")?))
    };
    let (Some(bg), Some(fg)) = (color("Background Color"), color("Foreground Color")) else {
        return Err(Problem::MissingColors("iTerm2 colors without background/foreground"));
    };
    let mut ansi: Vec<Rgb> = (0..16).filter_map(|i| color(&format!("Ansi {i} Color"))).collect();
    if ansi.len() < 16 {
        ansi.clear();
    }
    Ok((TerminalTheme::new(fallback.to_owned(), bg, fg, ansi), Format::ITerm2))
}

/// As much of XML property lists as a colour file needs: dictionaries and numbers.
mod plist {
    const MAX_DEPTH: usize = 16;

    pub enum Value {
        Dict(Vec<(String, Value)>),
        Number(f64),
        Other,
    }

    impl Value {
        pub fn get(&self, key: &str) -> Option<&Value> {
            match self {
                Value::Dict(kv) => kv.iter().find(|(k, _)| k == key).map(|(_, v)| v),
                _ => None,
            }
        }

        pub fn number(&self) -> Option<f64> {
            match self {
                Value::Number(n) => Some(*n),
                _ => None,
            }
        }
    }

    /// The value in `<plist>`; `None` when the file is cut off or is not a property list.
    pub fn parse(text: &str) -> Option<Value> {
        let mut r = Reader { rest: text };
        let mut tag = r.tag()?;
        if name(tag) == "plist" {
            tag = r.tag()?;
        }
        r.value(tag, 0)
    }

    struct Reader<'a> {
        rest: &'a str,
    }

    /// `integer` of `integer`, `integer/` and `plist version="1.0"`.
    fn name(tag: &str) -> &str {
        tag.split(|c: char| c == '/' || c.is_whitespace()).next().unwrap_or("")
    }

    impl<'a> Reader<'a> {
        /// The next tag, without its brackets. Text, comments and declarations before it are skipped.
        fn tag(&mut self) -> Option<&'a str> {
            loop {
                let from = &self.rest[self.rest.find('<')? + 1..];
                if let Some(comment) = from.strip_prefix("!--") {
                    self.rest = &comment[comment.find("-->")? + 3..];
                    continue;
                }
                let end = from.find('>')?;
                self.rest = &from[end + 1..];
                if !from.starts_with(['?', '!']) {
                    return Some(&from[..end]);
                }
            }
        }

        /// The text up to `</name>`.
        fn text(&mut self, name: &str) -> Option<&'a str> {
            let end = self.rest.find('<')?;
            let text = &self.rest[..end];
            (self.tag()?.strip_prefix('/')?.trim() == name).then_some(text.trim())
        }

        fn value(&mut self, tag: &str, depth: usize) -> Option<Value> {
            let (kind, empty) = (name(tag), tag.ends_with('/'));
            if depth > MAX_DEPTH || kind.is_empty() {
                return None;
            }
            match kind {
                _ if empty && kind == "dict" => Some(Value::Dict(Vec::new())),
                _ if empty => Some(Value::Other),
                "dict" => {
                    let mut kv = Vec::new();
                    loop {
                        let tag = self.tag()?;
                        if tag == "/dict" {
                            return Some(Value::Dict(kv));
                        }
                        if tag != "key" {
                            return None;
                        }
                        let key = self.text("key")?.to_owned();
                        let tag = self.tag()?;
                        kv.push((key, self.value(tag, depth + 1)?));
                    }
                }
                "array" => loop {
                    let tag = self.tag()?;
                    if tag == "/array" {
                        return Some(Value::Other);
                    }
                    self.value(tag, depth + 1)?;
                },
                "real" | "integer" => self.text(kind)?.parse().ok().map(Value::Number),
                _ => self.text(kind).map(|_| Value::Other),
            }
        }
    }
}

// MARK: Line formats (Ghostty, kitty, Alacritty, base16, Xresources)

const NAMES: [&str; 8] = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"];
/// The base16 colour of each ANSI one (base16-shell).
const BASE16: [usize; 16] = [0x0, 0x8, 0xB, 0xA, 0xD, 0xE, 0xC, 0x5, 0x3, 0x8, 0xB, 0xA, 0xD, 0xE, 0xC, 0x7];
/// The bright colours that base24 adds: ANSI, base24.
const BASE24: [(usize, usize); 6] = [(9, 0x12), (10, 0x14), (11, 0x13), (12, 0x16), (13, 0x17), (14, 0x15)];

const QUOTES: [char; 3] = ['"', '\'', ' '];

fn lines(text: &str, fallback: &str) -> Parsed {
    let (mut bg, mut fg, mut name) = (None, None, None);
    let mut ansi: [Option<Rgb>; 16] = [None; 16];
    let mut base: HashMap<usize, Rgb> = HashMap::new();
    let mut macros: HashMap<&str, &str> = HashMap::new();
    let mut toml = String::new();
    // The YAML keys above a line, and how far each is indented.
    let mut yaml: Vec<(usize, String)> = Vec::new();
    let mut format = None;

    for raw in text.split(['\n', '\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}']) {
        let indent = raw.chars().take_while(|c| matches!(c, ' ' | '\t')).count();
        let mut line = raw.trim();
        // Xresources macros, as pywal and base16-xresources write them.
        if line.starts_with("#define") {
            let mut words = line.split_whitespace().skip(1);
            if let (Some(k), Some(v)) = (words.next(), words.next()) {
                macros.insert(k, v);
            }
            continue;
        }
        if line.is_empty() || line.starts_with(['#', '!', ';']) || line.starts_with("//") {
            continue;
        }
        if let Some(section) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            toml = section.trim().to_lowercase();
            yaml.clear();
            format.get_or_insert(Format::Alacritty);
            continue;
        }
        line = line.strip_prefix("- ").unwrap_or(line);
        let Some((key, value, separator)) = split(line) else { continue };
        let mut key = key.trim_matches(QUOTES).to_lowercase();
        let mut value = without_comment(value).trim();
        if let Some(v) = macros.get(value) {
            value = v;
        }

        // YAML nesting: Alacritty's .yml, `palette:` of tinted-theming's base16.
        if separator == ':' {
            while yaml.last().is_some_and(|(i, _)| *i >= indent) {
                yaml.pop();
            }
            if value.is_empty() {
                yaml.push((indent, key));
                continue;
            }
        }

        // `*.color0`, `URxvt*background`, `XTerm.vt100.foreground`, and TOML's `colors.primary.background`:
        // what comes before the last part belongs to the section.
        let mut prefix = String::new();
        if let Some(cut) = key.rfind(['*', '.']).filter(|c| c + 1 < key.len()) {
            if key.contains('*') || separator == ':' {
                format.get_or_insert(Format::Xresources);
            }
            prefix = key[..cut].replace('*', ".").trim_matches('.').to_owned();
            key = key[cut + 1..].to_owned();
        }
        // Only its end counts.
        let section = if !prefix.is_empty() { &prefix } else { yaml.last().map_or(&toml, |(_, k)| k) };

        if matches!(key.as_str(), "name" | "scheme" | "scheme-name") {
            let v = value.trim_matches(['"', '\'']);
            if !v.is_empty() && Rgb::parse(v).is_none() {
                name = Some(named(v));
            }
            continue;
        }
        // Ghostty: `palette = N=#rrggbb`.
        if let Some((i, c)) = value.split_once('=').filter(|_| key == "palette") {
            if let (Some(slot), Some(c)) = (i.trim().parse().ok().and_then(|i: usize| ansi.get_mut(i)), Rgb::parse(c)) {
                *slot = Some(c);
                format.get_or_insert(Format::Ghostty);
            }
            continue;
        }
        let Some(color) = Rgb::parse(first_word(value)) else { continue };
        if let Some(i) = key.strip_prefix("base").filter(|n| n.len() == 2).and_then(|n| usize::from_str_radix(n, 16).ok()) {
            base.insert(i, color);
            format.get_or_insert(Format::Base16);
            continue;
        }
        if let Some(slot) = key.strip_prefix("color").and_then(|n| n.parse().ok()).and_then(|i: usize| ansi.get_mut(i)) {
            *slot = Some(color);
            format.get_or_insert(if separator == ' ' { Format::Kitty } else { Format::KeyValue });
            continue;
        }
        // Alacritty: `black` … `white` under `normal` and `bright`.
        if let Some(i) = NAMES.iter().position(|n| *n == key) {
            let bright = section.ends_with("bright");
            if bright || section.ends_with("normal") {
                ansi[if bright { 8 + i } else { i }] = Some(color);
                format.get_or_insert(Format::Alacritty);
            }
            continue;
        }
        // The colours of the cursor and of a selection are not the theme's.
        if !section.ends_with("selection") && !section.ends_with("cursor") {
            match key.as_str() {
                "background" => bg = Some(color),
                "foreground" => fg = Some(color),
                _ => {}
            }
        }
    }

    if !base.is_empty() {
        bg = bg.or_else(|| base.get(&0x0).copied());
        fg = fg.or_else(|| base.get(&0x5).copied());
        for (slot, b) in ansi.iter_mut().zip(BASE16) {
            *slot = slot.or_else(|| base.get(&b).copied());
        }
        for (i, b) in BASE24 {
            ansi[i] = base.get(&b).copied().or(ansi[i]);
        }
    }
    let (Some(background), Some(foreground)) = (bg.or(ansi[0]), fg.or(ansi[7])) else {
        return Err(Problem::MissingColors("expected background and foreground"));
    };
    let theme = TerminalTheme {
        name: name.unwrap_or_else(|| fallback.to_owned()),
        background,
        foreground,
        ansi: filled_ansi(&ansi, background, foreground),
    };
    Ok((theme, format.unwrap_or(Format::KeyValue)))
}

/// `key = value`, `key: value` or `key value`, and what is between them.
fn split(line: &str) -> Option<(&str, &str, char)> {
    let space = line.find([' ', '\t']);
    let at = line.find(['=', ':']).or(space)?;
    if let Some(space) = space.filter(|s| *s < at) {
        let rest = line[space..].trim();
        let after = rest.strip_prefix('=').map(|r| (r, '=')).or_else(|| rest.strip_prefix(':').map(|r| (r, ':')));
        let (value, separator) = after.unwrap_or((rest, ' '));
        return Some((&line[..space], value, separator));
    }
    let separator = line[at..].chars().next()?;
    Some((&line[..at], &line[at + 1..], if separator == '\t' { ' ' } else { separator }))
}

/// Drops ` # comment` after a value, and keeps `#rrggbb`.
fn without_comment(value: &str) -> &str {
    let v = value.trim();
    let quoted = ['"', '\''].into_iter().find_map(|q| v.strip_prefix(q).map(|body| (q, body)));
    match quoted {
        Some((q, body)) => body.find(q).map_or(v, |end| &body[..end]),
        None => v.find(" #").or_else(|| v.find("\t#")).map_or(v, |end| &v[..end]),
    }
}

fn first_word(value: &str) -> &str {
    let v = value.trim_matches(QUOTES);
    v.split([' ', '\t', ',']).find(|w| !w.is_empty()).unwrap_or(v)
}

/// The test cases of `ThemeEngineTests.swift`.
#[cfg(test)]
mod tests {
    use super::*;

    fn ok(text: &str) -> (TerminalTheme, Format) {
        parse(text.as_bytes(), "Test").expect("a theme")
    }

    fn why(text: &str) -> Problem {
        parse(text.as_bytes(), "Test").expect_err("no theme")
    }

    fn sixteen(line: impl Fn(u32) -> String) -> String {
        (0..16).map(line).collect()
    }

    #[test]
    fn ghostty() {
        let text = "background = 1e1e2e\nforeground = #cdd6f4\ncursor-color = #f5e0dc\nselection-background = #585b70\n".to_owned()
            + &sixteen(|i| format!("palette = {i}=#{i:02x}0000\n"));
        let (t, f) = parse(text.as_bytes(), "Catppuccin Mocha").unwrap();
        assert_eq!((f, t.name.as_str()), (Format::Ghostty, "Catppuccin Mocha"));
        assert_eq!(t.background.to_u32(), 0x1E1E2E);
        assert_eq!(t.foreground.to_u32(), 0xCDD6F4);
        assert_eq!((t.ansi.len(), t.ansi[15].to_u32()), (16, 0x0F0000));
        assert!(t.is_dark());
    }

    #[test]
    fn kitty() {
        let text = "# vim:ft=kitty\nbackground #fbf1c7\nforeground   #3c3836\ncursor #3c3836  # comment\nselection_background #ebdbb2\n"
            .to_owned()
            + &sixteen(|i| format!("color{i} #{:02x}1010\n", i * 10));
        let (t, f) = ok(&text);
        assert_eq!(f, Format::Kitty);
        assert_eq!(t.background.to_u32(), 0xFBF1C7);
        assert_eq!(t.ansi[3].to_u32(), 0x1E1010);
        assert!(!t.is_dark());
    }

    #[test]
    fn alacritty_toml() {
        let (t, f) = ok(r##"
[colors.primary]
background = '#1d1f21' # dark
foreground = "#c5c8c6"

[colors.cursor]
cursor = "#ffffff"

[colors.selection]
background = "#373b41"

[colors.normal]
black = "#1d1f21"
red = "#cc6666"
green = "#b5bd68"
yellow = "#f0c674"
blue = "#81a2be"
magenta = "#b294bb"
cyan = "#8abeb7"
white = "#c5c8c6"

[colors.bright]
black = "#666666"
red = "#d54e53"
green = "#b9ca4a"
yellow = "#e7c547"
blue = "#7aa6da"
magenta = "#c397d8"
cyan = "#70c0b1"
white = "#eaeaea"
"##);
        assert_eq!(f, Format::Alacritty);
        assert_eq!(t.background.to_u32(), 0x1D1F21, "not the selection's");
        assert_eq!((t.ansi[4].to_u32(), t.ansi[12].to_u32()), (0x81A2BE, 0x7AA6DA));
    }

    #[test]
    fn alacritty_yaml_and_dotted_toml() {
        let (t, _) = ok("
colors:
  primary:
    background: '0x002b36'
    foreground: '0x839496'
  normal:
    black:   '0x073642'
    red:     '0xdc322f'
    green:   '0x859900'
    yellow:  '0xb58900'
    blue:    '0x268bd2'
    magenta: '0xd33682'
    cyan:    '0x2aa198'
    white:   '0xeee8d5'
");
        assert_eq!(t.background.to_u32(), 0x002B36);
        assert_eq!(t.ansi[1].to_u32(), 0xDC322F);
        assert_eq!(t.ansi[9].to_u32(), 0xDC322F, "bright repeats normal when absent");
        let (t, _) = ok("colors.primary.background = \"#101010\"\ncolors.primary.foreground = \"#efefef\"\n");
        assert_eq!((t.background.to_u32(), t.foreground.to_u32()), (0x101010, 0xEFEFEF));
    }

    #[test]
    fn pywal() {
        let colors: Vec<String> = (0..16).map(|i| format!("\"color{i}\":\"#{i:02x}{:02x}{:02x}\"", i * 2, i * 3)).collect();
        let text = format!(
            r##"{{"wallpaper":"/home/me/wall.png","special":{{"background":"#0b0d10","foreground":"#c4c6c8","cursor":"#c4c6c8"}},"colors":{{{}}}}}"##,
            colors.join(",")
        );
        let (t, f) = ok(&text);
        assert_eq!((f, t.name.as_str()), (Format::Pywal, "Test"));
        assert_eq!((t.background.to_u32(), t.ansi[5].to_u32()), (0x0B0D10, 0x050A0F));
        assert_eq!(why(r#"{"colors":{}}"#), Problem::MissingColors("pywal JSON without background/foreground"));
    }

    #[test]
    fn base16_and_base24() {
        let (t, f) = ok(r#"scheme: "Gruvbox dark, medium"
author: "Dawid Kurek"
base00: "282828"
base01: "3c3836"
base02: "504945"
base03: "665c54"
base04: "bdae93"
base05: "d5c4a1"
base06: "ebdbb2"
base07: "fbf1c7"
base08: "fb4934"
base09: "fe8019"
base0A: "fabd2f"
base0B: "b8bb26"
base0C: "8ec07c"
base0D: "83a598"
base0E: "d3869b"
base0F: "d65d0e"
"#);
        assert_eq!((f, t.name.as_str()), (Format::Base16, "Gruvbox dark, medium"));
        assert_eq!((t.background.to_u32(), t.foreground.to_u32()), (0x282828, 0xD5C4A1));
        assert_eq!([4, 1, 8].map(|i: usize| t.ansi[i].to_u32()), [0x83A598, 0xFB4934, 0x665C54]);
        let nested = "system: \"base16\"\nname: \"Nested\"\npalette:\n  base00: \"#111111\"\n  base05: \"#eeeeee\"\n  base0D: \"#3366ff\"\n";
        let (t, _) = ok(nested);
        assert_eq!((t.name.as_str(), t.ansi[4].to_u32()), ("Nested", 0x3366FF));
        // base24 has bright colours of its own.
        let (t, _) = ok(&format!("{nested}  base16: \"#99aaff\"\n"));
        assert_eq!((t.ansi[4].to_u32(), t.ansi[12].to_u32()), (0x3366FF, 0x99AAFF));
    }

    #[test]
    fn xresources_with_defines() {
        let (t, f) = ok("! pywal
#define base00 #1a1b26
*.background: base00
*.foreground: #c0caf5
URxvt*cursorColor: #c0caf5
*color0:  #15161e
*.color1: rgb:f7/76/8e
*color2:  #9ece6a
*color3:  #e0af68
*color4:  #7aa2f7
*color5:  #bb9af7
*color6:  #7dcfff
*color7:  #a9b1d6
");
        assert_eq!(f, Format::Xresources);
        assert_eq!((t.background.to_u32(), t.ansi[1].to_u32()), (0x1A1B26, 0xF7768E));
    }

    #[test]
    fn windows_terminal() {
        let one = r##"{"name":"One Half Dark","background":"#282C34","foreground":"#DCDFE4","cursorColor":"#A3B3CC","black":"#282C34","red":"#E06C75","green":"#98C379","yellow":"#E5C07B","blue":"#61AFEF","purple":"#C678DD","cyan":"#56B6C2","white":"#DCDFE4"}"##;
        for text in [one.to_owned(), format!("{{\"schemes\":[{one}]}}")] {
            let (t, f) = ok(&text);
            assert_eq!((f, t.name.as_str(), t.ansi[5].to_u32()), (Format::WindowsTerminal, "One Half Dark", 0xC678DD));
        }
        assert_eq!(why("{\"name\":\"x\"}"), Problem::MissingColors("JSON without background/foreground"));
    }

    #[test]
    fn iterm2() {
        let color = |key: &str, r: f64, g: f64, b: f64| {
            format!(
                "<key>{key}</key>\n<dict><key>Alpha Component</key><integer>1</integer><key>Blue Component</key><real>{b}</real>\
                 <key>Color Space</key><string>sRGB</string><key>Green Component</key><real>{g}</real>\
                 <key>Red Component</key><real>{r}</real></dict>\n"
            )
        };
        let head = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<!-- <dict> --><dict>\n";
        let ansi = sixteen(|i| color(&format!("Ansi {i} Color"), f64::from(i) / 15.0, 0.0, 0.0));
        let all = format!("{head}{}{}{ansi}</dict>\n</plist>\n", color("Background Color", 0.0, 0.0, 0.0), color("Foreground Color", 1.0, 1.0, 1.0));
        let (t, f) = parse(all.as_bytes(), "Imported").unwrap();
        assert_eq!((f, t.name.as_str(), t.ansi[15].to_u32()), (Format::ITerm2, "Imported", 0xFF0000));
        assert_eq!(why(&all[..all.len() / 2]), Problem::MissingColors("unreadable property list"));
        assert_eq!(
            why(&format!("{head}{ansi}</dict></plist>")),
            Problem::MissingColors("iTerm2 colors without background/foreground")
        );
        let deep = format!("<plist>{}", "<array>".repeat(10_000));
        assert_eq!(why(&deep), Problem::MissingColors("unreadable property list"));
    }

    #[test]
    fn files_without_colours_say_why() {
        assert_eq!(why(""), Problem::Empty);
        assert_eq!(why(" \n\n"), Problem::Empty);
        assert_eq!(why("font-size = 13\nwindow-padding-x = 4\n").to_string(), "No usable colors found (expected background and foreground).");
        assert_eq!(parse(&vec![b'x'; MAX_BYTES as usize + 1], "big"), Err(Problem::TooLarge));
        // JSON that is cut off is read as lines, and has no colours there.
        assert_eq!(why("{\"background\""), Problem::MissingColors("expected background and foreground"));
        // Background and foreground are enough; the rest is filled in.
        assert_eq!(ok("background = #000000\nforeground = #ffffff\n").0.ansi.len(), 16);
    }

    #[test]
    fn every_bundled_theme_survives_a_round_trip() {
        for t in super::super::terminal::Catalog::bundled().entries {
            let palette: String = t.ansi.iter().enumerate().map(|(i, c)| format!("palette = {i}={}\n", c.hex())).collect();
            let text = format!("background = {}\nforeground = {}\n{palette}", t.background.hex(), t.foreground.hex());
            assert_eq!(parse(text.as_bytes(), &t.name), Ok((t, Format::Ghostty)));
        }
    }
}

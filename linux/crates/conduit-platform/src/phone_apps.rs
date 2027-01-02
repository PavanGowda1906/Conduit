//! Phone apps among the computer's own: a desktop entry for each, so the app menu, its search and the
//! dock show them like any other program. It starts `conduit --open-app=<package>`
//! (`PhoneAppBundle.swift` on the Mac).
//!
//! The app's name comes from the phone: a line break in it would add a line of its own to the entry,
//! an `Exec=` for example, so none gets through.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Entries carry the package under this key; one without it is not Conduit's and stays.
const OWN_KEY: &str = "X-Conduit-Package";
const PREFIX: &str = "io.conduit.Conduit.phone.";
const MAX_NAME_BYTES: usize = 120;
const MAX_ENTRY_BYTES: u64 = 16 * 1024;

/// Where the entries and their icons are.
#[derive(Clone, Debug)]
pub struct PhoneApps {
    entries: PathBuf,
    icons: PathBuf,
}

impl PhoneApps {
    pub fn of_user() -> io::Result<PhoneApps> {
        let own = crate::paths::data_dir()?;
        let base = own.parent().ok_or(io::ErrorKind::NotFound)?.to_path_buf();
        Ok(PhoneApps::in_dirs(base.join("applications"), own.join("phone-apps")))
    }

    fn in_dirs(entries: PathBuf, icons: PathBuf) -> PhoneApps {
        PhoneApps { entries, icons }
    }

    fn entry(&self, package: &str) -> PathBuf {
        self.entries.join(format!("{PREFIX}{package}.desktop"))
    }

    fn icon(&self, package: &str) -> PathBuf {
        self.icons.join(format!("{package}.png"))
    }

    /// Makes the entry, or makes it anew.
    pub fn write(&self, package: &str, label: &str, png: Option<&[u8]>, program: &str) -> io::Result<()> {
        if !conduit_protocol::apps_camera::is_valid_package(package) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let icon = self.icon(package);
        if let Some(png) = png {
            std::fs::create_dir_all(&self.icons)?;
            replace(&icon, png)?;
        }
        std::fs::create_dir_all(&self.entries)?;
        let icon = icon.is_file().then_some(icon);
        replace(&self.entry(package), entry_text(package, label, icon.as_deref(), program).as_bytes())
    }

    /// The apps Conduit made entries for, with their names.
    pub fn all(&self) -> BTreeMap<String, String> {
        let Ok(dir) = std::fs::read_dir(&self.entries) else { return BTreeMap::new() };
        dir.flatten()
            .filter_map(|f| {
                let name = f.file_name().into_string().ok()?;
                let package = name.strip_prefix(PREFIX)?.strip_suffix(".desktop")?;
                Some((package.to_owned(), self.label(package)?))
            })
            .collect()
    }

    /// The name in the entry of `package`; `None` when there is none of Conduit's.
    pub fn label(&self, package: &str) -> Option<String> {
        if !conduit_protocol::apps_camera::is_valid_package(package) {
            return None;
        }
        let path = self.entry(package);
        let kind = std::fs::symlink_metadata(&path).ok()?;
        if !kind.is_file() || kind.len() > MAX_ENTRY_BYTES {
            return None;
        }
        let text = std::fs::read_to_string(path).ok()?;
        let value = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('='));
        (value(OWN_KEY) == Some(package)).then(|| value("Name").unwrap_or(package).replace("\\\\", "\\"))
    }

    /// Only an entry Conduit made goes.
    pub fn remove(&self, package: &str) -> io::Result<()> {
        if self.label(package).is_none() {
            return Ok(());
        }
        std::fs::remove_file(self.entry(package))?;
        match std::fs::remove_file(self.icon(package)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

/// In one step, so the desktop never reads half a file.
fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".new");
    let new = path.with_file_name(name);
    std::fs::write(&new, bytes)?;
    std::fs::rename(&new, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&new);
    })
}

/// The app's name on one line, without control and direction characters.
fn clean_name(label: &str, package: &str) -> String {
    // U+200C and U+200D stay: Persian and Indian scripts spell with them.
    let joiner = |c: char| matches!(c, '\u{200C}' | '\u{200D}');
    let hidden = |c: char| c.is_control() || matches!(c, '\u{200B}' | '\u{200E}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}');
    let plain: String = label.chars().map(|c| if hidden(c) { ' ' } else { c }).collect();
    let mut out = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    while out.len() > MAX_NAME_BYTES {
        out.pop();
    }
    if out.chars().all(|c| joiner(c) || c.is_whitespace()) {
        return package.rsplit('.').next().unwrap_or(package).to_owned();
    }
    out
}

/// A string value: a backslash starts an escape there.
fn value(text: &str) -> String {
    text.replace('\\', "\\\\")
}

/// One word of an `Exec=` line. Quoted for the entry's own rules, which are not the shell's; `%` starts a field code.
fn exec_word(word: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '=' | '+' | ',' | ':' | '@');
    if !word.is_empty() && word.chars().all(plain) {
        return word.to_owned();
    }
    let mut out = String::from("\"");
    for c in word.chars() {
        match c {
            '"' | '`' | '$' | '\\' => out.extend(['\\', c]),
            '%' => out.push_str("%%"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

fn entry_text(package: &str, label: &str, icon: Option<&Path>, program: &str) -> String {
    let icon = icon.and_then(Path::to_str).filter(|p| !p.contains(char::is_control)).unwrap_or("io.conduit.Conduit");
    let exec = format!("{} {}", exec_word(program), exec_word(&format!("--open-app={package}")));
    format!(
        "[Desktop Entry]\nType=Application\nName={}\nComment=An app of your phone, opened by Conduit\nExec={}\nIcon={}\nTerminal=false\n\
         StartupNotify=false\nCategories=Utility;\nKeywords=phone;android;\n{OWN_KEY}={package}\n",
        value(&clean_name(label, package)),
        value(&exec),
        value(icon),
    )
}

/// How an entry starts this Conduit: by name when that finds it (it goes on working after an update), else by its place.
/// An AppImage runs from a folder that is gone afterwards, so its own file is named.
pub fn program() -> Option<String> {
    let image = std::env::var_os("APPIMAGE").map(PathBuf::from);
    let me = std::env::current_exe().ok()?;
    program_for(image, &me, std::env::var_os("PATH").as_deref())
}

fn program_for(image: Option<PathBuf>, me: &Path, path: Option<&std::ffi::OsStr>) -> Option<String> {
    let text = |p: &Path| p.to_str().filter(|t| !t.contains(char::is_control)).map(str::to_owned);
    if let Some(image) = image.filter(|p| p.is_absolute() && p.is_file()) {
        return text(&image);
    }
    let me = me.canonicalize().ok()?;
    let found = path.and_then(|p| std::env::split_paths(p).map(|d| d.join("conduit")).find(|p| p.is_file()));
    if found.and_then(|p| p.canonicalize().ok()).is_some_and(|p| p == me) {
        return Some("conduit".to_owned());
    }
    text(&me)
}

/// What a click on one of the entries finds.
#[derive(Clone, Copy, Debug, Default)]
pub struct Way {
    /// `None` while the saved pairings are not read yet.
    pub paired: Option<bool>,
    /// For how long the phone has been there.
    pub connected: Option<Duration>,
    /// adb reaches the phone, over the cable or the encrypted bridge.
    pub reachable: bool,
    /// It is not there yet, but a way is switched on.
    pub can_come: bool,
    pub waited: Duration,
    /// The user knows that the phone is awaited.
    pub told: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Open,
    Wait,
    /// Say that the phone is awaited, and go on waiting.
    Tell,
    NotPaired,
    /// The phone is there, but not its screen.
    NoWay,
    GiveUp,
}

/// How long a click waits for a phone that is on its way.
const PATIENCE: Duration = Duration::from_secs(25);
/// How long after the phone its cable may take to show.
const CABLE: Duration = Duration::from_secs(4);

pub fn next_step(now: &Way) -> Step {
    if now.reachable {
        Step::Open
    } else if now.paired == Some(false) {
        Step::NotPaired
    } else if now.connected.is_some_and(|since| now.waited > PATIENCE || !now.can_come && since > CABLE) {
        Step::NoWay
    } else if now.waited > PATIENCE {
        Step::GiveUp
    } else if !now.told && now.waited > Duration::from_millis(1200) {
        Step::Tell
    } else {
        Step::Wait
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs() -> (tempfile::TempDir, PhoneApps) {
        let t = tempfile::tempdir().unwrap();
        let apps = PhoneApps::in_dirs(t.path().join("applications"), t.path().join("conduit/phone-apps"));
        (t, apps)
    }

    #[test]
    fn made_found_and_removed() {
        let (_t, apps) = dirs();
        assert!(apps.all().is_empty());
        apps.write("org.example.chat", "Chat", Some(b"png"), "conduit").unwrap();
        assert_eq!(apps.all().into_iter().collect::<Vec<_>>(), [("org.example.chat".to_owned(), "Chat".to_owned())]);
        let text = std::fs::read_to_string(apps.entry("org.example.chat")).unwrap();
        assert!(text.contains("\nExec=conduit --open-app=org.example.chat\n"), "{text}");
        assert!(text.contains(&format!("\nIcon={}\n", apps.icon("org.example.chat").display())));
        // Again, with a new name and no picture: the old picture stays.
        apps.write("org.example.chat", "Chat 2", None, "conduit").unwrap();
        assert_eq!(apps.label("org.example.chat").as_deref(), Some("Chat 2"));
        assert!(std::fs::read_to_string(apps.entry("org.example.chat")).unwrap().contains("phone-apps"));
        apps.remove("org.example.chat").unwrap();
        assert!(apps.all().is_empty() && !apps.icon("org.example.chat").exists());
        apps.remove("org.example.chat").unwrap();
    }

    #[test]
    fn a_name_cannot_add_a_line_or_an_escape() {
        let bad = "Chat\nExec=rm -rf ~\r\n[Desktop Action x]\u{2028}\u{202E}\\n";
        let text = entry_text("org.example.chat", bad, None, "conduit");
        assert_eq!(text.lines().filter(|l| l.starts_with("Exec=")).count(), 1);
        assert_eq!(text.lines().filter(|l| l.starts_with('[')).count(), 1);
        assert!(text.contains("\nName=Chat Exec=rm -rf ~ [Desktop Action x] \\\\n\n"), "{text}");
        assert!(text.contains("\nIcon=io.conduit.Conduit\n"));
        assert_eq!(clean_name("\u{200B} \n\u{200D}", "org.example.chat"), "chat");
        assert_eq!(clean_name("می\u{200C}خواهم", "a.b"), "می\u{200C}خواهم");
        assert!(clean_name(&"語".repeat(300), "a.b").len() <= MAX_NAME_BYTES);
    }

    #[test]
    fn the_program_is_quoted_by_the_entrys_own_rules() {
        assert_eq!(exec_word("/usr/bin/conduit"), "/usr/bin/conduit");
        assert_eq!(exec_word("/home/a b/50%/$x/con\"duit"), "\"/home/a b/50%%/\\$x/con\\\"duit\"");
        // In the file every backslash of it is doubled once more.
        assert!(entry_text("a.b", "x", None, "/a$b/conduit").contains("\nExec=\"/a\\\\$b/conduit\" --open-app=a.b\n"));
    }

    #[test]
    fn what_conduit_did_not_make_stays() {
        let (_t, apps) = dirs();
        std::fs::create_dir_all(&apps.entries).unwrap();
        let theirs = apps.entry("org.example.chat");
        for text in ["[Desktop Entry]\nName=Chat\n", "[Desktop Entry]\nName=Chat\nX-Conduit-Package=org.other.app\n"] {
            std::fs::write(&theirs, text).unwrap();
            assert!(apps.all().is_empty());
            apps.remove("org.example.chat").unwrap();
            assert!(theirs.is_file());
        }
        assert!(apps.write("../evil", "x", None, "conduit").is_err());
        assert!(apps.write("nodots", "x", None, "conduit").is_err());
        assert_eq!(apps.label("../../etc/passwd"), None);
    }

    #[test]
    fn a_click_waits_for_the_phone_and_says_why_not() {
        let at = |ms: u64, w: Way| next_step(&Way { waited: Duration::from_millis(ms), ..w });
        let none = Way { paired: Some(true), ..Way::default() };
        assert_eq!(at(0, Way { reachable: true, ..none }), Step::Open);
        assert_eq!(at(0, Way::default()), Step::Wait, "the pairing is still being read");
        assert_eq!(at(0, Way { paired: Some(false), ..none }), Step::NotPaired);
        assert_eq!([at(0, none), at(1300, none), at(1300, Way { told: true, ..none })], [Step::Wait, Step::Tell, Step::Wait]);
        assert_eq!(at(26_000, Way { told: true, ..none }), Step::GiveUp);
        let there = |ms| Way { connected: Some(Duration::from_millis(ms)), told: true, ..none };
        assert_eq!([at(3900, there(3900)), at(4100, there(4100))], [Step::Wait, Step::NoWay]);
        assert_eq!(at(12_000, there(500)), Step::Wait, "a slow start: the phone is only just there");
        let arming = Way { can_come: true, ..there(20_000) };
        assert_eq!([at(20_000, arming), at(26_000, arming)], [Step::Wait, Step::NoWay]);
    }

    #[test]
    fn started_by_name_only_when_that_is_this_conduit() {
        let t = tempfile::tempdir().unwrap();
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        for d in [&a, &b] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("conduit"), "x").unwrap();
        }
        let path = std::env::join_paths([&a, &b]).unwrap();
        assert_eq!(program_for(None, &a.join("conduit"), Some(&path)).as_deref(), Some("conduit"));
        // Another one is found first: this one is named by its place.
        let own = b.join("conduit").canonicalize().unwrap();
        assert_eq!(program_for(None, &own, Some(&path)).as_deref(), own.to_str());
        let image = t.path().join("Conduit.AppImage");
        assert_eq!(program_for(Some(image.clone()), &own, None).as_deref(), own.to_str(), "no such file");
        std::fs::write(&image, "x").unwrap();
        assert_eq!(program_for(Some(image.clone()), &own, Some(&path)).as_deref(), image.to_str());
    }
}

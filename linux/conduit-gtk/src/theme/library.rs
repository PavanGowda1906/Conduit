//! The user's own theme files (port of `UserThemeLibrary` in `ThemeLibrary.swift`): the pywal cache, Conduit's
//! themes folder and Ghostty's. A file that is no theme stays in the list with the reason. [`Watch`] tells
//! when one of them changes, so `wal` or a dotfiles script can re-theme Conduit live; it waits for kernel file
//! events and does nothing while the files are untouched.

use super::terminal::TerminalTheme;
use super::theme_file::{self, Format, Problem};
use gtk::prelude::*;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

const MAX_FILES: usize = 400;
/// Editors save in bursts (temporary file, rename, attributes): they count as one change.
const SETTLE: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, PartialEq)]
pub struct UserTheme {
    /// Also what the settings remember.
    pub path: PathBuf,
    pub theme: Result<(TerminalTheme, Format), Problem>,
    /// Rewritten by another tool (pywal).
    pub live: bool,
    pub source: &'static str,
}

impl UserTheme {
    pub fn file_name(&self) -> String {
        self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }

    /// The line under a name: the format and where the file is.
    pub fn caption(&self) -> String {
        match &self.theme {
            Ok((_, format)) => format!("{} · {}", format.name(), self.source),
            Err(why) => why.to_string(),
        }
    }
}

/// Where themes are looked for.
#[derive(Debug, Clone, Default)]
pub struct Places {
    pub folders: Vec<(PathBuf, &'static str)>,
    /// pywal's `colors.json`.
    pub wal: Option<PathBuf>,
}

/// What was found, and the folders whose changes matter.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    pub themes: Vec<UserTheme>,
    pub watch: Vec<PathBuf>,
}

/// Blocking.
pub fn scan(places: &Places) -> Found {
    let mut found = Found::default();
    let mut see = |dir: Option<&Path>| {
        // The real folder, also when it is a link.
        if let Some(d) = dir.and_then(|d| d.canonicalize().ok()).filter(|d| d.is_dir() && !found.watch.contains(d)) {
            found.watch.push(d);
        }
    };
    let mut files: Vec<(PathBuf, &'static str, bool)> = Vec::new();
    if let Some(wal) = &places.wal {
        see(wal.parent());
        files.push((wal.clone(), "pywal (live)", true));
    }
    for (folder, source) in &places.folders {
        see(Some(folder));
        let Ok(dir) = std::fs::read_dir(folder) else { continue };
        let mut names: Vec<_> = dir.filter_map(Result::ok).map(|e| e.file_name()).collect();
        names.retain(|n| !n.as_encoded_bytes().starts_with(b"."));
        names.sort_by_cached_key(|n| glib::FilenameCollationKey::from(n.to_string_lossy()));
        files.extend(names.into_iter().map(|n| (folder.join(n), *source, false)));
    }
    files.retain(|(p, ..)| p.is_file());
    files.truncate(MAX_FILES);
    for (path, source, live) in files {
        // A file kept elsewhere (dotfiles) is written there.
        if path.is_symlink() {
            see(path.canonicalize().ok().as_deref().and_then(Path::parent));
        }
        let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Theme".to_owned());
        let theme = read(&path).and_then(|bytes| theme_file::parse(&bytes, if live { "pywal" } else { &name }));
        found.themes.push(UserTheme { path, theme, live, source });
    }
    found
}

/// Blocking: the bytes of a file that is small enough for a theme.
pub fn read(path: &Path) -> Result<Vec<u8>, Problem> {
    let meta = std::fs::metadata(path).map_err(|_| Problem::Unreadable)?;
    if meta.len() > theme_file::MAX_BYTES {
        return Err(Problem::TooLarge);
    }
    // A pipe would never end.
    if !meta.is_file() {
        return Err(Problem::Unreadable);
    }
    std::fs::read(path).map_err(|_| Problem::Unreadable)
}

/// Calls back once after the watched folders, or files in them, changed.
#[derive(Default)]
pub struct Watch {
    on: RefCell<Vec<(PathBuf, gio::FileMonitor)>>,
    /// Counts the events; the last one of a burst reports it.
    events: Rc<Cell<u64>>,
}

impl Watch {
    pub fn follow(&self, dirs: &[PathBuf], changed: impl Fn() + Clone + 'static) {
        let mut on = self.on.borrow_mut();
        on.retain(|(d, m)| dirs.contains(d) || !m.cancel());
        for d in dirs {
            if on.iter().any(|(have, _)| have == d) {
                continue;
            }
            let Ok(m) = gio::File::for_path(d).monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE) else {
                continue;
            };
            let (events, changed) = (Rc::clone(&self.events), changed.clone());
            m.connect_changed(move |_, _, _, _| {
                let n = events.get() + 1;
                events.set(n);
                let (events, changed) = (Rc::clone(&events), changed.clone());
                glib::spawn_future_local(async move {
                    glib::timeout_future(SETTLE).await;
                    if events.get() == n {
                        changed();
                    }
                });
            });
            on.push((d.clone(), m));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DARK: &str = "background = #101010\nforeground = #eeeeee\n";

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("conduit-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Dir(d.canonicalize().unwrap())
        }

        fn write(&self, name: &str, text: &str) -> PathBuf {
            let p = self.0.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, text).unwrap();
            p
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn places(d: &Dir) -> Places {
        Places {
            folders: vec![(d.0.join("conduit"), "Conduit themes folder"), (d.0.join("ghostty"), "Ghostty themes")],
            wal: Some(d.0.join("wal/colors.json")),
        }
    }

    #[test]
    fn broken_files_stay_in_the_list_with_the_reason() {
        let d = Dir::new("themes-list");
        d.write("conduit/b.toml", "[colors.primary]\nbackground = \"#101010\"\nforeground = \"#eeeeee\"\n");
        d.write("conduit/a", "font-size = 13\n");
        d.write("conduit/.hidden", DARK);
        d.write("conduit/folder/x", DARK);
        d.write("ghostty/Mine", DARK);
        let found = scan(&places(&d));
        let rows: Vec<_> = found.themes.iter().map(|t| (t.file_name(), t.caption(), t.live)).collect();
        let row = |name: &str, caption: &str| (name.to_owned(), caption.to_owned(), false);
        assert_eq!(
            rows,
            [
                row("a", "No usable colors found (expected background and foreground)."),
                row("b.toml", "Alacritty · Conduit themes folder"),
                row("Mine", "Key/value · Ghostty themes"),
            ],
            "no pywal here"
        );
        assert_eq!(found.watch, [d.0.join("conduit"), d.0.join("ghostty")]);
    }

    #[test]
    fn pywal_comes_first_and_is_live() {
        let d = Dir::new("themes-wal");
        d.write("conduit/a", DARK);
        d.write("wal/colors.json", r##"{"special":{"background":"#101010","foreground":"#e0e0e0"},"colors":{}}"##);
        let found = scan(&places(&d));
        assert!(found.themes[0].live);
        assert_eq!(found.themes[0].caption(), "pywal · pywal (live)");
        assert_eq!(found.themes[0].theme.as_ref().map(|(t, _)| t.name.as_str()), Ok("pywal"));
        assert_eq!(found.watch.len(), 2);
    }

    #[test]
    fn a_linked_file_is_watched_where_it_is_kept() {
        let d = Dir::new("themes-link");
        let real = d.write("dotfiles/mine.conf", DARK);
        d.write("conduit/a", DARK);
        std::os::unix::fs::symlink(&real, d.0.join("conduit/mine.conf")).unwrap();
        std::os::unix::fs::symlink(d.0.join("gone"), d.0.join("conduit/broken")).unwrap();
        let found = scan(&places(&d));
        assert_eq!(found.themes.len(), 2, "a link to nothing is no file");
        assert_eq!(found.watch, [d.0.join("conduit"), d.0.join("dotfiles")]);
    }

    #[test]
    fn a_burst_of_changes_is_told_once() {
        let c = glib::MainContext::new();
        let told = c
            .with_thread_default(|| {
                let d = Dir::new("themes-watch");
                let file = d.write("a", DARK);
                let (watch, told) = (Watch::default(), Rc::new(Cell::new(0)));
                let t = Rc::clone(&told);
                watch.follow(std::slice::from_ref(&d.0), move || t.set(t.get() + 1));
                let run = |for_ms: u64| {
                    let end = std::time::Instant::now() + Duration::from_millis(for_ms);
                    while std::time::Instant::now() < end {
                        c.iteration(false);
                        std::thread::sleep(Duration::from_millis(5));
                    }
                };
                run(100);
                // In place, as pywal does, and by a rename, as editors do.
                std::fs::write(&file, "background = #202020\n").unwrap();
                run(50);
                std::fs::write(d.0.join("new"), DARK).unwrap();
                std::fs::rename(d.0.join("new"), &file).unwrap();
                run(1_500);
                watch.follow(&[], || {});
                std::fs::write(&file, DARK).unwrap();
                run(600);
                told.get()
            })
            .unwrap();
        assert_eq!(told, 1);
    }
}

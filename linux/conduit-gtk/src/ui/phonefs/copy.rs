//! Copying whole batches between this computer and the phone (runs on the hub runtime), and the
//! drag that fetches its files only when they are dropped.

use super::*;
use crate::features::patience::{had_arrived, Cause, Fault, Patience};
use adw::subclass::prelude::*;
use conduit_ffi::{ConduitClient, TransferDirection};
use gtk::{gdk, gio, prelude::*};
use std::cell::RefCell;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

/// What a batch did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Outcome {
    pub(crate) done: usize,
    pub(crate) skipped: usize,
    pub(crate) failed: usize,
    pub(crate) error: Option<String>,
    /// Top-level results on this computer (downloads).
    pub(crate) paths: Vec<PathBuf>,
}

impl Outcome {
    pub(crate) fn fail(&mut self, e: &ConduitError) {
        self.failed += 1;
        self.error.get_or_insert_with(|| message(e));
    }

    /// `12 files uploaded`, `10 of 12 files uploaded. Storage full` (pure).
    pub(crate) fn text(&self, verb: &str) -> String {
        let total = self.done + self.failed;
        let files = |n: usize| if n == 1 { "1 file".to_owned() } else { format!("{} files", group_digits(n)) };
        let why = self.error.as_deref().map(|e| format!(": {e}")).unwrap_or_default();
        let mut s = match (self.done, self.failed) {
            (0, 0) => "Nothing to copy".to_owned(),
            // Copied, but not all there was.
            (n, 0) => format!("{} {verb}{}", files(n), self.error.as_deref().map(|e| format!(". {e}")).unwrap_or_default()),
            (0, _) => format!("{} not {verb}{why}", files(total)),
            (n, _) => format!("{} of {} {verb}{why}", group_digits(n), files(total)),
        };
        if self.skipped > 0 {
            s = match self.done + self.failed {
                0 => format!("{} skipped", files(self.skipped)),
                _ => format!("{s} · {} skipped", group_digits(self.skipped)),
            };
        }
        s
    }
}

/// Shared with the main thread while a batch runs.
#[derive(Debug, Default, Clone)]
pub(crate) struct Progress {
    pub(crate) total: usize,
    pub(crate) done: usize,
    /// The file being copied now.
    pub(crate) current: String,
    /// The link is away; the batch goes on when it is back.
    pub(crate) is_waiting: bool,
}

pub(crate) fn patience(c: &Arc<ConduitClient>, progress: &Arc<Mutex<Progress>>) -> Patience {
    let progress = Arc::clone(progress);
    Patience::new(c, move |on| lock(&progress).is_waiting = on)
}

async fn upload(c: &ConduitClient, local: &Path, remote: &str, overwrite: bool, again: bool) -> Result<(), ConduitError> {
    match c.vfs_upload_file(local.to_string_lossy().into_owned(), remote.to_owned(), overwrite).await {
        Err(ConduitError::Conflict) if again && had_arrived(c, local, remote).await => Ok(()),
        r => r.map(|_| ()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OnConflict {
    Replace,
    KeepBoth,
    Skip,
}

/// One thing the user dropped or chose.
#[derive(Debug, Clone)]
pub(crate) struct Source {
    pub(crate) local: PathBuf,
    pub(crate) name: String,
    pub(crate) is_dir: bool,
}

/// Names in `dir` on the phone, lower-cased.
pub(crate) async fn names_in(c: &ConduitClient, dir: &str) -> Result<HashSet<String>, ConduitError> {
    let mut out = HashSet::new();
    let mut offset = 0u32;
    loop {
        let page = c.vfs_list(dir.to_owned(), offset, LIST_PAGE).await?;
        let n = page.entries.len();
        out.extend(page.entries.into_iter().map(|i| i.name.to_lowercase()));
        if !page.has_more || n == 0 || out.len() >= MAX_ENTRIES {
            return Ok(out);
        }
        offset = offset.saturating_add(n as u32);
    }
}

/// Files and folders among `paths` (links and devices are left out).
pub(crate) async fn sources(paths: Vec<PathBuf>) -> Vec<Source> {
    let mut out = Vec::new();
    for local in paths {
        let Ok(m) = tokio::fs::metadata(&local).await else { continue };
        let Some(name) = local.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
        if m.is_file() || m.is_dir() {
            out.push(Source { local, name, is_dir: m.is_dir() });
        }
    }
    out
}

pub(crate) const UNREAD: &str = "A folder in it can't be read on this computer";
pub(crate) const LINKS_LEFT: &str = "Links in it are not copied";

/// One local folder with everything in it.
#[derive(Debug, Default)]
pub(crate) struct Tree {
    /// Folders to make, parents first.
    pub(crate) dirs: Vec<String>,
    pub(crate) files: Vec<(PathBuf, String)>,
    /// What is missing from it, when something is.
    pub(crate) gap: Option<String>,
}

pub(crate) async fn walk_local(root: &Path, remote: &str) -> Tree {
    let (mut dirs, mut files) = (vec![remote.to_owned()], Vec::new());
    let mut gap = None;
    let mut todo = vec![(root.to_path_buf(), remote.to_owned())];
    while let Some((local, remote)) = todo.pop() {
        let Ok(mut rd) = tokio::fs::read_dir(&local).await else {
            gap = Some(UNREAD.to_owned());
            continue;
        };
        while let Ok(Some(e)) = rd.next_entry().await {
            let Ok(t) = e.file_type().await else { continue };
            let to = policy::join_path(&remote, &e.file_name().to_string_lossy());
            if t.is_dir() {
                dirs.push(to.clone());
                todo.push((e.path(), to));
            } else if t.is_file() {
                files.push((e.path(), to));
            } else {
                gap.get_or_insert_with(|| LINKS_LEFT.to_owned());
            }
            if files.len() + dirs.len() >= MAX_ENTRIES {
                return Tree { dirs, files, gap: Some(format!("Only the first {} items fit in one go", group_digits(MAX_ENTRIES))) };
            }
        }
    }
    Tree { dirs, files, gap }
}

pub(crate) async fn run_upload(
    c: Arc<ConduitClient>,
    dir: String,
    sources: Vec<Source>,
    mut taken: HashSet<String>,
    on: OnConflict,
    progress: Arc<Mutex<Progress>>,
) -> Outcome {
    let mut out = Outcome::default();
    let (mut dirs, mut files) = (Vec::new(), Vec::new());
    // Two things of one name in the same batch: neither was asked about, and both are wanted.
    let mut ours = HashSet::new();
    for s in sources {
        let twin = ours.contains(&s.name.to_lowercase());
        if !twin && on == OnConflict::Skip && taken.contains(&s.name.to_lowercase()) {
            out.skipped += 1;
            continue;
        }
        let name = if twin || on == OnConflict::KeepBoth { free_name(&s.name, &taken) } else { s.name };
        taken.insert(name.to_lowercase());
        ours.insert(name.to_lowercase());
        let remote = policy::join_path(&dir, &name);
        if s.is_dir {
            let tree = walk_local(&s.local, &remote).await;
            dirs.extend(tree.dirs);
            files.extend(tree.files);
            out.error = out.error.or(tree.gap);
        } else {
            files.push((s.local, remote));
        }
    }
    let mut patience = patience(&c, &progress);
    let mut refused: Vec<String> = Vec::new();
    for d in dirs {
        if refused.iter().any(|r| d.starts_with(r.as_str())) {
            continue;
        }
        match patience.step(|_| c.vfs_mkdir(d.clone())).await {
            // An existing folder is merged into.
            Ok(()) | Err(ConduitError::Conflict) => {}
            Err(e) => {
                out.fail(&e);
                if e.fault() != Fault::File {
                    out.failed += files.len().saturating_sub(1);
                    return out;
                }
                // Only what belongs into it stays here.
                let (inside, before) = (format!("{d}/"), files.len());
                files.retain(|(_, remote)| !remote.starts_with(&inside));
                out.failed += (before - files.len()).saturating_sub(1);
                refused.push(inside);
            }
        }
    }
    let total = files.len();
    lock(&progress).total = total;
    for (i, (local, remote)) in files.into_iter().enumerate() {
        lock(&progress).current = remote.rsplit('/').next().unwrap_or_default().to_owned();
        let name = lock(&progress).current.clone();
        let copy = |again| upload(&c, &local, &remote, on == OnConflict::Replace, again);
        match patience.copy(TransferDirection::ToPhone, &name, copy).await {
            Ok(()) => out.done += 1,
            Err(e) => out.fail(&e),
        }
        lock(&progress).done += 1;
        if patience.is_over() {
            out.failed += total - (i + 1);
            break;
        }
    }
    out
}

/// Destinations being written right now: two downloads of one name must not pick one path.
pub(crate) type Reserved = Arc<Mutex<HashSet<PathBuf>>>;

/// Holds a destination until dropped.
pub(crate) struct Reservation {
    pub(crate) set: Reserved,
    pub(crate) path: PathBuf,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        lock(&self.set).remove(&self.path);
    }
}

/// A free path for `name` in `root`.
pub(crate) fn reserve(set: &Reserved, root: &Path, name: &str) -> Option<Reservation> {
    let mut held = lock(set);
    let path = policy::unique_destination(root, name, |p| p.exists() || held.contains(p))?;
    held.insert(path.clone());
    Some(Reservation { set: Arc::clone(set), path })
}

/// Downloads/Conduit, created if needed.
pub(crate) fn downloads_root() -> Option<PathBuf> {
    let root = conduit_platform::paths::downloads_dir().ok()?;
    std::fs::create_dir_all(&root).ok()?;
    Some(root)
}

pub(crate) fn no_folder() -> ConduitError {
    ConduitError::Transport { message: "Downloads/Conduit can't be used on this computer".to_owned() }
}

/// Copies `items` (folders with everything in them) into `root` under free names.
pub(crate) async fn run_download(
    c: Arc<ConduitClient>,
    items: Vec<FileItem>,
    root: Option<PathBuf>,
    set: Reserved,
    progress: Arc<Mutex<Progress>>,
) -> Outcome {
    let mut out = Outcome::default();
    let Some(root) = root else {
        out.fail(&no_folder());
        return out;
    };
    let mut patience = patience(&c, &progress);
    let mut held = Vec::new();
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    let mut todo: Vec<(String, PathBuf)> = Vec::new();
    for i in items {
        let Some(r) = reserve(&set, &root, &i.name) else {
            out.fail(&no_folder());
            continue;
        };
        out.paths.push(r.path.clone());
        let list = if i.is_dir { &mut todo } else { &mut files };
        list.push((i.path, r.path.clone()));
        held.push(r);
    }
    while let Some((remote, local)) = todo.pop() {
        if tokio::fs::create_dir_all(&local).await.is_err() {
            out.fail(&no_folder());
            continue;
        }
        let mut offset = 0u32;
        loop {
            let page = match patience.step(|_| c.vfs_list(remote.clone(), offset, LIST_PAGE)).await {
                Ok(p) => p,
                Err(e) => {
                    out.fail(&e);
                    break;
                }
            };
            let n = page.entries.len();
            for e in page.entries {
                let Some(r) = reserve(&set, &local, &e.name) else {
                    out.fail(&no_folder());
                    continue;
                };
                let list = if e.is_dir { &mut todo } else { &mut files };
                list.push((e.path, r.path.clone()));
                held.push(r);
            }
            if !page.has_more || n == 0 || files.len() >= MAX_ENTRIES {
                break;
            }
            offset = offset.saturating_add(n as u32);
        }
        lock(&progress).total = files.len();
    }
    lock(&progress).total = files.len();
    let total = files.len();
    for (i, (remote, local)) in files.into_iter().enumerate() {
        lock(&progress).current = remote.rsplit('/').next().unwrap_or_default().to_owned();
        let name = lock(&progress).current.clone();
        let copy = |_| c.vfs_download_file(remote.clone(), local.to_string_lossy().into_owned());
        match patience.copy(TransferDirection::ToMac, &name, copy).await {
            Ok(_) => out.done += 1,
            Err(e) => {
                out.fail(&e);
                out.paths.retain(|p| *p != local);
            }
        }
        lock(&progress).done += 1;
        if patience.is_over() {
            out.failed += total - (i + 1);
            break;
        }
    }
    out
}

/// A running batch the user can cancel.
pub(crate) struct Job {
    pub(crate) id: u64,
    pub(crate) title: String,
    pub(crate) up: bool,
    pub(crate) progress: Arc<Mutex<Progress>>,
    pub(crate) abort: crate::features::transfers::copies::Stop,
}

pub(crate) mod lazy {
    //! `text/uri-list` that fetches the files only when a drop target asks for them, and writes
    //! the list once they are complete, so a drop never sees a missing or half-written file.
    use super::*;
    use std::pin::Pin;

    pub type Fetch = Rc<dyn Fn() -> Pin<Box<dyn Future<Output = Vec<PathBuf>>>>>;

    #[derive(Default)]
    pub struct LazyFilesImp {
        pub fetch: RefCell<Option<Fetch>>,
        pub got: RefCell<Option<Vec<PathBuf>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for LazyFilesImp {
        const NAME: &'static str = "ConduitLazyFiles";
        type Type = LazyFiles;
        type ParentType = gdk::ContentProvider;
    }

    impl ObjectImpl for LazyFilesImp {}

    impl ContentProviderImpl for LazyFilesImp {
        fn formats(&self) -> gdk::ContentFormats {
            gdk::ContentFormats::new(&["text/uri-list"])
        }

        fn storable_formats(&self) -> gdk::ContentFormats {
            self.formats()
        }

        fn write_mime_type_future(
            &self,
            _mime: &str,
            stream: &gio::OutputStream,
            prio: glib::Priority,
        ) -> Pin<Box<dyn Future<Output = Result<(), glib::Error>> + 'static>> {
            let this = self.obj().clone();
            let stream = stream.clone();
            Box::pin(async move {
                let imp = this.imp();
                let known = imp.got.borrow().clone();
                let paths = match known {
                    Some(p) => p,
                    None => {
                        let fetch = imp.fetch.borrow().clone();
                        let p = match fetch {
                            Some(f) => f().await,
                            None => Vec::new(),
                        };
                        imp.got.replace(Some(p.clone()));
                        p
                    }
                };
                if paths.is_empty() {
                    return Err(glib::Error::new(gio::IOErrorEnum::Failed, "not copied"));
                }
                let mut text = String::new();
                for p in paths {
                    text.push_str(&gio::File::for_path(p).uri());
                    text.push_str("\r\n");
                }
                stream.write_all_future(text.into_bytes(), prio).await.map(|_| ()).map_err(|(_, e)| e)
            })
        }
    }

    glib::wrapper! {
        pub struct LazyFiles(ObjectSubclass<LazyFilesImp>) @extends gdk::ContentProvider;
    }

    impl LazyFiles {
        pub fn new(fetch: Fetch) -> LazyFiles {
            let o: LazyFiles = glib::Object::new();
            o.imp().fetch.replace(Some(fetch));
            o
        }
    }
}

//! What Files shows, without a view: the place, the way back, the listing and its refreshes, the
//! filter, the sort order and the selection. Views read it on [`BrowserEvent::Changed`].

use super::demo::*;
use super::ops::Ops;
use super::*;
use gtk::prelude::*;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::ops::Deref;
use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BrowserEvent {
    /// Something to draw changed.
    Changed,
    /// Another place is about to be shown.
    Leaving,
    /// The filter was emptied: the search field follows.
    QueryCleared,
}

pub(crate) struct Browser {
    pub(crate) ops: Rc<Ops>,
    pub(crate) place: RefCell<Place>,
    pub(crate) back: RefCell<Vec<Place>>,
    pub(crate) forward: RefCell<Vec<Place>>,
    /// The place `items` were read from (it lags `place` while a load runs).
    pub(crate) loaded: RefCell<Option<Place>>,
    pub(crate) items: RefCell<Vec<FileItem>>,
    /// All media of this kind on the phone (`items` holds the first pages).
    pub(crate) total: Cell<usize>,
    /// What the phone found, and whether there is more.
    pub(crate) results: RefCell<Option<(Vec<FileItem>, bool)>>,
    pub(crate) cache: RefCell<Vec<(String, Vec<FileItem>)>>,
    /// The user's choice for all folders, and the one for all media.
    pub(crate) folder_view: Cell<Option<View>>,
    pub(crate) media_view: Cell<Option<View>>,
    pub(crate) sort: Cell<(SortBy, bool)>,
    pub(crate) query: RefCell<String>,
    /// Search from the top of the storage, not from the folder on screen.
    pub(crate) search_all: Cell<bool>,
    /// The phone's app is too old to search inside folders.
    pub(crate) search_missing: Cell<bool>,
    pub(crate) gen: Cell<u64>,
    load: RefCell<Option<tokio::task::AbortHandle>>,
    pub(crate) loading: Cell<bool>,
    /// The next page is on its way.
    pub(crate) more: Cell<bool>,
    /// The load takes long enough for a spinner.
    pub(crate) slow: Cell<bool>,
    pub(crate) error: RefCell<Option<String>>,
    /// What the model shows, for diffing.
    pub(crate) shown: RefCell<Vec<FileItem>>,
    pub(crate) store: gio::ListStore,
    pub(crate) selection: gtk::MultiSelection,
    listeners: RefCell<Vec<Rc<dyn Fn(BrowserEvent)>>>,
}

impl Deref for Browser {
    type Target = Rc<Ops>;

    fn deref(&self) -> &Rc<Ops> {
        &self.ops
    }
}

impl Browser {
    pub(crate) fn new(ops: &Rc<Ops>) -> Rc<Browser> {
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let stored = |key| View::stored(&ops.ctx.settings.borrow().extra, key);
        Rc::new(Browser {
            ops: Rc::clone(ops),
            place: RefCell::new(Place::root()),
            back: RefCell::default(),
            forward: RefCell::default(),
            loaded: RefCell::new(None),
            items: RefCell::default(),
            total: Cell::new(0),
            results: RefCell::new(None),
            cache: RefCell::default(),
            folder_view: Cell::new(stored(KEY_FOLDER_VIEW)),
            media_view: Cell::new(stored(KEY_MEDIA_VIEW)),
            sort: Cell::new((SortBy::Name, false)),
            query: RefCell::default(),
            search_all: Cell::new(false),
            search_missing: Cell::new(false),
            gen: Cell::new(0),
            load: RefCell::new(None),
            loading: Cell::new(false),
            more: Cell::new(false),
            slow: Cell::new(false),
            error: RefCell::new(None),
            shown: RefCell::default(),
            selection: gtk::MultiSelection::new(Some(store.clone())),
            store,
            listeners: RefCell::default(),
        })
    }

    pub(crate) fn connect(&self, f: impl Fn(BrowserEvent) + 'static) {
        self.listeners.borrow_mut().push(Rc::new(f));
    }

    fn tell(&self, ev: BrowserEvent) {
        let fs: Vec<Rc<dyn Fn(BrowserEvent)>> = self.listeners.borrow().iter().map(Rc::clone).collect();
        for f in fs {
            f(ev);
        }
    }

    /// The folder on screen (`None`: a media type).
    pub(crate) fn folder(&self) -> Option<String> {
        self.place.borrow().folder().map(str::to_owned)
    }

    /// The user typed `text`: filters a folder here, asks the phone about a media type.
    pub(crate) fn set_query(self: &Rc<Self>, text: &str) {
        if *self.query.borrow() == text {
            return;
        }
        self.query.replace(text.to_owned());
        self.results.borrow_mut().take();
        if self.place.borrow().folder().is_some() {
            self.tell(BrowserEvent::Changed);
        } else {
            self.load();
        }
    }

    /// Newest and largest first is what those columns are asked for; a second click turns it round.
    pub(crate) fn sort_by(&self, by: SortBy) {
        let (cur, down) = self.sort.get();
        self.sort.set(if cur == by { (by, !down) } else { (by, !matches!(by, SortBy::Name)) });
        self.tell(BrowserEvent::Changed);
    }

    pub(crate) fn set_view(&self, v: View) {
        if self.view() == v {
            return;
        }
        let (choice, key) = if self.folder().is_some() { (&self.folder_view, KEY_FOLDER_VIEW) } else { (&self.media_view, KEY_MEDIA_VIEW) };
        choice.set(Some(v));
        if let Some(id) = v.id() {
            self.ctx.update_settings(|s| {
                s.extra.insert(key.to_owned(), id.into());
            });
        }
        self.tell(BrowserEvent::Changed);
    }

    /// The listing (or what the phone found), filtered and sorted.
    pub(crate) fn wanted(&self) -> Vec<FileItem> {
        if let Some((r, _)) = self.results.borrow().as_ref() {
            return r.clone();
        }
        if self.place.borrow().folder().is_none() {
            return self.items.borrow().clone();
        }
        let mut v = filter_items(&self.items.borrow(), &self.query.borrow());
        let (by, down) = self.sort.get();
        sort_items(&mut v, by, down);
        v
    }

    /// Whether `items` belong to the place on screen.
    pub(crate) fn is_current(&self) -> bool {
        self.loaded.borrow().as_ref() == Some(&*self.place.borrow())
    }

    /// Read again after a change. Other folders are read fresh too the next time they open (the
    /// cached listing only bridges the wait).
    pub(crate) fn reload(self: &Rc<Self>) {
        if self.results.borrow().is_some() {
            self.search_phone();
        } else {
            self.load();
        }
    }

    /// Opens a folder here, or a file with this computer's default app.
    pub(crate) fn open(self: &Rc<Self>, item: &FileItem) {
        if item.is_dir {
            self.go(Place::Folder(item.path.clone()));
        } else {
            self.open_file(item);
        }
    }

    /// The folder of `item`, with it selected.
    pub(crate) fn locate(self: &Rc<Self>, item: &FileItem) {
        self.reveal.replace(Some(item.path.clone()));
        self.go(Place::Folder(policy::parent_path(&item.path)));
    }

    /// One folder up.
    pub(crate) fn up(self: &Rc<Self>) {
        let up = self.folder().filter(|f| f != "/").map(|f| policy::parent_path(&f));
        if let Some(up) = up {
            self.go(Place::Folder(up));
        }
    }

    /// Another phone is the active one: nothing listed here is on it. Draws nothing by itself.
    pub(crate) fn forget(self: &Rc<Self>) {
        self.ops.forget();
        self.gen.set(self.gen.get() + 1);
        if let Some(a) = self.load.take() {
            a.abort();
        }
        self.loading.set(false);
        self.error.replace(None);
        self.place.replace(Place::root());
        self.back.borrow_mut().clear();
        self.forward.borrow_mut().clear();
        self.cache.borrow_mut().clear();
        self.loaded.replace(None);
        self.items.borrow_mut().clear();
        self.results.replace(None);
        self.query.take();
        self.search_missing.set(false);
        // Its rows go at once, and the selection with them: nothing may act on the old phone's files.
        self.apply(Vec::new());
        self.tell(BrowserEvent::QueryCleared);
    }

    pub(crate) fn view(&self) -> View {
        let place = self.place.borrow();
        let choice = if place.folder().is_some() { &self.folder_view } else { &self.media_view };
        choice.get().unwrap_or_else(|| place.default_view())
    }

    pub(crate) fn go(self: &Rc<Self>, place: Place) {
        let from = self.place.borrow().clone();
        if from == place {
            if !self.query.take().is_empty() {
                self.tell(BrowserEvent::QueryCleared);
            }
            return self.load();
        }
        // Going up selects the folder you came out of.
        if let (Some(old), Some(new)) = (from.folder(), place.folder()) {
            if policy::parent_path(old) == new {
                self.reveal.replace(Some(old.to_owned()));
            }
        }
        self.back.borrow_mut().push(from);
        self.forward.borrow_mut().clear();
        self.enter(place);
    }

    pub(crate) fn travel(self: &Rc<Self>, back: bool) {
        let (from, to) = if back { (&self.back, &self.forward) } else { (&self.forward, &self.back) };
        let Some(next) = from.borrow_mut().pop() else { return };
        let here = self.place.borrow().clone();
        if let (Some(old), Some(new)) = (here.folder(), next.folder()) {
            if policy::parent_path(old) == new {
                self.reveal.replace(Some(old.to_owned()));
            }
        }
        to.borrow_mut().push(here);
        self.enter(next);
    }

    pub(crate) fn enter(self: &Rc<Self>, place: Place) {
        self.tell(BrowserEvent::Leaving);
        self.place.replace(place.clone());
        self.results.borrow_mut().take();
        self.error.replace(None);
        self.query.take();
        self.tell(BrowserEvent::QueryCleared);
        // A folder seen before opens at once; the fresh listing lands behind it.
        let cached = place.folder().and_then(|p| self.cache.borrow().iter().find(|(k, _)| k == p).map(|(_, v)| v.clone()));
        if let Some(v) = cached {
            self.items.replace(v);
            self.loaded.replace(Some(place));
        }
        self.load();
    }

    /// Reads the current place. What is on screen stays until the answer is here.
    pub(crate) fn load(self: &Rc<Self>) {
        let place = self.place.borrow().clone();
        let query = self.query.borrow().trim().to_owned();
        if self.demo {
            let items = match &place {
                Place::Folder(p) => demo_dir(p),
                Place::Kind(k) => {
                    let q = query.to_lowercase();
                    demo_media(KINDS[*k].cat).into_iter().filter(|i| i.name.to_lowercase().contains(&q)).collect()
                }
            };
            self.total.set(items.len());
            self.items.replace(items);
            self.loaded.replace(Some(place));
            return self.tell(BrowserEvent::Changed);
        }
        let gen = self.gen.get() + 1;
        self.gen.set(gen);
        if let Some(a) = self.load.take() {
            a.abort();
        }
        let Some(client) = self.ctx.hub.client().filter(|_| self.live()) else {
            self.loading.set(false);
            return self.tell(BrowserEvent::Changed);
        };
        let same = self.loaded.borrow().as_ref() == Some(&place);
        self.loading.set(true);
        self.more.set(false);
        self.slow.set(false);
        self.error.replace(None);
        self.tell(BrowserEvent::Changed);
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(SPINNER_DELAY, move || {
            if let Some(p) = weak.upgrade().filter(|p| p.gen.get() == gen && p.loading.get()) {
                p.slow.set(true);
                p.tell(BrowserEvent::Changed);
            }
        });

        type Part = Result<(Vec<FileItem>, usize), ConduitError>;
        let (tx, rx) = async_channel::unbounded::<Part>();
        let keep = if same { self.items.borrow().len() } else { 0 };
        let from = place.clone();
        let task = self.ctx.hub.runtime().spawn(async move {
            let mut offset = 0u32;
            loop {
                let part = match &from {
                    Place::Folder(p) => client.vfs_list(p.clone(), offset, LIST_PAGE).await.map(|p| (p.entries, 0, p.has_more)),
                    Place::Kind(k) => client.media_query(KINDS[*k].cat, query.clone(), offset, MEDIA_PAGE).await.map(|p| {
                        let end = offset as usize + p.entries.len();
                        (p.entries, p.total_count as usize, end < keep && end < p.total_count as usize)
                    }),
                };
                let (part, more) = match part {
                    Ok((v, total, more)) => {
                        let n = v.len();
                        offset = offset.saturating_add(n as u32);
                        (Ok((v, total)), more && n > 0 && (offset as usize) < MAX_ENTRIES)
                    }
                    Err(e) => (Err(e), false),
                };
                if tx.send(part).await.is_err() || !more {
                    return;
                }
            }
        });
        self.load.replace(Some(task.abort_handle()));
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let mut got: Vec<FileItem> = Vec::new();
            let mut failed = None;
            while let Ok(part) = rx.recv().await {
                let Some(p) = weak.upgrade().filter(|p| p.gen.get() == gen) else { return };
                match part {
                    Ok((v, total)) => {
                        got.extend(v);
                        p.total.set(total);
                        // A new place fills as it is read; a refresh swaps in one step.
                        if !same {
                            p.items.replace(got.clone());
                            p.loaded.replace(Some(place.clone()));
                            p.tell(BrowserEvent::Changed);
                        }
                    }
                    Err(e) => failed = Some(e),
                }
            }
            let Some(p) = weak.upgrade().filter(|p| p.gen.get() == gen) else { return };
            p.loading.set(false);
            match failed {
                None => {
                    if let Some(f) = place.folder() {
                        p.remember(f, &got);
                    }
                    p.items.replace(got);
                    p.loaded.replace(Some(place));
                }
                Some(e) => {
                    p.error.replace(Some(message(&e)));
                }
            }
            p.tell(BrowserEvent::Changed);
        });
    }

    pub(crate) fn remember(&self, path: &str, items: &[FileItem]) {
        let mut c = self.cache.borrow_mut();
        c.retain(|(k, _)| k != path);
        c.push((path.to_owned(), items.to_vec()));
        if c.len() > FOLDER_CACHE {
            c.remove(0);
        }
    }

    /// The next page of a media kind.
    pub(crate) fn load_more(self: &Rc<Self>) {
        let place = self.place.borrow().clone();
        let Place::Kind(k) = place else { return };
        let have = self.items.borrow().len();
        if self.loading.get() || self.more.get() || !self.live() || self.demo || have >= self.total.get() || have >= MAX_ENTRIES {
            return;
        }
        self.more.set(true);
        self.tell(BrowserEvent::Changed);
        let (gen, query) = (self.gen.get(), self.query.borrow().trim().to_owned());
        let weak = Rc::downgrade(self);
        self.ctx.hub.call(
            move |c| async move { c.media_query(KINDS[k].cat, query, have as u32, MEDIA_PAGE).await },
            move |r| {
                let Some(p) = weak.upgrade().filter(|p| p.gen.get() == gen) else { return };
                match r {
                    Ok(page) => {
                        let mut items = p.items.borrow_mut();
                        // Something new on the phone shifts the pages: never list a file twice.
                        let seen: HashSet<String> = items.iter().map(|i| i.path.clone()).collect();
                        let before = items.len();
                        items.extend(page.entries.into_iter().filter(|i| !seen.contains(&i.path)));
                        let grew = items.len() > before;
                        p.total.set(if grew { page.total_count as usize } else { before });
                    }
                    // Keep what is there; scrolling asks again.
                    Err(e) => p.ctx.toast(&message(&e)),
                }
                p.more.set(false);
                p.tell(BrowserEvent::Changed);
            },
        );
    }

    /// Names below the current folder (or anywhere, [`Browser::search_all`]), answered by the phone.
    pub(crate) fn search_phone(self: &Rc<Self>) {
        let query = self.query.borrow().trim().to_owned();
        let Some(root) = self.place.borrow().folder().map(str::to_owned) else { return };
        if query.is_empty() {
            return;
        }
        let root = if self.search_all.get() { "/".to_owned() } else { root };
        if self.demo {
            let q = query.to_lowercase();
            let mut hits: Vec<FileItem> = demo_media(MediaCategory::Recent).into_iter().filter(|i| i.name.to_lowercase().contains(&q)).collect();
            rank_matches(&mut hits, &q);
            self.results.replace(Some((hits, false)));
            return self.tell(BrowserEvent::Changed);
        }
        if !self.ready() {
            return;
        }
        let gen = self.gen.get() + 1;
        self.gen.set(gen);
        self.loading.set(true);
        self.slow.set(true);
        self.error.replace(None);
        self.tell(BrowserEvent::Changed);
        let (weak, asked) = (Rc::downgrade(self), query.clone());
        self.ctx.hub.call(
            move |c| async move { c.vfs_search(root, query, SEARCH_LIMIT).await },
            move |r| {
                let Some(p) = weak.upgrade().filter(|p| p.gen.get() == gen) else { return };
                p.loading.set(false);
                match r {
                    // The words changed meanwhile: this answers a question nobody asks any more.
                    _ if p.query.borrow().trim() != asked => {}
                    Ok(mut page) => {
                        rank_matches(&mut page.entries, &asked);
                        p.results.replace(Some((page.entries, page.has_more)));
                    }
                    Err(ConduitError::NotFound | ConduitError::Remote { status: 404 }) => {
                        p.search_missing.set(true);
                        p.ctx.toast("Searching inside folders needs a newer Conduit app on the phone");
                    }
                    Err(e) => p.ctx.toast(&message(&e)),
                }
                p.tell(BrowserEvent::Changed);
            },
        );
    }

    /// Puts `new` in the model with one splice; selected files stay selected.
    pub(crate) fn apply(&self, new: Vec<FileItem>) {
        let (at, removed, added) = splice_range(&self.shown.borrow(), &new);
        if removed == 0 && added == 0 {
            return;
        }
        let picked: HashSet<String> = self.selected().into_iter().map(|i| i.path).collect();
        let fresh: Vec<glib::BoxedAnyObject> = new[at..at + added].iter().map(|i| glib::BoxedAnyObject::new(i.clone())).collect();
        self.shown.replace(new);
        self.store.splice(at as u32, removed as u32, &fresh);
        if !picked.is_empty() {
            let set = gtk::Bitset::new_empty();
            for (i, _) in self.shown.borrow().iter().enumerate().filter(|(_, i)| picked.contains(&i.path)) {
                set.add(i as u32);
            }
            let all = gtk::Bitset::new_range(0, self.store.n_items());
            self.selection.set_selection(&set, &all);
        }
    }

    /// The phone has more of what is listed than the list holds so far.
    pub(crate) fn has_more(&self) -> bool {
        match self.results.borrow().as_ref() {
            Some((_, more)) => *more,
            None => self.folder().is_none() && self.total.get() > self.shown.borrow().len(),
        }
    }

    pub(crate) fn selected(&self) -> Vec<FileItem> {
        let set = self.selection.selection();
        let shown = self.shown.borrow();
        (0..set.size() as u32).filter_map(|n| shown.get(set.nth(n) as usize).cloned()).collect()
    }
}

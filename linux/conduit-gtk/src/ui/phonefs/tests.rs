//! Unit tests of the phone file logic, plus one round trip against a loopback phone.

use super::copy::*;
use super::demo::*;
use super::thumbs::*;
use super::*;
use conduit_ffi::MediaCategory;
use std::sync::Arc;

fn fi(name: &str, dir: bool) -> FileItem {
    FileItem { path: format!("/{name}"), name: name.into(), is_dir: dir, size: 1, mtime_ms: 0, mime: String::new() }
}

fn names(v: &[FileItem]) -> Vec<&str> {
    v.iter().map(|i| i.name.as_str()).collect()
}

#[test]
fn folders_come_first_in_every_order() {
    let mut v = vec![fi("b.txt", false), fi("Zeta", true), fi("a.txt", false), fi("alpha", true)];
    v[0].size = 9;
    v[0].mtime_ms = 1;
    v[2].mtime_ms = 5;
    sort_items(&mut v, SortBy::Name, false);
    assert_eq!(names(&v), ["alpha", "Zeta", "a.txt", "b.txt"]);
    sort_items(&mut v, SortBy::Name, true);
    assert_eq!(names(&v), ["Zeta", "alpha", "b.txt", "a.txt"]);
    sort_items(&mut v, SortBy::Size, true);
    assert_eq!(names(&v), ["alpha", "Zeta", "b.txt", "a.txt"]);
    sort_items(&mut v, SortBy::Date, true);
    assert_eq!(names(&v), ["alpha", "Zeta", "a.txt", "b.txt"], "newest first, folders by name");
}

#[test]
fn numbers_in_names_count() {
    let mut v = ["IMG_10.jpg", "img_2.jpg", "IMG_1.jpg", "Notes 12", "notes 3"].map(|n| fi(n, false)).to_vec();
    sort_items(&mut v, SortBy::Name, false);
    assert_eq!(names(&v), ["IMG_1.jpg", "img_2.jpg", "IMG_10.jpg", "notes 3", "Notes 12"]);
    sort_items(&mut v, SortBy::Name, true);
    assert_eq!(names(&v), ["Notes 12", "notes 3", "IMG_10.jpg", "img_2.jpg", "IMG_1.jpg"]);
    // Equal dates and sizes: by name, the same way.
    sort_items(&mut v, SortBy::Date, true);
    assert_eq!(names(&v)[..3], ["IMG_1.jpg", "img_2.jpg", "IMG_10.jpg"]);
    let mut found = ["scan 10.pdf", "scan 9.pdf"].map(|n| fi(n, false)).to_vec();
    rank_matches(&mut found, "scan");
    assert_eq!(names(&found), ["scan 9.pdf", "scan 10.pdf"]);
}

#[test]
fn folders_start_as_rows_and_all_media_as_tiles() {
    assert_eq!(Place::root().default_view(), View::List);
    assert!((0..KINDS.len()).all(|k| Place::Kind(k).default_view() == View::Grid));
    let mut extra = serde_json::Map::new();
    assert_eq!(View::stored(&extra, KEY_MEDIA_VIEW), None);
    for v in [View::List, View::Grid] {
        extra.insert(KEY_MEDIA_VIEW.to_owned(), v.id().into());
        assert_eq!(View::stored(&extra, KEY_MEDIA_VIEW), Some(v));
    }
    extra.insert(KEY_MEDIA_VIEW.to_owned(), 7.into());
    assert_eq!(View::stored(&extra, KEY_MEDIA_VIEW), None);
}

#[test]
fn local_filter_is_case_insensitive() {
    let v = vec![fi("Photo.JPG", false), fi("notes.txt", false)];
    assert_eq!(filter_items(&v, "photo").len(), 1);
    assert_eq!(filter_items(&v, "  ").len(), 2);
    assert!(filter_items(&v, "zzz").is_empty());
}

#[test]
fn the_best_match_comes_first() {
    let ranks = ["Report", "report.pdf", "Reports 2025.zip", "my report.txt", "xreport.txt", "other.txt"].map(|n| match_rank(n, " report "));
    assert_eq!(ranks, [0, 1, 2, 3, 4, 5]);
    assert_eq!(match_rank("a-report-report", "report"), 3);
    assert_eq!(match_rank("a", " "), 5);
    let mut v = vec![fi("deep/x/report.pdf", false), fi("old report.txt", false), fi("report.pdf", false)];
    v[0].name = "report.pdf".into();
    rank_matches(&mut v, "report");
    assert_eq!(v.iter().map(|i| i.path.as_str()).collect::<Vec<_>>(), ["/report.pdf", "/deep/x/report.pdf", "/old report.txt"]);
}

#[test]
fn a_refresh_touches_only_what_changed() {
    assert_eq!(splice_range(&[1, 2, 3], &[1, 2, 3]), (3, 0, 0));
    assert_eq!(splice_range(&[1, 2, 3], &[1, 9, 3]), (1, 1, 1));
    assert_eq!(splice_range(&[1, 2], &[1, 2, 3, 4]), (2, 0, 2));
    assert_eq!(splice_range(&[1, 1], &[1, 1, 1]), (2, 0, 1), "repeats never overlap");
    assert_eq!(splice_range(&[1, 2, 3], &[]), (0, 3, 0));
    // Applying it gives the new list.
    let (old, new) = (vec![1, 2, 3, 4, 5], vec![1, 7, 8, 4, 5]);
    let (at, rm, add) = splice_range(&old, &new);
    let mut v = old.clone();
    v.splice(at..at + rm, new[at..at + add].iter().copied());
    assert_eq!(v, new);
}

#[test]
fn a_replaced_picture_gets_a_new_thumbnail() {
    let mut i = fi("a.jpg", false);
    assert!(ThumbKey::of(&i, 96).is_none(), "no picture, no request");
    i.mime = "image/jpeg".into();
    let before = ThumbKey::of(&i, 96);
    assert!(before.is_some());
    i.mtime_ms = 7;
    assert_ne!(ThumbKey::of(&i, 96), before);
    assert_ne!(ThumbKey::of(&i, 96), ThumbKey::of(&i, 256));
}

#[test]
fn thumbnails_stay_inside_the_budget() {
    let held = vec![("new", 9, 40), ("old", 1, 40), ("mid", 5, 40)];
    assert_eq!(evict(held.clone(), 100), ["old"]);
    assert_eq!(evict(held.clone(), 40), ["old", "mid"]);
    assert!(evict(held, 120).is_empty());
}

#[test]
fn keep_both_finds_a_free_name() {
    let taken: HashSet<String> = ["photo.jpg", "photo (2).jpg", "notes", ".env"].iter().map(|s| (*s).to_owned()).collect();
    assert_eq!(free_name("Photo.JPG", &taken), "Photo (3).JPG", "the phone's storage ignores case");
    assert_eq!(free_name("notes", &taken), "notes (2)");
    assert_eq!(free_name(".env", &taken), ".env (2)");
    assert_eq!(free_name("other.txt", &taken), "other.txt");
}

#[test]
fn only_sensible_moves_are_offered() {
    let mut dir = fi("DCIM", true);
    dir.path = "/Pictures/DCIM".into();
    let mut file = fi("a.txt", false);
    file.path = "/Download/a.txt".into();
    let items = [dir, file];
    assert_eq!(moves(&items, "/Music").len(), 2);
    assert_eq!(moves(&items, "/Download"), [("/Pictures/DCIM".to_owned(), "/Download/DCIM".to_owned())]);
    assert_eq!(moves(&items, "/Pictures/DCIM/sub").len(), 1, "never a folder into itself");
    let root = FileItem { path: "/".into(), ..fi("x", true) };
    assert!(moves(&[root], "/Music").is_empty(), "storage roots stay");
}

#[test]
fn batches_say_what_happened() {
    let mut o = Outcome { done: 12, ..Default::default() };
    assert_eq!(o.text("uploaded"), "12 files uploaded");
    o.skipped = 2;
    assert_eq!(o.text("uploaded"), "12 files uploaded · 2 skipped");
    o = Outcome { done: 1, ..Default::default() };
    o.fail(&ConduitError::Conflict);
    assert!(o.text("uploaded").starts_with("1 of 2 files uploaded: A file"));
    o = Outcome { skipped: 1, ..Default::default() };
    assert_eq!(o.text("uploaded"), "1 file skipped");
}

#[test]
fn two_downloads_never_share_a_path() {
    let set = Reserved::default();
    let root = std::env::temp_dir().join(format!("conduit-files-test-{}", std::process::id()));
    let a = reserve(&set, &root, "a.txt").expect("path");
    let b = reserve(&set, &root, "a.txt").expect("path");
    assert_ne!(a.path, b.path);
    let first = a.path.clone();
    drop(a);
    assert_eq!(reserve(&set, &root, "a.txt").expect("path").path, first, "given back when done");
}

/// Upload and download against a loopback phone: one refused name does not stop the rest, a
/// clash is answered as asked, folders arrive whole. Contents are compared, never printed.
#[test]
fn transfers_with_a_mock_phone() {
    use conduit_e2e::{block_on_timeout, client_for, connect_active, MockPhone, ScratchDir};
    let phone = MockPhone::start().expect("mock phone");
    phone.vfs().put_file("/Download/a.txt", b"old").expect("seed");
    let client = client_for(&phone);
    connect_active(&client).expect("active");
    let local = ScratchDir::new("pages-up").expect("scratch");
    std::fs::create_dir_all(local.0.join("trip/day")).expect("dirs");
    for (name, body) in [("a.txt", "new"), ("b.txt", "bee"), ("trip/day/c.txt", "sea")] {
        std::fs::write(local.0.join(name), body).expect("file");
    }
    let upload = |on: OnConflict| {
        let (c, dir) = (Arc::clone(&client), "/Download".to_owned());
        let paths = ["a.txt", "gone.txt", "b.txt", "trip"].map(|n| local.0.join(n)).to_vec();
        block_on_timeout(30, async move {
            let (list, taken) = (sources(paths).await, names_in(&c, &dir).await.expect("names"));
            run_upload(c, dir, list, taken, on, Arc::default()).await
        })
        .expect("in time")
    };
    let file = |p: &str| phone.vfs().file(p);
    let o = upload(OnConflict::Skip);
    assert_eq!((o.skipped, o.failed), (1, 0));
    assert!(file("/Download/a.txt").as_deref() == Some(b"old"), "skipped means untouched");
    assert!(file("/Download/b.txt").as_deref() == Some(b"bee"));
    assert!(file("/Download/trip/day/c.txt").as_deref() == Some(b"sea"));
    let o = upload(OnConflict::KeepBoth);
    assert_eq!((o.skipped, o.failed), (0, 0));
    assert!(file("/Download/a.txt").as_deref() == Some(b"old"), "keep both never replaces");
    let o = upload(OnConflict::Replace);
    assert_eq!(o.failed, 0);
    assert!(file("/Download/a.txt").as_deref() == Some(b"new"));

    // Two of one name in one batch, from different folders: nobody was asked about them.
    for (d, on) in [("s", OnConflict::Skip), ("r", OnConflict::Replace)] {
        let paths = ["x", "y"].map(|f| local.0.join(d).join(f).join("p.jpg")).to_vec();
        for p in &paths {
            std::fs::create_dir_all(p.parent().expect("folder")).expect("dirs");
            std::fs::write(p, p.parent().and_then(|f| f.file_name()).expect("name").as_encoded_bytes()).expect("file");
        }
        phone.vfs().put_file(&format!("/{d}/seed"), b"").expect("seed");
        let (c, dir) = (Arc::clone(&client), format!("/{d}"));
        let o = block_on_timeout(30, async move { run_upload(c, dir, sources(paths).await, HashSet::new(), on, Arc::default()).await });
        assert_eq!(o.map(|o| (o.done, o.skipped, o.failed)).expect("in time"), (2, 0, 0));
        assert!(file(&format!("/{d}/p.jpg")).as_deref() == Some(b"x"));
        assert!(file(&format!("/{d}/p (2).jpg")).as_deref() == Some(b"y"));
    }

    let down = ScratchDir::new("pages-down").expect("scratch");
    let set = Reserved::default();
    let (c, root, held) = (Arc::clone(&client), Some(down.0.clone()), Arc::clone(&set));
    let o = block_on_timeout(30, async move {
        let list = c.vfs_list("/Download".into(), 0, 100).await.expect("list").entries;
        let mut items: Vec<FileItem> = list.into_iter().filter(|i| i.name == "a.txt" || i.name == "trip").collect();
        let mut gone = items.iter().find(|i| !i.is_dir).expect("a file").clone();
        gone.path = "/Download/gone.txt".into();
        gone.name = "gone.txt".into();
        items.insert(0, gone);
        run_download(c, items, root, held, Arc::default()).await
    })
    .expect("in time");
    assert_eq!(o.failed, 1, "the missing file is reported");
    assert!(std::fs::read(down.0.join("a.txt")).is_ok_and(|b| b == b"new"), "and the rest still arrives");
    assert!(std::fs::read(down.0.join("trip/day/c.txt")).is_ok_and(|b| b == b"sea"));
    assert!(lock(&set).is_empty(), "every name is given back");
    client.shutdown();
}

#[test]
fn local_folders_are_walked_whole() {
    let root = std::env::temp_dir().join(format!("conduit-walk-{}", std::process::id()));
    std::fs::create_dir_all(root.join("sub/deep")).expect("dirs");
    std::fs::write(root.join("a.txt"), b"x").expect("file");
    std::fs::write(root.join("sub/deep/b.txt"), b"x").expect("file");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("rt");
    let Tree { dirs, mut files, gap } = rt.block_on(walk_local(&root, "/Download/x"));
    files.sort();
    assert_eq!(gap, None);
    assert_eq!(dirs, ["/Download/x", "/Download/x/sub", "/Download/x/sub/deep"]);
    assert_eq!(files.iter().map(|f| f.1.as_str()).collect::<Vec<_>>(), ["/Download/x/a.txt", "/Download/x/sub/deep/b.txt"]);
    std::os::unix::fs::symlink(&root, root.join("loop")).expect("link");
    let tree = rt.block_on(walk_local(&root, "/Download/x"));
    assert_eq!((tree.files.len(), tree.gap.as_deref()), (2, Some(LINKS_LEFT)));
    let closed = |mode| std::fs::set_permissions(root.join("sub/deep"), std::os::unix::fs::PermissionsExt::from_mode(mode)).expect("mode");
    closed(0);
    let tree = rt.block_on(walk_local(&root, "/Download/x"));
    // Nothing is closed to root, and builds in a container run as root.
    let is_root = std::fs::read_dir(root.join("sub/deep")).is_ok();
    closed(0o700);
    if !is_root {
        assert_eq!((tree.files.len(), tree.gap.as_deref()), (1, Some(UNREAD)));
    }
    let o = Outcome { done: 1, error: Some(UNREAD.into()), ..Outcome::default() };
    assert_eq!(o.text("uploaded"), "1 file uploaded. A folder in it can't be read on this computer");
    std::fs::remove_dir_all(&root).expect("clean");
}

#[test]
fn deleting_says_what_goes() {
    assert!(delete_copy(&[fi("a.txt", false)]).0.contains("a.txt"));
    assert!(delete_copy(&[fi("d", true)]).1.contains("everything in it"));
    let (h, b) = delete_copy(&[fi("a", false), fi("b", false)]);
    assert!(h.contains("2 items") && b.starts_with("They"));
    assert!(delete_copy(&[fi("a", false), fi("d", true)]).1.contains("Folders go"));
}

#[test]
fn the_footer_sums_files_only() {
    let mut big = fi("a", false);
    big.size = 2_000_000;
    assert_eq!(selection_text(&[fi("d", true)]), "d");
    assert!(selection_text(&[big.clone(), fi("d", true)]).starts_with("2 selected · 2"));
    assert_eq!(selection_text(&[fi("c", true), fi("d", true)]), "2 selected");
}

#[test]
fn all_can_be_selected_once_something_is_and_until_all_are() {
    assert_eq!(select_all_text(0, 9, false), None);
    assert_eq!(select_all_text(1, 9, false), Some("Select all"));
    assert_eq!(select_all_text(8, 9, true), Some("Select all shown"), "the phone has more than the list");
    assert_eq!(select_all_text(9, 9, true), None);
    assert_eq!(select_all_text(1, 1, false), None);
}

#[test]
fn errors_read_plainly() {
    assert!(message(&ConduitError::Conflict).contains("already exists"));
    assert!(message(&ConduitError::Remote { status: 403 }).contains("permission"));
}

#[test]
fn the_breakdown_names_real_kinds() {
    let names: Vec<&str> = BREAKDOWN.iter().map(|k| KINDS[*k].label).collect();
    assert_eq!(names, ["Photos", "Videos", "Music", "Documents"]);
    assert_eq!(KINDS[WHATSAPP].cat, MediaCategory::WhatsApp);
}

#[test]
fn place_rows_read_plainly() {
    assert_eq!(place_trail("/DCIM/Camera"), "DCIM › Camera");
    assert_eq!(place_trail("/Download"), "Download");
}

#[test]
fn digits_are_grouped() {
    assert_eq!(group_digits(0), "0");
    assert_eq!(group_digits(4812), "4,812");
    assert_eq!(group_digits(1_234_567), "1,234,567");
    assert_eq!(items_text(1), "1 item");
}

#[test]
fn home_becomes_tilde() {
    assert_eq!(tilde("/home/me/Phone", Some("/home/me")), "~/Phone");
    assert_eq!(tilde("/home/me", Some("/home/me/")), "~");
    assert_eq!(tilde("/home/meadow/Phone", Some("/home/me")), "/home/meadow/Phone");
    assert_eq!(tilde("/mnt/phone", None), "/mnt/phone");
}

#[test]
fn folders_have_names_in_copy() {
    assert_eq!(folder_name("/DCIM/Camera/"), "Camera");
    assert!(folder_name("/").contains("top"));
    assert_eq!(place_trail("/DCIM/Camera"), "DCIM › Camera");
    assert_eq!(place_trail("/"), "All files");
}

#[test]
fn glyphs_follow_mime() {
    let mut f = fi("x", false);
    f.mime = "image/png".into();
    assert_eq!(glyph_name(&f), "image");
    f.mime = "application/pdf".into();
    assert_eq!(glyph_name(&f), "picture_as_pdf");
    f.mime = "application/zip".into();
    assert_eq!(glyph_name(&f), "folder_zip");
    assert_eq!(glyph_name(&fi("d", true)), "folder");
}

#[test]
fn samples_are_labelled() {
    for cat in [MediaCategory::Recent, MediaCategory::Images, MediaCategory::Documents] {
        assert!(demo_media(cat).iter().all(|i| i.name.starts_with("Sample")));
    }
    assert!(demo_transfers().iter().all(|t| t.name.starts_with("Sample")));
}

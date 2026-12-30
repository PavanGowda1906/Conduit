//! Phone files through `ConduitClient` (list / stat / read / upload / download) and through
//! `conduit_fuse::PhoneMount` on top of the same client VFS. File contents are compared, never
//! printed.

use conduit_e2e::*;
use std::path::Path;
use std::time::Duration;

const PHOTO: &[u8] = b"not really a jpeg, but bytes all the same";

fn seeded_phone() -> MockPhone {
    let phone = MockPhone::start().expect("mock phone");
    phone.vfs().put_file("/DCIM/Camera/IMG_0001.jpg", PHOTO).expect("seed photo");
    // Bigger than one read chunk so ranged reads are exercised.
    let big: Vec<u8> = (0..600_000u32).map(|i| (i % 251) as u8).collect();
    phone.vfs().put_file("/Download/big.bin", &big).expect("seed big");
    phone
}

#[test]
fn vfs_list_stat_read_upload_download_via_client() {
    let phone = seeded_phone();
    let client = client_for(&phone);
    connect_active(&client).expect("active");

    let root = block_on_timeout(10, client.vfs_list("/".into(), 0, 100)).expect("in time").expect("list /");
    let names: Vec<&str> = root.entries.iter().map(|e| e.name.as_str()).collect();
    assert!(names.contains(&"DCIM") && names.contains(&"Download"), "root names: {names:?}");
    assert!(root.entries.iter().filter(|e| e.name == "DCIM").all(|e| e.is_dir));
    assert!(!root.has_more);

    let st = block_on_timeout(10, client.vfs_stat("/DCIM/Camera/IMG_0001.jpg".into())).expect("in time").expect("stat");
    assert!(!st.is_dir);
    assert_eq!(st.size, PHOTO.len() as u64);
    assert_eq!(st.name, "IMG_0001.jpg");

    let missing = block_on_timeout(10, client.vfs_stat("/DCIM/nope.jpg".into())).expect("in time");
    assert!(matches!(missing, Err(conduit_ffi::ConduitError::NotFound)));
    // The jail holds: nothing outside shared storage.
    let escaped = block_on_timeout(10, client.vfs_stat("/../../data".into())).expect("in time");
    assert!(escaped.is_err());

    let bytes = block_on_timeout(10, client.vfs_read_file("/DCIM/Camera/IMG_0001.jpg".into(), 1 << 20))
        .expect("in time")
        .expect("read");
    assert!(bytes == PHOTO, "read mismatch");
    let big = block_on_timeout(20, client.vfs_read_file("/Download/big.bin".into(), 1 << 20))
        .expect("in time")
        .expect("read big");
    assert!(Some(big.as_slice()) == phone.vfs().file("/Download/big.bin").as_deref(), "big read mismatch");

    let scratch = ScratchDir::new("files").expect("scratch");
    let local = scratch.0.join("upload.txt");
    let payload: Vec<u8> = (0..300_000u32).map(|i| (i % 97) as u8).collect();
    std::fs::write(&local, &payload).expect("write local");
    let up = block_on_timeout(30, client.vfs_upload_file(local.to_string_lossy().into_owned(), "/Download/upload.txt".into(), false))
        .expect("in time")
        .expect("upload");
    assert_eq!(up.size, payload.len() as u64);
    assert!(phone.vfs().file("/Download/upload.txt").as_deref() == Some(payload.as_slice()), "upload mismatch");
    assert_eq!(phone.vfs().open_writes(), 0, "upload left a write open");

    // No overwrite unless asked.
    let again = block_on_timeout(30, client.vfs_upload_file(local.to_string_lossy().into_owned(), "/Download/upload.txt".into(), false))
        .expect("in time");
    assert!(again.is_err());

    let listed = block_on_timeout(10, client.vfs_list("/Download".into(), 0, 100)).expect("in time").expect("list");
    assert!(listed.entries.iter().any(|e| e.name == "upload.txt"));

    let down = scratch.0.join("down.bin");
    let n = block_on_timeout(30, client.vfs_download_file("/Download/big.bin".into(), down.to_string_lossy().into_owned()))
        .expect("in time")
        .expect("download");
    assert_eq!(n, 600_000);
    let on_disk = std::fs::read(&down).expect("read download");
    assert!(Some(on_disk.as_slice()) == phone.vfs().file("/Download/big.bin").as_deref(), "download mismatch");

    let listed = client.vfs_transfer_history().len();
    assert!(listed > 0);
    // What saves itself is whole too, and in no list.
    let quiet = scratch.0.join("quiet.bin");
    let n = block_on_timeout(30, client.vfs_download_quietly("/Download/big.bin".into(), quiet.to_string_lossy().into_owned()))
        .expect("in time")
        .expect("download");
    assert_eq!(n, 600_000);
    assert!(std::fs::read(&quiet).expect("read download") == on_disk, "download mismatch");
    assert_eq!(client.vfs_transfer_history().len(), listed);
    client.shutdown();
}

/// Why FUSE can't be exercised here, or `None` when it can.
fn fuse_unusable() -> Option<String> {
    if let Err(e) = std::fs::OpenOptions::new().read(true).write(true).open("/dev/fuse") {
        return Some(format!("/dev/fuse is not usable ({:?})", e.kind()));
    }
    let found = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join("fusermount3").is_file()))
        .unwrap_or(false);
    if !found {
        return Some("fusermount3 is not installed".into());
    }
    None
}

fn skip(reason: &str) {
    if std::env::var_os("CONDUIT_E2E_REQUIRE_FUSE").is_some() {
        panic!("FUSE required but unusable: {reason}");
    }
    eprintln!("SKIPPED fuse e2e: {reason}");
}

#[test]
fn fuse_mount_lists_reads_and_writes_through_the_client() {
    if let Some(reason) = fuse_unusable() {
        skip(&reason);
        return;
    }
    let phone = seeded_phone();
    let client = client_for(&phone);
    connect_active(&client).expect("active");

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("fuse runtime");
    let mnt = ScratchDir::new("mnt").expect("mountpoint");
    let staging = ScratchDir::new("staging").expect("staging");
    let config = conduit_fuse::MountConfig { read_only: false, staging_dir: Some(staging.0.clone()) };
    let mount = match conduit_fuse::PhoneMount::mount_with(client.vfs_backend(), rt.handle().clone(), &mnt.0, "E2E Phone", config) {
        Ok(m) => m,
        Err(e) => {
            // Containers and some sandboxes have /dev/fuse but forbid mounting.
            skip(&format!("mount failed: {e}"));
            return;
        }
    };
    let at = mount.mountpoint().to_path_buf();

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| exercise_mount(&phone, &client, &at)));
    let unmounted = mount.unmount();
    if let Err(p) = result {
        std::panic::resume_unwind(p);
    }
    unmounted.expect("unmount");
    assert!(std::fs::read_dir(&mnt.0).map(|d| d.count()).unwrap_or(0) == 0, "mountpoint not empty after unmount");
    client.shutdown();
    rt.shutdown_timeout(Duration::from_secs(2));
}

fn exercise_mount(phone: &MockPhone, client: &conduit_ffi::ConduitClient, at: &Path) {
    {
        // Really a separate file system, not the empty scratch folder underneath.
        use std::os::unix::fs::MetadataExt;
        let parent = at.parent().expect("mount parent");
        let (m, p) = (std::fs::metadata(at).expect("stat mount"), std::fs::metadata(parent).expect("stat parent"));
        assert_ne!(m.dev(), p.dev(), "mountpoint is not mounted");
    }
    let mut names: Vec<String> = std::fs::read_dir(at)
        .expect("readdir root")
        .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
        .collect();
    names.sort();
    assert!(names.contains(&"DCIM".to_owned()) && names.contains(&"Download".to_owned()), "root: {names:?}");

    let photo = at.join("DCIM/Camera/IMG_0001.jpg");
    let meta = std::fs::metadata(&photo).expect("stat photo");
    assert!(meta.is_file());
    assert_eq!(meta.len(), PHOTO.len() as u64);
    assert!(std::fs::read(&photo).expect("read photo") == PHOTO, "fuse read mismatch");

    let big = std::fs::read(at.join("Download/big.bin")).expect("read big");
    assert!(Some(big.as_slice()) == phone.vfs().file("/Download/big.bin").as_deref(), "fuse big read mismatch");

    // A write is staged locally and uploaded on close.
    let note: Vec<u8> = (0..70_000u32).map(|i| (i % 13) as u8).collect();
    std::fs::write(at.join("Download/from-fuse.bin"), &note).expect("write through fuse");
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while phone.vfs().file("/Download/from-fuse.bin").as_deref() != Some(note.as_slice()) && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(phone.vfs().file("/Download/from-fuse.bin").as_deref() == Some(note.as_slice()), "fuse write did not reach the phone");

    // The client sees the same file through the shared cache.
    let st = block_on_timeout(10, client.vfs_stat("/Download/from-fuse.bin".into())).expect("in time").expect("stat via client");
    assert_eq!(st.size, note.len() as u64);

    // mkdir + rename + delete pass through; the storage root stays protected.
    std::fs::create_dir(at.join("Notes")).expect("mkdir");
    assert!(phone.vfs().exists("/Notes"));
    std::fs::rename(at.join("Download/from-fuse.bin"), at.join("Notes/moved.bin")).expect("rename");
    assert!(phone.vfs().exists("/Notes/moved.bin") && !phone.vfs().exists("/Download/from-fuse.bin"));
    std::fs::remove_file(at.join("Notes/moved.bin")).expect("unlink");
    assert!(!phone.vfs().exists("/Notes/moved.bin"));
    assert!(std::fs::remove_dir(at).is_err(), "the mount root must not be removable");
}

//! A picture or files pasted or dropped on the Mirror, PC Mode or an app window, for the app that is open there. The rules
//! and the command for the phone are in `conduit_scrcpy::shell::hand_over`. A pasted picture is never written to a
//! disk; other files go to `Download/Conduit`, where the user finds them if the app wants none.

use crate::embed::{Handed, Session};
use crate::ui::Ctx;
use conduit_ffi::ConduitError;
use conduit_scrcpy::shell::hand_over::{self as rules, Item, Outcome};
use gtk::gdk_pixbuf::Pixbuf;
use std::io::Cursor;
use std::path::PathBuf;
use std::rc::Rc;

const NOT_CONNECTED: (&str, &str) =
    ("Conduit on the phone isn't connected", "Pictures and files go through it. Connect it, then try again.");

/// The session ended in between.
const NOT_SHOWN: (&str, &str) = ("The phone's screen went away", "Nothing was sent. Open it, then try again.");

/// `at`: where on the phone's picture they were dropped, 0 to 1.
pub fn hand_over(ctx: &Ctx, what: Handed, on: &Session, at: Option<(f64, f64)>) {
    let (Some(serial), Some(adb)) = (on.serial(), ctx.adb()) else { return ctx.toasts.note(NOT_SHOWN.0, NOT_SHOWN.1) };
    let display = on.display().map_or(0, |d| d.display_id);
    let what = match what {
        Handed::Files(all) => {
            let (apps, files): (Vec<PathBuf>, Vec<PathBuf>) = all.into_iter().partition(|p| rules::is_app(p));
            crate::ui::apps::install_apks(ctx, apps);
            if files.is_empty() {
                return;
            }
            if files.len() > rules::MAX_FILES {
                let most = format!("At most {} go to an app at a time. Files in Conduit takes any number.", rules::MAX_FILES);
                return ctx.toasts.note("Too many files at once", &most);
            }
            Handed::Files(files)
        }
        picture => picture,
    };
    if !ctx.state.with(|d| d.is_active()) {
        return ctx.toasts.note(NOT_CONNECTED.0, NOT_CONNECTED.1);
    }
    let pc = crate::scrcpy_ui::get(ctx).pcmode.clone();
    let mut window = None;
    if let (Some(d), Some((x, y))) = (pc.display().filter(|d| d.display_id == display), at) {
        let windows = pc.windows();
        window = rules::target(x, y, &windows, d.width, d.height).cloned();
        if window.is_none() {
            // On the desktop itself: no app was meant.
            if let Handed::Files(files) = what {
                crate::features::start(ctx).handoff.send_files(files);
            }
            return;
        }
    }
    match &what {
        Handed::Files(files) if files.len() > 1 => ctx.toast(&format!("Sending {} files", files.len())),
        Handed::Files(files) if !rules::is_picture(&files[0]) => ctx.toast("Sending the file"),
        _ => {}
    }
    let (c, app) = (ctx.clone(), window.as_ref().map(|w| w.package().to_owned()));
    let go = move || {
        let hub = Rc::clone(&c.hub);
        hub.call(
            move |client| async move {
                let picture = match &what {
                    Handed::Picture(bytes) => Some(bytes.clone()),
                    Handed::Files(files) => match &files[..] {
                        [one] if rules::is_picture(one) => tokio::fs::read(one).await.ok(),
                        _ => None,
                    },
                };
                let ready = match picture {
                    Some(bytes) => tokio::task::spawn_blocking(move || for_the_phone(bytes)).await.ok().flatten(),
                    None => None,
                };
                let (item, failure) = match (ready, what) {
                    (Some((mime, bytes)), _) => {
                        client.clip_set_image(mime.into(), bytes).await?;
                        (Item::Picture, None)
                    }
                    (None, Handed::Picture(_)) => return Err(ConduitError::InvalidArgument { reason: "picture".into() }),
                    (None, Handed::Files(files)) => {
                        let (sent, failure) = super::handoff::upload(&client, files).await;
                        (Item::Files(sent), failure)
                    }
                };
                let id = format!("{:x}", super::policy::now_ms());
                let mut outcome = None;
                if let Ok(command) = rules::command(&item, app.as_deref(), display, &id) {
                    let answer = adb.shell(&serial, &command.to_shell_line(), rules::TIMEOUT).await;
                    outcome = answer.ok().and_then(|a| rules::parse(&String::from_utf8_lossy(&a.stdout)));
                }
                Ok((item, outcome, failure))
            },
            move |r| said(&c, r),
        );
    };
    match window {
        // A window that is not in front comes there first.
        Some(w) => {
            let c = ctx.clone();
            pc.focus_then(&w, move |there| if there { go() } else { c.toasts.note(NOT_SHOWN.0, NOT_SHOWN.1) });
        }
        None => go(),
    }
}

fn said(ctx: &Ctx, r: Result<(Item, Option<Outcome>, Option<String>), ConduitError>) {
    let (item, outcome, failure) = match r {
        Ok(r) => r,
        Err(ConduitError::InvalidArgument { .. }) => {
            return ctx.toasts.note("This picture can't be read", "Save it as a file and drop that on the window.")
        }
        Err(_) => return ctx.toasts.note("It didn't reach the phone", "Check that Conduit is connected, then try again."),
    };
    if let Some(why) = failure {
        ctx.toasts.note("Not everything reached the phone", &why);
        if item == Item::Files(Vec::new()) {
            return;
        }
    }
    let name = |package: &str| crate::features::start(ctx).app_windows.label(package);
    if let Some(m) = rules::message(outcome.as_ref(), &item, name) {
        ctx.toasts.note(&m.title, &m.detail);
    }
}

/// A picture as the phone's clipboard takes it: PNG, JPEG or WebP of at most 8 MB. Others are converted, larger ones saved
/// as JPEG, and made smaller if that is not enough.
fn for_the_phone(bytes: Vec<u8>) -> Option<(&'static str, Vec<u8>)> {
    let fits = |b: &[u8]| b.len() <= rules::MAX_PICTURE_BYTES;
    if fits(&bytes) {
        match &bytes[..] {
            [0x89, b'P', b'N', b'G', ..] => return Some(("image/png", bytes)),
            [0xFF, 0xD8, 0xFF, ..] => return Some(("image/jpeg", bytes)),
            [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => return Some(("image/webp", bytes)),
            _ => {}
        }
    }
    let is_tiff = matches!(&bytes[..], [b'I', b'I', b'*', 0, ..] | [b'M', b'M', 0, b'*', ..]);
    let picture = Pixbuf::from_read(Cursor::new(bytes)).ok()?;
    // The way the photo is turned.
    let picture = picture.apply_embedded_orientation().unwrap_or(picture);
    if is_tiff {
        if let Some(png) = picture.save_to_bufferv("png", &[]).ok().filter(|b| fits(b)) {
            return Some(("image/png", png));
        }
    }
    let longest = picture.width().max(picture.height());
    [longest, 4096, 2560].into_iter().filter(|l| *l <= longest).find_map(|l| {
        let part = |side: i32| (i64::from(side) * i64::from(l) / i64::from(longest)).max(1) as i32;
        let smaller = picture.scale_simple(part(picture.width()), part(picture.height()), gtk::gdk_pixbuf::InterpType::Bilinear)?;
        let jpeg = smaller.save_to_bufferv("jpeg", &[("quality", "90")]).ok().filter(|b| fits(b))?;
        Some(("image/jpeg", jpeg))
    })
}

/// A picture of the phone as every program can paste it: a PNG, turned the way the photo was taken. The phone's own word
/// for its kind doesn't count: older ones call a HEIC photo a PNG. `None`: this computer can't read it.
pub(super) fn for_pasting(bytes: Vec<u8>) -> Option<Vec<u8>> {
    if let [0x89, b'P', b'N', b'G', ..] = &bytes[..] {
        return Some(bytes);
    }
    let picture = Pixbuf::from_read(Cursor::new(bytes)).ok()?;
    picture.apply_embedded_orientation().unwrap_or(picture).save_to_bufferv("png", &[]).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::gdk_pixbuf::Colorspace;

    fn picture(width: i32, height: i32, kind: &str) -> Vec<u8> {
        // Noise can't be compressed.
        let mut seed = 1u32;
        let noise: Vec<u8> = (0..width * height * 3)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 24) as u8
            })
            .collect();
        let p = Pixbuf::from_bytes(&gtk::glib::Bytes::from_owned(noise), Colorspace::Rgb, false, 8, width, height, width * 3);
        p.save_to_bufferv(kind, &[]).expect("saved")
    }

    /// `jpeg` as a phone held sideways writes it: the pixels lie, a note says how to turn them.
    fn turned(jpeg: &[u8]) -> Vec<u8> {
        let note = b"\xFF\xE1\0\x22Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        [&jpeg[..2], &note[..], &jpeg[2..]].concat()
    }

    #[test]
    fn a_photo_of_the_phone_becomes_a_png_the_right_way_up() {
        let png = picture(40, 30, "png");
        assert_eq!(for_pasting(png.clone()), Some(png), "a screenshot stays exact");
        let size = |b: Vec<u8>| Pixbuf::from_read(Cursor::new(b)).map(|p| (p.width(), p.height())).expect("picture");
        let jpeg = picture(40, 30, "jpeg");
        assert_eq!(size(for_pasting(jpeg.clone()).expect("png")), (40, 30));
        assert_eq!(size(for_pasting(turned(&jpeg)).expect("png")), (30, 40));
        assert_eq!(for_pasting(b"no picture".to_vec()), None);
    }

    #[test]
    fn pictures_for_the_phone() {
        for (kind, mime) in [("png", "image/png"), ("jpeg", "image/jpeg")] {
            let p = picture(40, 30, kind);
            assert_eq!(for_the_phone(p.clone()), Some((mime, p)), "untouched");
        }
        assert_eq!(for_the_phone(picture(40, 30, "bmp")).unwrap().0, "image/jpeg");
        assert_eq!(for_the_phone(b"no picture".to_vec()), None);
        let large = picture(2000, 1600, "png");
        assert!(large.len() > rules::MAX_PICTURE_BYTES);
        let (mime, small) = for_the_phone(large).unwrap();
        assert!(mime == "image/jpeg" && small.len() <= rules::MAX_PICTURE_BYTES);
    }
}

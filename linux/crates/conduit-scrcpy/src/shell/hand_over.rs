//! Files and pictures from this computer for the app that is open in the Mirror, PC Mode or an app window: Conduit brings
//! them to the phone, and one command there has the open app take them: a picture by the phone's own Paste,
//! everything else, and a picture the app did not take, on the app's own "send to" page (`GiveActivity` in the phone
//! app). Port of `Helpers/HandOver.swift`.

use std::path::Path;

use super::{display_arg, names, ShellCommand, ShellError};
use crate::tasks::{PhoneTask, TaskActivityType};

pub const MAX_FILES: usize = 50;
/// The most the phone takes on its clipboard.
pub const MAX_PICTURE_BYTES: usize = 8 * 1024 * 1024;
/// Where files go on the phone. The phone app hands out nothing else.
pub const FOLDER: &str = "/Download/Conduit/";
/// Longer than everything the command waits for on a slow phone.
pub const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    /// The picture that was just put on the phone's clipboard.
    Picture,
    /// Phone paths below [`FOLDER`].
    Files(Vec<String>),
}

/// What became of it, with the app it was for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The open app took the picture.
    Taken(String),
    /// The app asks on its own page whom to send it to.
    Opened(String),
    /// The app has no such page.
    Refused(String),
    Failed(String),
    /// A second copy of the app, or one in a work profile: Conduit reaches only the user's own.
    OtherProfile(String),
    /// The home screen, the lock screen or the shade is in front.
    NoApp,
    PhoneAppTooOld,
}

/// The last line of [`command`].
pub fn parse(output: &str) -> Option<Outcome> {
    let words: Vec<&str> = output.lines().rfind(|l| !l.trim().is_empty())?.split_whitespace().collect();
    match words[..] {
        ["NOAPP"] => Some(Outcome::NoApp),
        ["OLD"] => Some(Outcome::PhoneAppTooOld),
        ["TOOK", app] => Some(Outcome::Taken(app.into())),
        ["OPENED", app] => Some(Outcome::Opened(app.into())),
        ["NONE", app] => Some(Outcome::Refused(app.into())),
        ["FAILED", app] => Some(Outcome::Failed(app.into())),
        ["OTHER", app] => Some(Outcome::OtherProfile(app.into())),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub title: String,
    pub detail: String,
}

/// What to say about it; `None` when the phone's own screen shows it. `app` gives an app's name.
pub fn message(outcome: Option<&Outcome>, item: &Item, app: impl Fn(&str) -> String) -> Option<Message> {
    let copied = "The picture is on the phone's clipboard.";
    let (there, is_file) = match item {
        Item::Picture => (copied, false),
        Item::Files(paths) if paths.len() == 1 => ("The file is on the phone, in Download/Conduit.", true),
        Item::Files(_) => ("The files are on the phone, in Download/Conduit.", true),
    };
    let (title, more) = match outcome {
        Some(Outcome::Taken(_) | Outcome::Opened(_)) => return None,
        Some(Outcome::Refused(name)) if is_file => (format!("{} doesn't take this kind of file", app(name)), ""),
        Some(Outcome::Refused(name)) => (format!("{} didn't take the picture", app(name)), " Hold a text field there and choose Paste."),
        Some(Outcome::OtherProfile(name)) => {
            (format!("Conduit can't hand it to this copy of {}", app(name)), " Only the phone's first copy of an app can be reached.")
        }
        Some(Outcome::NoApp) if is_file => ("Saved on the phone".into(), " Open an app first to send it from there."),
        Some(Outcome::NoApp) => ("No app is open on the phone".into(), " Open a chat or a note there, then try again."),
        Some(Outcome::PhoneAppTooOld) => ("Update Conduit on the phone".into(), " This version can't pass it on to an app."),
        Some(Outcome::Failed(_)) | None => ("The phone didn't pass it on".into(), ""),
    };
    Some(Message { title, detail: format!("{there}{more}") })
}

/// The window under a drop at `x`, `y` (0 to 1): the topmost one there. `windows` may come in any order.
pub fn target(x: f64, y: f64, windows: &[PhoneTask], width: u32, height: u32) -> Option<&PhoneTask> {
    let (px, py) = ((x * f64::from(width)) as i32, (y * f64::from(height)) as i32);
    windows
        .iter()
        .filter(|w| w.is_visible && w.root_activity_type != Some(TaskActivityType::Home))
        .filter(|w| (w.bounds.left..w.bounds.right).contains(&px) && (w.bounds.top..w.bounds.bottom).contains(&py))
        .min_by_key(|w| w.z_order)
}

fn has_ending(path: &Path, endings: &[&str]) -> bool {
    path.extension().is_some_and(|e| endings.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Picture files that are pasted as a picture rather than sent as a file.
pub fn is_picture(path: &Path) -> bool {
    has_ending(path, &["png", "jpg", "jpeg", "heic", "heif", "webp", "tif", "tiff"])
}

pub fn is_app(path: &Path) -> bool {
    has_ending(path, &["apk"])
}

/// Has the app in front on `display` take `item`, and prints one line for [`parse`]. `app`: the one that was meant; when
/// another is in front, only that one's "send to" page is opened. `id` tells the answers of two requests apart. File
/// names go as Base64: none of them ever meets the phone's shell.
pub fn command(item: &Item, app: Option<&str>, display: u32, id: &str) -> Result<ShellCommand, ShellError> {
    let display = display_arg(display)?;
    if id.is_empty() || id.len() > 40 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err(ShellError::InvalidArgument("id"));
    }
    if app.is_some_and(|a| !names::is_valid_package(a)) {
        return Err(ShellError::InvalidArgument("package"));
    }
    let what = match item {
        Item::Picture => "picture".to_owned(),
        Item::Files(paths) => {
            if !(1..=MAX_FILES).contains(&paths.len()) || paths.iter().any(|p| !p.starts_with(FOLDER) || p.contains('\0')) {
                return Err(ShellError::InvalidArgument("path"));
            }
            paths.iter().map(|p| base64(p.as_bytes())).collect::<Vec<_>>().join(",")
        }
    };
    let words = ["set", "--", &display, app.unwrap_or("-"), id, &what];
    Ok(ShellCommand::words(words).then(ShellCommand::raw(SCRIPT)))
}

/// `$1` display, `$2` app or `-`, `$3` id, `$4` `picture` or the files. The same as in `HandOver.swift`.
const SCRIPT: &str = concat!(
    "D=$1; T=$2; I=$3; L=$4; X=; S=; [ $D = 0 ] || S=\"--display $D\"; ",
    "W=displays; K=\"-d $D\"; [ \"$(getprop ro.build.version.sdk)\" -ge 29 ] || { W=windows; K=; }; ",
    // The user and the package of the app in front on that display, also while its window is only just opening
    // or shows a menu. None when the lock screen or the shade has the focus: their windows name no app.
    "set -- $(dumpsys window $W </dev/null 2>/dev/null | grep -E '^ *Display: mDisplayId=|mCurrentFocus=|mFocusedApp=' | ",
    "{ d=; [ $D = 0 ] && d=1; f=; a=; while read -r l; do case \"$l\" in (\"Display: mDisplayId=$D\"|\"Display: mDisplayId=$D \"*) d=1;; ",
    "(\"Display: \"*) d=;; (mCurrentFocus=*) [ \"$d\" ] && f=$l;; (mFocusedApp=*) [ \"$d\" ] && a=$l;; esac; done; ",
    "case \"$f\" in (*/*|*Popup*|*=null*|'') f=$a;; esac; u=; for w in $f; do w=${w%%\\}*}; case $w in (u[0-9]*) u=$w;; ",
    "(*/*) echo \"$u ${w%%/*}\"; break;; esac; done; }); U=$1; P=$2; ",
    "[ $T = - ] || { [ \"$P\" = $T ] || { U=u0; X=1; }; P=$T; }; ",
    // Conduit's own window there is PC Mode's desktop; its "send to" page would send the file back.
    "case \"$P\" in (''|com.conduit.companion) echo NOAPP; exit 0;; esac; ",
    // The phone's own Paste. The phone app sees whether this app then opened the picture.
    "if [ $L = picture ]; then L=; if [ -z \"$X\" ]; then read -r n r </proc/uptime; input $K keyevent 279; ",
    "case \"$(content query --uri \"content://com.conduit.companion.state/pasted?by=$P&since=${n%.*}${n#*.}0\" 2>/dev/null)\" in ",
    "(*pasted=yes*) echo \"TOOK $P\"; exit 0;; (*pasted=no*) ;; (*) echo OLD; exit 0;; esac; fi; else L=\"--esa paths $L\"; fi; ",
    "[ \"$U\" = u0 ] || [ \"$U\" = \"u$(am get-current-user)\" ] || { echo \"OTHER $P\"; exit 0; }; ",
    "am start $S -n com.conduit.companion/.GiveActivity --es id $I --es to $P $L >/dev/null 2>&1; ",
    "case \"$(content query --uri \"content://com.conduit.companion.state/given?id=$I\" 2>/dev/null)\" in (*given=opened*) echo \"OPENED $P\";; ",
    // A home screen has no such page: no app is open then.
    "(*given=none*) case \"$(cmd package resolve-activity --brief -a android.intent.action.MAIN -c android.intent.category.HOME 2>/dev/null)\" in ",
    "(*\"$P/\"*) echo NOAPP;; (*) echo \"NONE $P\";; esac;; (*given=*) echo \"FAILED $P\";; (*) echo OLD;; esac; exit 0",
);

/// URL-safe, without padding.
fn base64(bytes: &[u8]) -> String {
    const SIGNS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for three in bytes.chunks(3) {
        let bits = three.iter().fold(0, |sum, b| sum << 8 | u32::from(*b)) << (8 * (3 - three.len()));
        out.extend((0..=three.len()).map(|i| char::from(SIGNS[(bits >> (18 - 6 * i)) as usize & 63])));
    }
    out
}

/// `HandOverTests.swift` has the same tests.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks::PixelRect;

    fn files(paths: &[&str]) -> Item {
        Item::Files(paths.iter().map(|p| (*p).to_owned()).collect())
    }

    #[test]
    fn base64_of_every_length() {
        for (plain, coded) in [("", ""), ("a", "YQ"), ("ab", "YWI"), ("abc", "YWJj"), ("abcd", "YWJjZA"), ("\u{3fb}\u{fffd}~?>", "z7vvv71-Pz4")] {
            assert_eq!(base64(plain.as_bytes()), coded);
        }
    }

    #[test]
    fn the_command() {
        let odd = "/Download/Conduit/it's 100% \"ok\"; rm -rf $HOME `x` \u{1F600}.pdf";
        let line = command(&files(&[odd, "/Download/Conduit/b.png"]), None, 7, "A-1").unwrap().render();
        let (words, script) = line.split_once(" ; ").unwrap();
        assert_eq!(script, SCRIPT);
        let list = words.strip_prefix("set -- 7 - A-1 ").unwrap();
        assert!(list.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_,".contains(&b)), "no file name in the shell");
        assert_eq!(list.split(',').count(), 2);
        let line = command(&Item::Picture, Some("com.whatsapp"), 0, "a").unwrap().render();
        assert!(line.starts_with("set -- 0 com.whatsapp a picture ; "));
    }

    #[test]
    fn the_command_refuses() {
        assert!(command(&Item::Picture, Some("a.b; reboot"), 0, "a").is_err());
        for id in ["", "a b", "$(x)", &"a".repeat(41)] {
            assert!(command(&Item::Picture, None, 0, id).is_err());
        }
        for paths in [vec![], vec!["/DCIM/a.jpg"], vec!["/Download/Conduit/a"; 51]] {
            assert!(command(&files(&paths), None, 0, "a").is_err());
        }
    }

    #[test]
    fn what_the_phone_answers() {
        assert_eq!(parse("TOOK com.whatsapp\r\n"), Some(Outcome::Taken("com.whatsapp".into())));
        assert_eq!(parse("warning\nOPENED a.b\n\n"), Some(Outcome::Opened("a.b".into())));
        assert_eq!(parse("NONE a.b"), Some(Outcome::Refused("a.b".into())));
        assert_eq!(parse("OTHER a.b"), Some(Outcome::OtherProfile("a.b".into())));
        assert_eq!((parse("NOAPP"), parse("OLD")), (Some(Outcome::NoApp), Some(Outcome::PhoneAppTooOld)));
        assert_eq!((parse(""), parse("sh: inaccessible")), (None, None));
    }

    #[test]
    fn what_is_said() {
        let one = files(&["/Download/Conduit/a.pdf"]);
        let app = |_: &str| "Chrome".to_owned();
        assert_eq!(message(Some(&Outcome::Taken("a.b".into())), &Item::Picture, app), None);
        assert_eq!(message(Some(&Outcome::Opened("a.b".into())), &one, app), None);
        assert_eq!(message(Some(&Outcome::Refused("a.b".into())), &one, app).unwrap().title, "Chrome doesn't take this kind of file");
        // A file is never lost without a word about where it is.
        let rest = [Outcome::Refused("a.b".into()), Outcome::Failed("a.b".into()), Outcome::OtherProfile("a.b".into()), Outcome::NoApp, Outcome::PhoneAppTooOld];
        for outcome in rest.iter().map(Some).chain([None]) {
            assert!(message(outcome, &one, app).unwrap().detail.contains("Download/Conduit"));
            assert!(message(outcome, &Item::Picture, app).unwrap().detail.contains("clipboard"));
        }
    }

    #[test]
    fn the_window_under_a_drop() {
        let task = |id: u32, (left, top, right, bottom), z_order, is_visible, home: bool| PhoneTask {
            task_id: id,
            root_task_id: id,
            display_id: 2,
            component: format!("a.b{id}/.C"),
            bounds: PixelRect { left, top, right, bottom },
            is_visible,
            z_order,
            windowing_mode: None,
            root_activity_type: home.then_some(TaskActivityType::Home),
        };
        let windows = [
            task(1, (0, 0, 1000, 1000), 9, true, true),
            task(2, (100, 100, 600, 600), 2, true, false),
            task(3, (300, 300, 900, 900), 1, true, false),
            task(4, (0, 0, 1000, 1000), 0, false, false),
        ];
        let under = |x, y| target(x, y, &windows, 1000, 1000).map(|w| w.task_id);
        assert_eq!((under(0.4, 0.4), under(0.2, 0.2), under(0.05, 0.05)), (Some(3), Some(2), None));
    }

    #[test]
    fn kinds_of_files() {
        assert!(is_picture(Path::new("a.PNG")) && is_picture(Path::new("a.heic")) && !is_picture(Path::new("a.pdf")));
        assert!(is_app(Path::new("x.APK")) && !is_app(Path::new("apk")));
    }
}

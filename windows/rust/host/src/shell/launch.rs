//! What a second start of Conduit may ask the running one to do. Any program of this user can send it, so only the
//! forms below get through; above all no `conduit://pair` link, which holds a pairing secret.

use super::Signal;

/// Marks our own `WM_COPYDATA` (`windows/runner/main.cpp` sends the same).
pub const COPY_TAG: usize = 0x434E_4454;
/// A command line has at most 32767 UTF-16 units.
const MAX_BYTES: usize = 128 * 1024;
const MAX_ARGS: usize = 1000;
const SEND_TO: &str = "--send-to";

/// "home", "settings": what can be opened by name.
fn section(s: &str) -> bool {
    (1..=32).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

/// The arguments of a second start, NUL-separated UTF-8.
pub fn received(data: &[u8]) -> Vec<Signal> {
    if data.len() > MAX_BYTES {
        return Vec::new();
    }
    let args: Vec<&str> = data.split(|b| *b == 0).filter_map(|a| std::str::from_utf8(a).ok()).filter(|a| !a.is_empty()).take(MAX_ARGS).collect();
    signals(&args)
}

/// "C:\a b.txt", "\\server\share\x". Not a device, nothing relative. Only looks at the text: nothing is opened yet.
fn full_path(s: &str) -> bool {
    let b = s.as_bytes();
    let drive = b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/');
    let share = s.strip_prefix(r"\\").is_some_and(|r| !r.starts_with(['.', '?', '\\', '/']) && r.contains('\\'));
    (drive || share) && !s.chars().any(char::is_control)
}

/// Everything after `--send-to` is a path, whatever it looks like.
pub fn signals(args: &[&str]) -> Vec<Signal> {
    let (args, files) = match args.iter().position(|a| *a == SEND_TO) {
        Some(i) => (&args[..i], &args[i + 1..]),
        None => (args, &[][..]),
    };
    let files: Vec<String> = files.iter().filter(|f| full_path(f)).map(|f| (*f).to_owned()).collect();
    let files = (!files.is_empty()).then_some(Signal::Files(files));
    let tasks = args.iter().filter_map(|a| a.strip_prefix("--task=")).filter(|t| section(t)).map(|t| Signal::Task(t.to_owned()));
    let links = args.iter().filter(|a| a.strip_prefix("conduit://open/").is_some_and(section)).map(|a| Signal::Link((*a).to_owned()));
    let known: Vec<String> = args.iter().filter(|a| a.strip_prefix("--open=").is_some_and(section)).map(|a| (*a).to_owned()).collect();
    links.chain([Signal::Launch(known)]).chain(tasks).chain(files).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_requests_get_through() {
        let got = received(b"--open=settings\0conduit://open/alerts\0conduit://pair?tok=x\0C:\\x.exe\0--open=../x\0conduit://open/a/b\0\xff\0");
        assert_eq!(got, [Signal::Link("conduit://open/alerts".into()), Signal::Launch(vec!["--open=settings".into()])]);
        assert_eq!(received(b""), [Signal::Launch(vec![])], "started again with nothing to say: the window comes forward");
        assert!(received(&vec![b'a'; MAX_BYTES + 1]).is_empty());
        assert_eq!(received(b"--task=mirror.start\0--task=a b\0")[1..], [Signal::Task("mirror.start".into())]);
    }

    #[test]
    fn files_from_explorer_are_whole_paths() {
        let sent = ["--task=x", "--send-to", r"C:\Größe 1\a b.txt", r"\\nas\share\x.pdf", "--open=settings", "x.txt", r"C:x", r"\\.\pipe\x", r"\\?\C:\x", "C:\\a\nb", "conduit://open/files"];
        let files = Signal::Files(vec![r"C:\Größe 1\a b.txt".into(), r"\\nas\share\x.pdf".into()]);
        assert_eq!(signals(&sent), [Signal::Launch(vec![]), Signal::Task("x".into()), files]);
        assert_eq!(signals(&["--send-to"]), [Signal::Launch(vec![])]);
    }
}

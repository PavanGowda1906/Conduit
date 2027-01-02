//! The command line. Secrets have no place on it (other programs can read it): links and clipboard text come from the input.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Help(Option<&'static Entry>),
    Version,
    Status,
    Devices,
    Pair,
    Send { files: Vec<String>, to: String },
    Ls { path: String },
    Get { from: String, to: Option<String>, force: bool },
    Rm { path: String, recursive: bool, yes: bool },
    ClipGet,
    ClipSet,
    Mirror { record: bool },
    Doctor,
    Diagnostics,
    /// For the uninstaller.
    Cleanup { data: bool },
}

#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: &'static str,
    pub usage: &'static str,
    pub about: &'static str,
}

pub const INBOX: &str = "/sdcard/Download/Conduit";

pub const ENTRIES: &[Entry] = &[
    Entry { name: "status", usage: "status [--json]", about: "Connects and says how: cable or Wi-Fi, and the phone's app version." },
    Entry { name: "devices", usage: "devices [--json]", about: "Phones on the USB cable, and whether Conduit is on them." },
    Entry { name: "pair", usage: "pair", about: "Pairs with a phone. Asks for the link from Conduit > Connect > \"Pair with a code\" on the phone." },
    Entry { name: "send", usage: "send <file>... [--to <folder on the phone>]", about: "Copies files to the phone, to Download/Conduit unless told otherwise." },
    Entry { name: "ls", usage: "ls [<folder on the phone>] [--json]", about: "Lists a folder; /sdcard without one." },
    Entry { name: "get", usage: "get <file on the phone> [<file or folder here>] [--force]", about: "Copies a file from the phone. --force replaces the one here." },
    Entry { name: "rm", usage: "rm <path on the phone> [--recursive] [--yes]", about: "Deletes on the phone, for good. Asks first, unless --yes." },
    Entry { name: "clip", usage: "clip get | clip set", about: "Prints the phone's clipboard; puts text from the input there." },
    Entry { name: "mirror", usage: "mirror [--record]", about: "Shows the phone's screen (USB cable). --record saves it in Videos\\Conduit." },
    Entry { name: "doctor", usage: "doctor [--json]", about: "Checks this PC: adb, scrcpy, pairings, Bluetooth, Windows Hello." },
    Entry { name: "diagnostics", usage: "diagnostics", about: "The same as text to pass on. Names no phone, address or folder." },
    Entry { name: "cleanup", usage: "cleanup [--data]", about: "Takes Conduit out of sign-in, Send to and the taskbar. --data also forgets phones and settings." },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub command: Command,
    pub json: bool,
}

pub fn parse(args: &[String]) -> Result<Parsed, String> {
    let Some((name, rest)) = args.split_first() else { return Ok(Parsed { command: Command::Help(None), json: false }) };
    match name.as_str() {
        "help" | "--help" | "-h" => {
            let about = rest.first().map(|n| entry(n)).transpose()?;
            return Ok(Parsed { command: Command::Help(about), json: false });
        }
        "--version" | "-V" => return Ok(Parsed { command: Command::Version, json: false }),
        _ => {}
    }
    let e = entry(name)?;
    let (mut words, mut flags, mut to, mut only_words) = (Vec::new(), Vec::new(), None, false);
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            _ if only_words => words.push(a.clone()),
            "--" => only_words = true,
            "--help" | "-h" => return Ok(Parsed { command: Command::Help(Some(e)), json: false }),
            "--to" if e.name == "send" => to = Some(it.next().ok_or("--to needs a folder")?.clone()),
            f if f.starts_with('-') && f.len() > 1 => {
                let known = match e.name {
                    "status" | "devices" | "ls" | "doctor" => &["--json"][..],
                    "get" => &["--force"],
                    "rm" => &["--recursive", "--yes"],
                    "mirror" => &["--record"],
                    "cleanup" => &["--data"],
                    _ => &[],
                };
                if !known.contains(&f) {
                    return Err(format!("{} has no {f}", e.name));
                }
                flags.push(f.to_owned());
            }
            _ => words.push(a.clone()),
        }
    }
    let flag = |f: &str| flags.iter().any(|x| x == f);
    let (least, most) = match e.name {
        "send" => (1, usize::MAX),
        "ls" => (0, 1),
        "get" => (1, 2),
        "rm" | "clip" => (1, 1),
        _ => (0, 0),
    };
    if words.len() < least || words.len() > most {
        return Err(format!("usage: conduit-cli {}", e.usage));
    }
    let mut words = words.into_iter();
    let mut next = || words.next().unwrap_or_default();
    let command = match e.name {
        "status" => Command::Status,
        "devices" => Command::Devices,
        "pair" => Command::Pair,
        "send" => Command::Send { files: words.collect(), to: to.unwrap_or_else(|| INBOX.into()) },
        "ls" => Command::Ls { path: Some(next()).filter(|p| !p.is_empty()).unwrap_or_else(|| "/sdcard".into()) },
        "get" => Command::Get { from: next(), to: Some(next()).filter(|t| !t.is_empty()), force: flag("--force") },
        "rm" => Command::Rm { path: next(), recursive: flag("--recursive"), yes: flag("--yes") },
        "clip" => match next().as_str() {
            "get" => Command::ClipGet,
            "set" => Command::ClipSet,
            _ => return Err(format!("usage: conduit-cli {}", e.usage)),
        },
        "mirror" => Command::Mirror { record: flag("--record") },
        "doctor" => Command::Doctor,
        "diagnostics" => Command::Diagnostics,
        _ => Command::Cleanup { data: flag("--data") },
    };
    Ok(Parsed { command, json: flag("--json") })
}

fn entry(name: &str) -> Result<&'static Entry, String> {
    ENTRIES.iter().find(|e| e.name == name).ok_or_else(|| format!("no command \"{}\"", super::shown(name)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(line: &[&str]) -> Result<Command, String> {
        parse(&line.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>()).map(|p| p.command)
    }

    #[test]
    fn commands() {
        assert_eq!(p(&[]), Ok(Command::Help(None)));
        assert!(matches!(p(&["ls", "--help"]), Ok(Command::Help(Some(e))) if e.name == "ls"));
        assert_eq!(p(&["ls"]), Ok(Command::Ls { path: "/sdcard".into() }));
        assert_eq!(p(&["send", "a b", "--to", "/sdcard/x", "c"]), Ok(Command::Send { files: vec!["a b".into(), "c".into()], to: "/sdcard/x".into() }));
        assert_eq!(p(&["send", "--", "--to"]), Ok(Command::Send { files: vec!["--to".into()], to: INBOX.into() }));
        assert_eq!(p(&["rm", "/sdcard/a", "--yes"]), Ok(Command::Rm { path: "/sdcard/a".into(), recursive: false, yes: true }));
        assert_eq!(p(&["clip", "get"]), Ok(Command::ClipGet));
        assert!(parse(&["status".into(), "--json".into()]).is_ok_and(|p| p.json));
    }

    #[test]
    fn mistakes() {
        for line in [&["nope"][..], &["send"], &["send", "x", "--to"], &["get"], &["get", "a", "b", "c"], &["clip", "steal"], &["clip", "set", "text"], &["status", "--yes"], &["pair", "conduit://pair?x"], &["pair", "--json"]] {
            assert!(p(line).is_err(), "{line:?}");
        }
    }

    #[test]
    fn every_command_can_be_parsed_and_is_in_the_readme() {
        let readme = include_str!("../../../README.md");
        for e in ENTRIES {
            assert!(!matches!(p(&[e.name, "x"]), Err(m) if m.starts_with("no command")), "{}", e.name);
            assert!(readme.contains(&format!("`{}", e.name)), "{} is missing in README.md", e.name);
        }
    }
}

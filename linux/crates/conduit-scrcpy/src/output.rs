//! scrcpy's stdout / stderr: line splitting, the failure summary and the `New display` line
//! (port of Helpers/ScrcpyOutput.swift and `VirtualDisplayInfo` from Helpers/PhoneTasks.swift).
//!
//! scrcpy logs device and codec state only, never phone content; even so nothing here is written
//! to disk or to the log: lines are scanned and dropped, and only a short in-memory tail explains
//! a failed launch.

/// Splits a byte stream into lines. Holds at most [`LineScanner::MAX_LINE_BYTES`] of a partial
/// line; longer lines are dropped whole.
#[derive(Debug, Default, Clone)]
pub struct LineScanner {
    pending: Vec<u8>,
    discarding: bool,
}

impl LineScanner {
    pub const MAX_LINE_BYTES: usize = 1024;

    pub fn new() -> LineScanner {
        LineScanner::default()
    }

    /// Complete lines in `chunk` (CR and LF stripped). A trailing partial line waits for the next chunk.
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<String> {
        let mut lines = Vec::new();
        for &byte in chunk {
            if byte == b'\n' {
                if !self.discarding {
                    if self.pending.last() == Some(&b'\r') {
                        self.pending.pop();
                    }
                    lines.push(String::from_utf8_lossy(&self.pending).into_owned());
                }
                self.pending.clear();
                self.discarding = false;
            } else if !self.discarding {
                self.pending.push(byte);
                if self.pending.len() > Self::MAX_LINE_BYTES {
                    self.pending.clear();
                    self.discarding = true;
                }
            }
        }
        lines
    }
}

/// Icon warnings some scrcpy builds print at every start.
pub fn is_noise(line: &str) -> bool {
    line.contains("Could not open icon image")
        || (line.contains("Could not load") && line.ends_with("icon"))
}

/// The phone lets adb show its screen but not click or type on it: a switch of its maker is off.
pub fn refuses_input(line: &str) -> bool {
    line.starts_with("[server] ERROR: ") && line.contains("INJECT_EVENTS permission")
}

/// Said once for a window. The switches are Xiaomi's and ColorOS'; other makers have none. Xiaomi's counts after a restart.
pub const INPUT_REFUSED: (&str, &str) = (
    "The phone doesn't take clicks from here",
    "Switch on USB debugging (Security settings) or Disable permission monitoring in its Developer options, then restart the phone.",
);

/// Last `ERROR` line if any, otherwise the last non-empty line; icon noise ignored; at most 200
/// characters.
pub fn summary(text: &str) -> Option<String> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !is_noise(l))
        .collect();
    let pick = lines
        .iter()
        .rev()
        .find(|l| l.starts_with("ERROR"))
        .or_else(|| lines.last())?;
    Some(pick.chars().take(200).collect())
}

/// Keeps the last few KiB of stderr to explain a failed launch. In memory only.
#[derive(Debug, Default, Clone)]
pub struct OutputTail {
    data: Vec<u8>,
}

impl OutputTail {
    pub const LIMIT: usize = 4096;

    pub fn append(&mut self, chunk: &[u8]) {
        self.data.extend_from_slice(chunk);
        if self.data.len() > Self::LIMIT {
            let cut = self.data.len() - Self::LIMIT;
            self.data.drain(..cut);
        }
    }

    pub fn summary(&self) -> Option<String> {
        summary(&String::from_utf8_lossy(&self.data))
    }
}

/// `[server] INFO: New display: 1920x1080/160 (id=37)`, printed by the scrcpy server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VirtualDisplayInfo {
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
    pub display_id: u32,
}

impl VirtualDisplayInfo {
    pub fn parse(line: &str) -> Option<VirtualDisplayInfo> {
        let start = line.find("New display: ")?;
        let rest = &line[start + "New display: ".len()..];
        let x = rest.find('x')?;
        let slash = rest.find('/')?;
        let open = rest.find(" (id=")?;
        let close = rest.find(')')?;
        if !(x < slash && slash < open && open + " (id=".len() <= close) {
            return None;
        }
        let w: u32 = rest[..x].parse().ok()?;
        let h: u32 = rest[x + 1..slash].parse().ok()?;
        let dpi: u32 = rest[slash + 1..open].parse().ok()?;
        let id: u32 = rest[open + " (id=".len()..close].parse().ok()?;
        if !(1..=16_384).contains(&w)
            || !(1..=16_384).contains(&h)
            || !(1..=2_000).contains(&dpi)
            || id == 0
        {
            return None;
        }
        Some(VirtualDisplayInfo {
            width: w,
            height: h,
            dpi,
            display_id: id,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phone_that_refuses_clicks_is_heard() {
        // As scrcpy's server says it on a Xiaomi phone.
        assert!(refuses_input(
            "[server] ERROR: Injecting input events requires the caller (or the source of the instrumentation, if any) \
             to have the INJECT_EVENTS permission."
        ));
        assert!(!refuses_input("[server] ERROR: Could not invoke method"));
    }

    #[test]
    fn scanner_splits_and_caps() {
        let mut s = LineScanner::new();
        assert_eq!(s.feed(b"a\r\nb"), ["a"]);
        assert_eq!(s.feed(b"c\n"), ["bc"]);
        let long = vec![b'x'; 2000];
        assert!(s.feed(&long).is_empty());
        assert_eq!(s.feed(b"tail\nnext\n"), ["next"]);
    }

    #[test]
    fn summaries() {
        let text =
            "INFO: start\nWARN: Could not open icon image\nERROR: Device disconnected\nINFO: bye\n";
        assert_eq!(summary(text).as_deref(), Some("ERROR: Device disconnected"));
        assert_eq!(
            summary("INFO: a\n\nINFO: b  \n").as_deref(),
            Some("INFO: b")
        );
        assert_eq!(summary("WARN: Could not load disconnected icon\n"), None);
        let mut tail = OutputTail::default();
        tail.append(&vec![b'y'; 5000]);
        tail.append(b"\nERROR: x\n");
        assert_eq!(tail.summary().as_deref(), Some("ERROR: x"));
    }

    #[test]
    fn display_line() {
        let info = VirtualDisplayInfo::parse("[server] INFO: New display: 1920x1080/160 (id=37)");
        assert_eq!(
            info,
            Some(VirtualDisplayInfo {
                width: 1920,
                height: 1080,
                dpi: 160,
                display_id: 37
            })
        );
        assert_eq!(
            VirtualDisplayInfo::parse("New display: 1920x1080/160 (id=0)"),
            None
        );
        assert_eq!(
            VirtualDisplayInfo::parse("New display: 1920x1080 (id=3)"),
            None
        );
        assert_eq!(VirtualDisplayInfo::parse("INFO: Renderer: opengl"), None);
    }
}

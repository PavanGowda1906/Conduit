//! File names chosen by the phone, made safe for Windows (SECURITY-WINDOWS 1.1 and 1.5).
//!
//! The same rules as `windowsSafeFileName` in `lib/app/windows_safety.dart`; change both together,
//! the tests on both sides use the same examples.

const MAX_UTF16: usize = 180;

fn forbidden(c: char) -> bool {
    c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '\u{202E}')
}

/// Leading dots hide files; Windows drops trailing dots and spaces, which changes the extension.
fn trim_ends(s: &str) -> &str {
    s.trim_matches(|c| c == '.' || c == ' ')
}

fn is_reserved(base: &str) -> bool {
    let b = base.to_lowercase();
    if matches!(b.as_str(), "con" | "prn" | "aux" | "nul" | "conin$" | "conout$") {
        return true;
    }
    let Some(rest) = b.strip_prefix("com").or_else(|| b.strip_prefix("lpt")) else { return false };
    let mut chars = rest.chars();
    matches!((chars.next(), chars.next()), (Some('0'..='9' | '¹' | '²' | '³'), None))
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// One safe path component: the last segment only, nothing Windows forbids or reinterprets, no
/// reserved device name, at most 180 UTF-16 units. `fallback` when nothing is left.
pub fn safe_file_name(raw: &str, fallback: &str) -> String {
    let segment = raw.rsplit(['/', '\\']).find(|s| !s.is_empty()).unwrap_or("");
    let kept: String = segment.chars().filter(|c| !forbidden(*c)).collect();
    let mut name = trim_ends(&kept).to_string();
    if name.is_empty() {
        return fallback.to_string();
    }
    if is_reserved(name.split('.').next().unwrap_or("").trim_end()) {
        name.insert(0, '_');
    }
    if utf16_len(&name) > MAX_UTF16 {
        let ext = match name.rfind('.') {
            Some(i) if i > 0 && utf16_len(&name[i..]) <= 16 => name[i..].to_string(),
            _ => String::new(),
        };
        let mut room = MAX_UTF16 - utf16_len(&ext);
        let head: String = name
            .chars()
            .take_while(|c| {
                let fits = c.len_utf16() <= room;
                room = room.saturating_sub(c.len_utf16());
                fits
            })
            .collect();
        name = format!("{}{ext}", trim_ends(&head));
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    fn safe(raw: &str) -> String {
        safe_file_name(raw, "Shared File")
    }

    /// The examples of `test/windows_safety_test.dart`.
    #[test]
    fn matches_the_dart_rules() {
        for (raw, want) in [
            ("Holiday photo.jpg", "Holiday photo.jpg"),
            ("report-v2.final.pdf", "report-v2.final.pdf"),
            ("invoice.pdf.exe.", "invoice.pdf.exe"),
            ("setup.exe . . ", "setup.exe"),
            ("notes.txt   ", "notes.txt"),
            ("run.exe::$DATA", "run.exe$DATA"),
            ("a<b>c:\"d|e?f*.txt", "abcdef.txt"),
            ("photo\u{202E}gpj.exe", "photogpj.exe"),
            ("tab\there.txt", "tabhere.txt"),
            (r"..\..\Windows\System32\evil.dll", "evil.dll"),
            ("../../.ssh/authorized_keys", "authorized_keys"),
            (r"C:\Users\x\Desktop\a.png", "a.png"),
            (r"\\server\share\b.png", "b.png"),
            ("CON", "_CON"),
            ("nul.txt", "_nul.txt"),
            ("Com1.tar.gz", "_Com1.tar.gz"),
            ("lpt9", "_lpt9"),
            ("console.txt", "console.txt"),
            (".bashrc", "bashrc"),
            ("", "Shared File"),
            ("..", "Shared File"),
            (" . . ", "Shared File"),
        ] {
            assert_eq!(safe(raw), want, "{raw:?}");
        }
        assert_eq!(safe_file_name("???", "File 1"), "File 1");
    }

    #[test]
    fn more_reserved_names() {
        for raw in ["com¹", "LPT³.txt", "nul .txt", "CONIN$", "com0"] {
            assert!(safe(raw).starts_with('_'), "{raw}");
        }
        for raw in ["com10.txt", "com.txt", "lpt", "null"] {
            assert_eq!(safe(raw), raw);
        }
    }

    #[test]
    fn caps_the_length_and_keeps_a_short_extension() {
        let s = safe(&format!("{}.jpg", "a".repeat(300)));
        assert_eq!(s.len(), 180);
        assert!(s.ends_with(".jpg"));
        // Characters of two UTF-16 units are never cut in half.
        let s = safe(&format!("a{}", "😀".repeat(200)));
        assert_eq!(utf16_len(&s), 179);
    }
}

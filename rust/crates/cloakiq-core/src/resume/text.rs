//! What the resume reader does to text before anything else looks at it:
//! telling what kind of file a resume is, decoding a text file, cleaning
//! what was extracted and deciding whether it is readable.
//!
//! Ported from `src/lib/resume/extract.ts`.

use crate::resume::MAX_RESUME_CHARS;
use crate::text::{is_space, trim, utf16_len, utf16_slice};
use crate::unicode::{is_letter_or_number, nfkc};

/// Collapse extraction noise: ligatures, zero-widths, control chars, runs
/// of blank lines.
pub fn clean_extracted_text(raw: &str) -> String {
    let normalized = nfkc(raw);

    // \r\n? becomes \n; control and zero-width characters go.
    let mut text = String::with_capacity(normalized.len());
    let mut chars = normalized.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                text.push('\n');
            }
            '\u{0}'..='\u{8}'
            | '\u{b}'
            | '\u{c}'
            | '\u{e}'..='\u{1f}'
            | '\u{7f}'
            | '\u{200b}'..='\u{200d}'
            | '\u{2060}'
            | '\u{feff}'
            | '\u{ad}' => {}
            other => text.push(other),
        }
    }

    // A run of tabs becomes two spaces; three or more spaces become two.
    let text = replace_runs(&text, |c| c == '\t', 1, "  ");
    let text = replace_runs(&text, |c| c == ' ' || c == '\u{a0}', 3, "  ");

    // The spaces at the end of every line go.
    let lines: Vec<&str> = text
        .split('\n')
        .map(|line| line.trim_end_matches(' '))
        .collect();
    let joined = lines.join("\n");

    // Three or more line breaks become a blank line.
    let collapsed = replace_runs(&joined, |c| c == '\n', 3, "\n\n");
    trim(&collapsed).to_string()
}

/// Replaces every run of `member` characters that is at least `least`
/// long with `with`; a shorter run is left as it is.
fn replace_runs(text: &str, member: impl Fn(char) -> bool, least: usize, with: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut run = String::new();
    for c in text.chars() {
        if member(c) {
            run.push(c);
            continue;
        }
        if !run.is_empty() {
            push_run(&mut out, &run, least, with);
            run.clear();
        }
        out.push(c);
    }
    if !run.is_empty() {
        push_run(&mut out, &run, least, with);
    }
    out
}

fn push_run(out: &mut String, run: &str, least: usize, with: &str) {
    if run.chars().count() >= least {
        out.push_str(with);
    } else {
        out.push_str(run);
    }
}

/// Enough real letters and digits to be a resume rather than empty or the
/// garbage glyphs of a broken font map. `min` is the smallest amount of
/// readable text to accept: [`MIN_TEXT_CHARS`] for the resume importer,
/// which the chat attachment reader lowers, since a one-line note is a
/// fine attachment.
pub fn is_readable_text(text: &str, min: usize) -> bool {
    // Lengths are in UTF-16 code units, as JavaScript counts them.
    let non_space: usize = text
        .chars()
        .filter(|c| !is_space(*c))
        .map(char::len_utf16)
        .sum();
    if non_space < min {
        return false;
    }
    let letters = text.chars().filter(|c| is_letter_or_number(*c)).count();
    if letters < min || (letters as f64) / (non_space as f64) < 0.55 {
        return false;
    }
    let junk: usize = text
        .chars()
        .filter(|c| *c == '\u{fffd}' || ('\u{e000}'..='\u{f8ff}').contains(c))
        .map(char::len_utf16)
        .sum();
    (junk as f64) / (non_space as f64) <= 0.1
}

/// What a file is, decided by its bytes rather than by its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sniffed {
    Pdf,
    Zip,
    Png,
    Jpeg,
    Webp,
    Text,
    /// An old Word file, or a password-protected Office file.
    Ole,
    Rtf,
    Other,
}

impl Sniffed {
    pub fn as_str(self) -> &'static str {
        match self {
            Sniffed::Pdf => "pdf",
            Sniffed::Zip => "zip",
            Sniffed::Png => "png",
            Sniffed::Jpeg => "jpeg",
            Sniffed::Webp => "webp",
            Sniffed::Text => "text",
            Sniffed::Ole => "ole",
            Sniffed::Rtf => "rtf",
            Sniffed::Other => "other",
        }
    }
}

/// What the first bytes of a file say it is. `head` is the first kilobyte,
/// `file_name` and `mime` what the system calls it.
pub fn sniff_file_type(head: &[u8], file_name: &str, mime: &str) -> Sniffed {
    let starts_with = |signature: &[u8]| head.starts_with(signature);
    let latin1 = |n: usize| &head[..n.min(head.len())];
    let contains = |haystack: &[u8], needle: &[u8]| {
        haystack
            .windows(needle.len())
            .any(|window| window == needle)
    };

    // %PDF- may follow up to 1 KB of junk.
    if contains(latin1(1024), b"%PDF-") {
        return Sniffed::Pdf;
    }
    if starts_with(b"PK\x03\x04") || starts_with(b"PK\x05\x06") {
        return Sniffed::Zip;
    }
    if starts_with(&[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]) {
        return Sniffed::Png;
    }
    if starts_with(&[0xff, 0xd8, 0xff]) {
        return Sniffed::Jpeg;
    }
    if latin1(12).starts_with(b"RIFF") && latin1(12).get(8..12) == Some(b"WEBP".as_slice()) {
        return Sniffed::Webp;
    }
    if starts_with(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]) {
        return Sniffed::Ole;
    }
    if latin1(6).starts_with(b"{\\rtf") {
        return Sniffed::Rtf;
    }
    // UTF-16 text has NUL bytes: it is recognised by its byte order mark.
    if starts_with(&[0xff, 0xfe]) || starts_with(&[0xfe, 0xff]) {
        return Sniffed::Text;
    }
    let has_nul = latin1(1024).contains(&0);
    let extension = match file_name.rsplit_once('.') {
        Some((_, extension)) => extension.to_lowercase(),
        None => file_name.to_lowercase(),
    };
    let text_like_name = !file_name.contains('.')
        || matches!(extension.as_str(), "txt" | "text" | "md" | "markdown");
    let text_like_mime = mime == "text/plain" || mime == "text/markdown";
    if !has_nul && (text_like_name || text_like_mime || extension == "pdf" || extension == "docx") {
        return Sniffed::Text;
    }
    Sniffed::Other
}

/// The text of a text file: UTF-16 when it says so with a byte order mark,
/// otherwise UTF-8, otherwise the legacy Windows code page.
pub fn decode_text(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xff, 0xfe]) {
        return utf16(&bytes[2..], true);
    }
    if bytes.starts_with(&[0xfe, 0xff]) {
        return utf16(&bytes[2..], false);
    }
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => windows_1252(bytes),
    }
}

/// UTF-16 code units to text. A unit that is not part of a pair becomes
/// the replacement character, and so does a byte left over at the end.
fn utf16(bytes: &[u8], little_endian: bool) -> String {
    let (pairs, rest) = bytes.as_chunks::<2>();
    let units: Vec<u16> = pairs
        .iter()
        .map(|pair| {
            if little_endian {
                u16::from_le_bytes(*pair)
            } else {
                u16::from_be_bytes(*pair)
            }
        })
        .collect();
    let mut out = String::with_capacity(units.len());
    let mut i = 0;
    while i < units.len() {
        let unit = units[i];
        let is_lead = (0xd800..0xdc00).contains(&unit);
        let is_trail = (0xdc00..0xe000).contains(&unit);
        match units.get(i + 1) {
            Some(next) if is_lead && (0xdc00..0xe000).contains(next) => {
                let combined = 0x10000 + (unit - 0xd800) as u32 * 0x400 + (next - 0xdc00) as u32;
                out.push(char::from_u32(combined).unwrap_or('\u{fffd}'));
                i += 2;
            }
            _ => {
                out.push(if is_lead || is_trail {
                    '\u{fffd}'
                } else {
                    char::from_u32(unit as u32).unwrap_or('\u{fffd}')
                });
                i += 1;
            }
        }
    }
    if !rest.is_empty() {
        out.push('\u{fffd}');
    }
    out
}

/// The bytes of Windows-1252: Latin-1 with its own characters for the
/// second half of the control range.
fn windows_1252(bytes: &[u8]) -> String {
    const HIGH: [u16; 32] = [
        0x20ac, 0x0081, 0x201a, 0x0192, 0x201e, 0x2026, 0x2020, 0x2021, 0x02c6, 0x2030, 0x0160,
        0x2039, 0x0152, 0x008d, 0x017d, 0x008f, 0x0090, 0x2018, 0x2019, 0x201c, 0x201d, 0x2022,
        0x2013, 0x2014, 0x02dc, 0x2122, 0x0161, 0x203a, 0x0153, 0x009d, 0x017e, 0x0178,
    ];
    bytes
        .iter()
        .map(|byte| match byte {
            0x80..=0x9f => {
                char::from_u32(HIGH[(byte - 0x80) as usize] as u32).unwrap_or('\u{fffd}')
            }
            other => char::from_u32(*other as u32).unwrap_or('\u{fffd}'),
        })
        .collect()
}

/// Cuts text at [`MAX_RESUME_CHARS`], and says whether it did.
pub fn cap_text(text: &str) -> (String, bool) {
    if utf16_len(text) <= MAX_RESUME_CHARS {
        (text.to_string(), false)
    } else {
        (utf16_slice(text, 0, MAX_RESUME_CHARS), true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resume::MIN_TEXT_CHARS;

    #[test]
    fn noise_is_collapsed() {
        assert_eq!(clean_extracted_text("  Ada\t\tLovelace  "), "Ada  Lovelace");
        assert_eq!(clean_extracted_text("a\r\nb\rc\n\n\n\nd"), "a\nb\nc\n\nd");
        assert_eq!(clean_extracted_text("o\u{fb03}ce"), "office");
        assert_eq!(clean_extracted_text("a\u{200b}b\u{ad}c\u{feff}d"), "abcd");
        assert_eq!(clean_extracted_text("a\u{0}b\u{7f}c\u{b}d\u{c}e"), "abcde");
        assert_eq!(clean_extracted_text("a    b  c d"), "a  b  c d");
        assert_eq!(clean_extracted_text("a   \n  b  \n"), "a\n  b");
        assert_eq!(clean_extracted_text(""), "");
        assert_eq!(clean_extracted_text("\n \n"), "");
        // A tab run is two spaces, and three spaces around it become two.
        assert_eq!(clean_extracted_text("a \t b"), "a  b");
        // One or two line breaks are left alone.
        assert_eq!(clean_extracted_text("a\nb\n\nc\n\n\nd"), "a\nb\n\nc\n\nd");
        // NFKC turns a no-break space into a plain one.
        assert_eq!(clean_extracted_text("a\u{a0}\u{a0} b"), "a  b");
        assert_eq!(clean_extracted_text("a\u{a0}b"), "a b");
    }

    #[test]
    fn readability_needs_letters() {
        assert!(is_readable_text("Ada Lovelace 2026", 5));
        assert!(!is_readable_text("Ada", 5));
        assert!(!is_readable_text("----------", 5));
        assert!(!is_readable_text(".... ---- ....", 5));
        // Mostly letters, with some punctuation, is fine.
        assert!(is_readable_text("Ada Lovelace, London (2026)", 10));
        // Replacement characters and private-use glyphs are junk.
        assert!(!is_readable_text("\u{fffd}\u{fffd}\u{fffd}\u{fffd}ab", 4));
        assert!(!is_readable_text("\u{e000}\u{e000}\u{e000}\u{e000}ab", 4));
        assert!(is_readable_text("abc", 1));
        assert!(!is_readable_text("   ", 1));
        // The threshold is in UTF-16 code units.
        assert!(is_readable_text("東京", 2));
        assert!(!is_readable_text("東京", 3));
        assert!(!is_readable_text("ab\u{fffd}", 2));
        // Two emoji are four code units and no letters.
        assert!(!is_readable_text("😀😀", 2));
        assert!(is_readable_text(
            &"Ada Lovelace ".repeat(20),
            MIN_TEXT_CHARS
        ));
        assert!(!is_readable_text("Ada Lovelace", MIN_TEXT_CHARS));
    }

    #[test]
    fn the_bytes_decide_the_type() {
        let sniff =
            |head: &[u8], name: &str, mime: &str| sniff_file_type(head, name, mime).as_str();
        assert_eq!(sniff(b"junk junk %PDF-1.7", "a.txt", ""), "pdf");
        assert_eq!(sniff(b"PK\x03\x04rest", "a.pdf", ""), "zip");
        assert_eq!(sniff(b"PK\x05\x06", "a.docx", ""), "zip");
        assert_eq!(sniff(b"\x89PNG\r\n\x1a\n", "a.txt", ""), "png");
        assert_eq!(sniff(b"\xff\xd8\xff\xe0", "a", ""), "jpeg");
        assert_eq!(sniff(b"RIFF\x00\x00\x00\x00WEBPVP8 ", "a", ""), "webp");
        assert_eq!(
            sniff(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1", "a.docx", ""),
            "ole"
        );
        assert_eq!(sniff(b"{\\rtf1", "a.txt", ""), "rtf");
        assert_eq!(sniff(b"\xff\xfeA\x00", "a.bin", ""), "text");
        assert_eq!(sniff(b"\xfe\xff\x00A", "a.bin", ""), "text");
        assert_eq!(sniff(b"hello", "resume.txt", ""), "text");
        assert_eq!(sniff(b"hello", "resume", ""), "text");
        assert_eq!(sniff(b"hello", "resume.pdf", ""), "text");
        assert_eq!(sniff(b"hello", "resume.docx", ""), "text");
        assert_eq!(sniff(b"hello", "resume.bin", "text/plain"), "text");
        assert_eq!(sniff(b"hello", "resume.bin", "text/markdown"), "text");
        assert_eq!(
            sniff(b"hello", "resume.bin", "application/octet-stream"),
            "other"
        );
        assert_eq!(sniff(b"he\0llo", "resume.txt", ""), "other");
        assert_eq!(sniff(b"MZ\x90\x00", "resume.pdf", ""), "other");
        assert_eq!(sniff(b"", "resume.txt", ""), "text");
        // %PDF- further than 1 KB in is not a PDF.
        let late = format!("{}%PDF-1.7", "x".repeat(1024));
        assert_eq!(sniff(late.as_bytes(), "a.txt", ""), "text");
    }

    #[test]
    fn text_files_are_decoded() {
        assert_eq!(decode_text(b"hello"), "hello");
        assert_eq!(decode_text(b"\xef\xbb\xbfhello"), "hello");
        assert_eq!(decode_text(b"caf\xc3\xa9"), "café");
        assert_eq!(decode_text(b"\xff\xfeA\x00B\x00"), "AB");
        assert_eq!(decode_text(b"\xfe\xff\x00A\x00B"), "AB");
        assert_eq!(decode_text(b"\xff\xfe\x3d\xd8\x00\xde"), "😀");
        assert_eq!(decode_text(b"\xff\xfe"), "");
        // A unit without its other half, and a byte left over.
        assert_eq!(decode_text(b"\xff\xfeA\x00\x00\xd8"), "A\u{fffd}");
        assert_eq!(decode_text(b"\xff\xfeA\x00\x00\xdc"), "A\u{fffd}");
        assert_eq!(decode_text(b"\xff\xfeA"), "\u{fffd}");
        // A byte order mark does not make bad UTF-8 good.
        assert_eq!(decode_text(b"\xef\xbb\xbf\xff"), "ÿ");
        // Not UTF-8: the Windows code page.
        assert_eq!(decode_text(b"caf\xe9"), "café");
        assert_eq!(
            decode_text(b"\x93quoted\x94 \x85 \x99"),
            "\u{201c}quoted\u{201d} \u{2026} \u{2122}"
        );
        assert_eq!(decode_text(b"\x81"), "\u{81}");
    }

    #[test]
    fn text_is_capped() {
        let text = "a".repeat(MAX_RESUME_CHARS);
        assert_eq!(cap_text(&text), (text.clone(), false));
        let longer = format!("{text}b");
        assert_eq!(cap_text(&longer), (text, true));
    }
}

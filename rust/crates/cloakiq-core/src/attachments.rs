//! Files attached to the in-call chat.
//!
//! Ported from `src/lib/attachments.ts`.
//!
//! The file is read on the device with the resume reader (PDF, DOCX, TXT and
//! images) and never uploaded anywhere else. What reaches the model is
//! plain text, capped, or, for an image, the picture itself: sent the same
//! way a screenshot is.

use crate::resume::{extract_resume, ErrorCode, Extracted, SourceKind};
use crate::text::{is_space, trim, utf16_len, utf16_slice};

/// Text from an attachment is cut at this many characters.
pub const ATTACHMENT_MAX_CHARS: usize = 12_000;
/// The largest file that can be attached: the resume reader's limit.
pub const ATTACHMENT_MAX_BYTES: u64 = 10 * 1024 * 1024;
/// How many files can be attached to one message.
pub const ATTACHMENT_MAX_FILES: usize = 3;

/// What kind of file an attachment came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachmentSource {
    Pdf,
    Docx,
    Txt,
    Image,
}

impl AttachmentSource {
    pub fn as_str(self) -> &'static str {
        match self {
            AttachmentSource::Pdf => "pdf",
            AttachmentSource::Docx => "docx",
            AttachmentSource::Txt => "txt",
            AttachmentSource::Image => "image",
        }
    }

    pub fn from_name(name: &str) -> Option<AttachmentSource> {
        Some(match name {
            "pdf" => AttachmentSource::Pdf,
            "docx" => AttachmentSource::Docx,
            "txt" => AttachmentSource::Txt,
            "image" => AttachmentSource::Image,
            _ => return None,
        })
    }
}

/// A file that was read for the chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    pub id: String,
    pub name: String,
    /// The file size in bytes.
    pub size: u64,
    pub source: AttachmentSource,
    /// The extracted text, at most [`ATTACHMENT_MAX_CHARS`] long. Empty for
    /// an image.
    pub text: String,
    /// A JPEG data URL for an image, or the first page of a scanned PDF.
    pub image: Option<String>,
    /// The file held more text than the cap allows.
    pub truncated: bool,
    /// How many pages the file has, when it is a scanned PDF.
    pub pages: Option<usize>,
}

/// A file that could not be attached, with a message that can be shown as
/// it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentError {
    pub message: String,
}

impl AttachmentError {
    pub fn new(message: impl Into<String>) -> AttachmentError {
        AttachmentError {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for AttachmentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AttachmentError {}

/// The size of a file, as the user sees it.
///
/// The numbers are rounded the way `toFixed` rounds them: a tie goes up.
/// 10.5 KB is "11 KB", not the "10 KB" that rounding to the nearest even
/// number would give.
pub fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    if bytes < 1024 * 1024 {
        if bytes < 10 * 1024 {
            let tenths = (bytes * 10 + 512) / 1024;
            return format!("{}.{} KB", tenths / 10, tenths % 10);
        }
        return format!("{} KB", (bytes + 512) / 1024);
    }
    let tenths = (bytes * 10 + 524_288) / 1_048_576;
    format!("{}.{} MB", tenths / 10, tenths % 10)
}

/// Cuts text at the cap, at a line or word boundary where possible.
pub fn cap_attachment_text(text: &str, max: usize) -> (String, bool) {
    let trimmed = trim(text);
    if utf16_len(trimmed) <= max {
        return (trimmed.to_string(), false);
    }
    let head = utf16_slice(trimmed, 0, max);
    let units: Vec<u16> = head.encode_utf16().collect();
    let cut = [b'\n' as u16, b' ' as u16]
        .iter()
        .filter_map(|needle| units.iter().rposition(|unit| unit == needle))
        .max();
    let kept = match cut {
        Some(cut) if cut as f64 > max as f64 * 0.8 => utf16_slice(&head, 0, cut),
        _ => head,
    };
    (trim_end(&kept).to_string(), true)
}

/// `String.prototype.trimEnd`.
fn trim_end(text: &str) -> &str {
    text.trim_end_matches(is_space)
}

/// The block that is added to the chat prompt for one attachment.
pub fn attachment_block(a: &Attachment) -> String {
    let what = if a.source == AttachmentSource::Image {
        "image"
    } else {
        a.source.as_str()
    };
    let header = format!(
        "ATTACHED FILE: {} ({}, {what})",
        a.name,
        format_bytes(a.size)
    );
    if a.source == AttachmentSource::Image {
        return format!(
            "{header}\nThe file is the image attached to this message. Look at it to answer."
        );
    }
    if a.pages.is_some_and(|pages| pages > 1) {
        return format!(
            "{header}\nThis is a scan of {} pages; only the first page is attached as an image.",
            a.pages.unwrap_or(0)
        );
    }
    let tail = if a.truncated {
        "\n[… the rest of the file was left out: it is longer than 12,000 characters …]"
    } else {
        ""
    };
    format!("{header}\n{}{tail}", a.text)
}

/// The user's message with every attachment appended.
pub fn build_attachment_prompt(question: &str, attachments: &[Attachment]) -> String {
    let question = trim(question);
    let question = if question.is_empty() {
        "Summarise the attached file."
    } else {
        question
    };
    if attachments.is_empty() {
        return question.to_string();
    }
    let blocks: Vec<String> = attachments.iter().map(attachment_block).collect();
    format!("{question}\n\n{}", blocks.join("\n\n"))
}

/// The image to send with the message, if any attachment has one.
pub fn first_attachment_image(attachments: &[Attachment]) -> Option<&str> {
    attachments
        .iter()
        .find(|a| a.image.as_deref().is_some_and(|image| !image.is_empty()))
        .and_then(|a| a.image.as_deref())
}

/// What the chat says about a file the resume reader could not read. The
/// reader's own message is used for anything not listed here.
/// The identifier a freshly read attachment gets: the file's name and
/// size, the moment, and a counter for anything alike.
fn fresh_id(name: &str, size: u64) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_millis())
        .unwrap_or(0);
    let nonce = (millis as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ count;
    format!("{name}-{size}-{millis}-{:05}", nonce % 100_000)
}

/// Reads one file for the chat, the way `readAttachment` does in the
/// Electron app: the resume reader with the "is this really a document?"
/// threshold lowered to almost nothing, so a one-line note is a fine
/// attachment. A failure carries a message that can be shown as it is.
pub fn read_attachment(
    bytes: &[u8],
    name: &str,
    mime: &str,
) -> Result<Attachment, AttachmentError> {
    if bytes.is_empty() {
        return Err(AttachmentError::new(
            resume_error_message(ErrorCode::Empty).unwrap_or("That file is empty."),
        ));
    }
    if bytes.len() as u64 > ATTACHMENT_MAX_BYTES {
        return Err(AttachmentError::new(format!(
            "That file is {} — the limit is 10 MB.",
            format_bytes(bytes.len() as u64)
        )));
    }
    let extracted = extract_resume(bytes, name, mime, Some(1)).map_err(|error| {
        AttachmentError::new(
            resume_error_message(error.code)
                .map(str::to_string)
                .unwrap_or(error.message),
        )
    })?;
    let size = bytes.len() as u64;
    Ok(match extracted {
        Extracted::Images {
            pages,
            source,
            total_pages,
        } => Attachment {
            id: fresh_id(name, size),
            name: name.to_string(),
            size,
            source: if source == SourceKind::Pdf {
                AttachmentSource::Pdf
            } else {
                AttachmentSource::Image
            },
            text: String::new(),
            image: pages.into_iter().next(),
            truncated: false,
            pages: Some(total_pages),
        },
        Extracted::Text {
            text,
            source,
            truncated,
        } => {
            let (capped, cut) = cap_attachment_text(&text, ATTACHMENT_MAX_CHARS);
            Attachment {
                id: fresh_id(name, size),
                name: name.to_string(),
                size,
                source: match source {
                    SourceKind::Pdf => AttachmentSource::Pdf,
                    SourceKind::Docx => AttachmentSource::Docx,
                    _ => AttachmentSource::Txt,
                },
                text: capped,
                image: None,
                truncated: cut || truncated,
                pages: None,
            }
        }
    })
}

pub fn resume_error_message(code: ErrorCode) -> Option<&'static str> {
    Some(match code {
        ErrorCode::UnsupportedType => "That file type isn't supported. Attach a PDF, Word (.docx), text (.txt) or image (PNG, JPG, WebP).",
        ErrorCode::TooLarge => "That file is larger than 10 MB. Attach a smaller copy.",
        ErrorCode::Empty => "That file is empty.",
        ErrorCode::Password => "This PDF is password-protected. Attach an unprotected copy.",
        ErrorCode::Corrupt => "We couldn't open that file — it looks damaged.",
        ErrorCode::NoText => "We couldn't find any readable text in that file. If it is a scan, attach its pages as images.",
        ErrorCode::Timeout => "Reading that file took too long. Try a smaller or simpler file.",
        ErrorCode::Cancelled => "Cancelled.",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attachment(over: impl FnOnce(&mut Attachment)) -> Attachment {
        let mut a = Attachment {
            id: "a1".to_string(),
            name: "notes.txt".to_string(),
            size: 2048,
            source: AttachmentSource::Txt,
            text: "Remember to mention the migration.".to_string(),
            image: None,
            truncated: false,
            pages: None,
        };
        over(&mut a);
        a
    }

    #[test]
    fn file_sizes_are_shown_in_a_readable_form() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(812), "812 B");
        assert_eq!(format_bytes(1023), "1023 B");
        assert_eq!(format_bytes(1024), "1.0 KB");
        assert_eq!(format_bytes(2048), "2.0 KB");
        assert_eq!(format_bytes(10 * 1024 - 1), "10.0 KB");
        assert_eq!(format_bytes(10 * 1024), "10 KB");
        // A tie rounds up.
        assert_eq!(format_bytes(10 * 1024 + 512), "11 KB");
        assert_eq!(format_bytes(11 * 1024 + 511), "11 KB");
        assert_eq!(format_bytes(11 * 1024 + 512), "12 KB");
        assert_eq!(format_bytes(45 * 1024), "45 KB");
        assert_eq!(format_bytes(1024 * 1024 - 1), "1024 KB");
        assert_eq!(format_bytes(1024 * 1024), "1.0 MB");
        assert_eq!(format_bytes(3_670_016), "3.5 MB");
    }

    #[test]
    fn text_is_capped_at_the_limit_and_says_so() {
        assert_eq!(
            cap_attachment_text("  hello  ", ATTACHMENT_MAX_CHARS),
            ("hello".to_string(), false)
        );
        let words = "word ".repeat(4000);
        let (text, truncated) = cap_attachment_text(&words, ATTACHMENT_MAX_CHARS);
        assert!(truncated);
        assert!(utf16_len(&text) <= ATTACHMENT_MAX_CHARS);
        assert!(text.ends_with("word"));
        // A long run with no spaces is still cut at the cap.
        let solid = "x".repeat(20_000);
        let (text, truncated) = cap_attachment_text(&solid, ATTACHMENT_MAX_CHARS);
        assert_eq!(text, "x".repeat(ATTACHMENT_MAX_CHARS));
        assert!(truncated);
        // A line break is a boundary too, and a short one is not preferred
        // to the cap.
        assert_eq!(
            cap_attachment_text("abcdefghij\nklm", 12),
            ("abcdefghij".to_string(), true)
        );
        assert_eq!(
            cap_attachment_text("abcdefghij klm", 12),
            ("abcdefghij".to_string(), true)
        );
        assert_eq!(
            cap_attachment_text("abcdefghijklm", 12),
            ("abcdefghijkl".to_string(), true)
        );
        assert_eq!(cap_attachment_text("abc", 0), (String::new(), true));
    }

    #[test]
    fn a_text_attachment_is_added_to_the_prompt_with_its_name_and_size() {
        let prompt = build_attachment_prompt("what should I say?", &[attachment(|_| {})]);
        assert!(prompt.starts_with("what should I say?\n\n"));
        assert!(prompt.contains("ATTACHED FILE: notes.txt (2.0 KB, txt)"));
        assert!(prompt.contains("Remember to mention the migration."));
        assert!(!prompt.contains("the rest of the file was left out"));
    }

    #[test]
    fn a_truncated_attachment_says_that_the_rest_was_left_out() {
        let block = attachment_block(&attachment(|a| a.truncated = true));
        assert!(block.ends_with(
            "\n[… the rest of the file was left out: it is longer than 12,000 characters …]"
        ));
    }

    #[test]
    fn an_image_attachment_is_described_not_pasted() {
        let block = attachment_block(&attachment(|a| {
            a.name = "diagram.png".to_string();
            a.source = AttachmentSource::Image;
            a.text = String::new();
            a.image = Some("data:image/jpeg;base64,AAA".to_string());
            a.size = 1024 * 1024;
        }));
        assert!(block.contains("ATTACHED FILE: diagram.png (1.0 MB, image)"));
        assert!(block.contains("image attached to this message"));
        assert!(!block.contains("base64"));
        let scan = attachment_block(&attachment(|a| {
            a.name = "scan.pdf".to_string();
            a.source = AttachmentSource::Pdf;
            a.text = String::new();
            a.image = Some("data:image/jpeg;base64,AAA".to_string());
            a.pages = Some(4);
        }));
        assert!(scan.contains("scan of 4 pages"));
        assert!(scan.contains("only the first page is attached as an image"));
        // A one-page scan is not a scan of many.
        let one = attachment_block(&attachment(|a| {
            a.source = AttachmentSource::Pdf;
            a.image = Some("data:image/jpeg;base64,AAA".to_string());
            a.pages = Some(1);
        }));
        assert!(!one.contains("scan of"));
    }

    #[test]
    fn a_message_with_only_attachments_still_has_a_question() {
        let prompt = build_attachment_prompt("   ", &[attachment(|_| {})]);
        assert!(prompt.starts_with("Summarise the attached file."));
        assert_eq!(build_attachment_prompt("hi", &[]), "hi");
        assert_eq!(
            build_attachment_prompt("", &[]),
            "Summarise the attached file."
        );
        // Two attachments are two blocks.
        let prompt = build_attachment_prompt(
            "q",
            &[
                attachment(|_| {}),
                attachment(|a| a.name = "b.txt".to_string()),
            ],
        );
        assert_eq!(prompt.matches("ATTACHED FILE:").count(), 2);
        assert!(prompt.contains("\n\nATTACHED FILE: b.txt"));
    }

    #[test]
    fn the_first_image_is_the_one_that_is_sent() {
        let none = [attachment(|_| {})];
        assert_eq!(first_attachment_image(&none), None);
        let two = [
            attachment(|_| {}),
            attachment(|a| a.image = Some("data:image/jpeg;base64,one".to_string())),
            attachment(|a| a.image = Some("data:image/jpeg;base64,two".to_string())),
        ];
        assert_eq!(
            first_attachment_image(&two),
            Some("data:image/jpeg;base64,one")
        );
        // An attachment without an image is skipped, not mistaken for one.
        let empty = [
            attachment(|a| a.image = Some(String::new())),
            attachment(|a| a.image = Some("x".to_string())),
        ];
        assert_eq!(first_attachment_image(&empty), Some("x"));
    }

    #[test]
    fn the_chat_has_its_own_words_for_a_file_it_cannot_read() {
        assert_eq!(
            resume_error_message(ErrorCode::UnsupportedType),
            Some("That file type isn't supported. Attach a PDF, Word (.docx), text (.txt) or image (PNG, JPG, WebP).")
        );
        assert_eq!(
            resume_error_message(ErrorCode::Cancelled),
            Some("Cancelled.")
        );
        assert_eq!(resume_error_message(ErrorCode::NoKey), None);
    }
}

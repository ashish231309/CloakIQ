//! Reading a resume file: what the bytes are decides how they are read.
//! Ported from `extractResume` in the Electron app's `src/lib/resume/extract.ts`.
//!
//! The type comes from the first 1024 bytes, not the name: a text file called
//! ".pdf" is still read as text, a ".docx" that is really a PNG is read as an
//! image, and an .exe renamed to ".pdf" is rejected.

use super::text;
use super::{
    ErrorCode, Extracted, ResumeError, SourceKind, MAX_RESUME_BYTES, MIN_TEXT_CHARS, NO_TEXT,
};

const UNSUPPORTED: &str = "That file type isn't supported. Upload your resume as a PDF, Word (.docx), text (.txt) or image (PNG, JPG, WebP).";
const OLD_WORD: &str = "This looks like an old Word (.doc) file or a password-protected Office file. Open it in Word, save it as .docx or PDF without a password, then upload that.";
const RTF: &str =
    "RTF files aren't supported. Save your resume as PDF, .docx or .txt and upload that.";
const EMPTY_FILE: &str = "That file is empty (0 bytes). Pick your resume file again.";
const EMPTY_TEXT: &str = "That file has no text in it. Pick your resume file again.";
const BAD_IMAGE: &str =
    "We couldn't open that image — it looks damaged. Try a fresh PNG, JPG or WebP.";

/// JavaScript's `(n / (1024 * 1024)).toFixed(1)`: the exact value of the
/// division, rounded to one decimal place, halves away from zero.
fn mb(n: usize) -> String {
    // Ten times the megabyte count is 5n / 524288 exactly; rounding that
    // integer fraction with the remainder doubled is toFixed's rule.
    let scaled = u128::from(n as u64) * 5;
    let den = 524_288u128;
    let mut tenths = scaled / den;
    if (scaled % den) * 2 >= den {
        tenths += 1;
    }
    format!("{}.{}", tenths / 10, tenths % 10)
}

/// Reads a resume file. The bytes are the whole file; `file_name` and `mime`
/// only steer the type guess. `min_text_chars` is how little text a text file
/// must hold (the chat attachment reader passes a smaller value than the
/// resume importer's default).
pub fn extract_resume(
    bytes: &[u8],
    file_name: &str,
    mime: &str,
    min_text_chars: Option<usize>,
) -> Result<Extracted, ResumeError> {
    if bytes.is_empty() {
        return Err(ResumeError::new(ErrorCode::Empty, EMPTY_FILE, false));
    }
    if bytes.len() > MAX_RESUME_BYTES {
        return Err(ResumeError::new(
            ErrorCode::TooLarge,
            format!(
                "That file is {} MB — the limit is 10 MB. Export a smaller copy (for example \"Save as PDF\") and try again.",
                mb(bytes.len())
            ),
            false,
        ));
    }

    let head = &bytes[..bytes.len().min(1024)];
    match text::sniff_file_type(head, file_name, mime) {
        text::Sniffed::Ole => Err(ResumeError::new(
            ErrorCode::UnsupportedType,
            OLD_WORD,
            false,
        )),
        text::Sniffed::Rtf => Err(ResumeError::new(ErrorCode::UnsupportedType, RTF, false)),
        text::Sniffed::Other => Err(ResumeError::new(
            ErrorCode::UnsupportedType,
            UNSUPPORTED,
            false,
        )),
        text::Sniffed::Pdf => super::pdf::extract(bytes, min_text_chars),
        text::Sniffed::Zip => super::docx::extract(bytes),
        text::Sniffed::Text => {
            let text = text::clean_extracted_text(&text::decode_text(bytes));
            if text.is_empty() {
                return Err(ResumeError::new(ErrorCode::Empty, EMPTY_TEXT, false));
            }
            let min = min_text_chars.unwrap_or(MIN_TEXT_CHARS).min(20);
            let non_space: usize = text
                .chars()
                .filter(|c| !crate::text::is_space(*c))
                .map(char::len_utf16)
                .sum();
            if non_space < min {
                return Err(ResumeError::new(ErrorCode::NoText, NO_TEXT, false));
            }
            let (capped, truncated) = text::cap_text(&text);
            Ok(Extracted::Text {
                text: capped,
                source: SourceKind::Txt,
                truncated,
            })
        }
        // Images are decoded and re-rendered as JPEG pages in the image step
        // of the port; until then a dropped image reports the same damage
        // message an undecodable one would.
        text::Sniffed::Png | text::Sniffed::Jpeg | text::Sniffed::Webp => {
            Err(ResumeError::new(ErrorCode::Corrupt, BAD_IMAGE, false))
        }
    }
}

//! Reading a resume: the file becomes text or page images, the text goes to
//! the user's own AI provider, and the answer becomes a candidate profile.
//!
//! Ported from `src/lib/resume/*.ts` of the Electron app. Nothing here
//! touches a window: [`text`] cleans what was extracted, [`parse`] turns
//! whatever the model answered into a profile, [`prompt`] holds what the
//! model is asked, and [`analyze`] makes the calls.

use std::fmt;
use std::time::Duration;

pub mod analyze;
pub mod docx;
mod docx_dingbat;
mod docx_inflate;
mod docx_read;
mod docx_xml;
mod docx_zip;
pub mod entry;
mod img;
pub mod parse;
pub mod pdf;
mod pdf_content;
mod pdf_font;
mod pdf_read;
mod pdf_render;
mod pdf_tables;
pub mod prompt;
pub mod text;

pub use analyze::{
    analyze_resume, plan_provider, AnalyzeOptions, AnalyzeResult, ProviderInfo, ProviderReason,
};
pub use entry::extract_resume;
pub use parse::{
    clamp_field, count_filled, extract_json_object, is_placeholder, merge_imported_profile,
    normalize_profile, normalize_profile_url, parse_resume_response, redact_for_display,
    remove_auto_filled, ExtractedJson, MergeResult, UrlKind,
};
pub use text::{
    cap_text, clean_extracted_text, decode_text, is_readable_text, sniff_file_type, Sniffed,
};

/// The profile fields, in the order they are shown and filled.
pub const PROFILE_KEYS: [&str; 12] = [
    "fullName",
    "email",
    "phone",
    "location",
    "summary",
    "skills",
    "experience",
    "projects",
    "education",
    "certifications",
    "linkedin",
    "github",
];

/// How long each field may be. The model is asked to stay a little under
/// these, and whatever it returns is cut to them.
pub const PROFILE_LIMITS: [(&str, usize); 12] = [
    ("fullName", 80),
    ("email", 120),
    ("phone", 40),
    ("location", 80),
    ("summary", 600),
    ("skills", 600),
    ("experience", 1400),
    ("projects", 1400),
    ("education", 350),
    ("certifications", 350),
    ("linkedin", 100),
    ("github", 100),
];

/// The limit of the field stored under `key`.
pub fn profile_limit(key: &str) -> usize {
    PROFILE_LIMITS
        .iter()
        .find(|(name, _)| *name == key)
        .map_or(0, |(_, limit)| *limit)
}

/// The largest resume file that is read: 10 MB.
pub const MAX_RESUME_BYTES: usize = 10 * 1024 * 1024;
/// Only this many pages of a PDF are read for text.
pub const MAX_TEXT_PAGES: usize = 10;
/// A scanned PDF is sent as at most this many page images.
pub const MAX_IMAGE_PAGES: usize = 3;
/// The longer side of a page image, in pixels.
pub const IMAGE_LONG_SIDE: u32 = 1600;
/// The JPEG quality of a page image, as the browser's 0.8 is in percent.
pub const IMAGE_JPEG_QUALITY: u8 = 80;
/// How much resume text is sent to the model, in UTF-16 code units.
pub const MAX_RESUME_CHARS: usize = 30_000;
/// Fewer readable characters than this in a PDF means it is a scan.
pub const MIN_TEXT_CHARS: usize = 120;
/// One model call is stopped after this long.
pub const AI_TIMEOUT: Duration = Duration::from_millis(45_000);
/// Reading a file is stopped after this long.
pub const EXTRACT_TIMEOUT: Duration = Duration::from_millis(40_000);

/// "No readable text" is said the same way by every reader.
pub(crate) const BAD_PDF: &str =
    "We couldn't open that PDF — it looks damaged or isn't a real PDF. Try exporting it again from your editor.";
pub(crate) const MSG_PASSWORD: &str =
    "This PDF is password-protected. Save an unprotected copy (or remove the password) and upload it again.";
pub(crate) const NO_TEXT: &str =
    "We couldn't find any readable text in that file. If it's a scan, upload it as a PDF or image instead.";
pub(crate) const BAD_IMAGE: &str =
    "We couldn't open that image — it looks damaged. Try a fresh PNG, JPG or WebP.";

/// Why a resume could not be read, in the words the Electron app uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    /// Not a PDF, DOCX, TXT or image.
    UnsupportedType,
    /// Larger than 10 MB.
    TooLarge,
    /// 0 bytes, or nothing in it.
    Empty,
    /// A password-protected PDF or Office file.
    Password,
    /// Damaged, or not a real file of its type.
    Corrupt,
    /// Opened fine, nothing readable inside.
    NoText,
    /// No usable AI key.
    NoKey,
    /// A scanned or image resume, and only providers that cannot see.
    NoVisionKey,
    /// A provider error no other code covers.
    AiFailed,
    /// The model answered, but not with a usable JSON object.
    BadJson,
    /// The model's answer was cut off in the middle of the JSON.
    Truncated,
    /// The JSON was fine, but held nothing resume-like.
    NoDetails,
    Timeout,
    Offline,
    RateLimit,
    /// The provider rejected the key.
    Auth,
    /// The model is not available for this key.
    Model,
    /// The user pressed Cancel.
    Cancelled,
}

impl ErrorCode {
    /// The code as the Electron app names it.
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::UnsupportedType => "unsupported_type",
            ErrorCode::TooLarge => "too_large",
            ErrorCode::Empty => "empty",
            ErrorCode::Password => "password",
            ErrorCode::Corrupt => "corrupt",
            ErrorCode::NoText => "no_text",
            ErrorCode::NoKey => "no_key",
            ErrorCode::NoVisionKey => "no_vision_key",
            ErrorCode::AiFailed => "ai_failed",
            ErrorCode::BadJson => "bad_json",
            ErrorCode::Truncated => "truncated",
            ErrorCode::NoDetails => "no_details",
            ErrorCode::Timeout => "timeout",
            ErrorCode::Offline => "offline",
            ErrorCode::RateLimit => "rate_limit",
            ErrorCode::Auth => "auth",
            ErrorCode::Model => "model",
            ErrorCode::Cancelled => "cancelled",
        }
    }
}

/// Why a resume could not be read, with a message that can be shown as it
/// is. `retryable` says whether running the same file again could plausibly
/// work; it is false when the user has to pick another file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumeError {
    pub code: ErrorCode,
    pub message: String,
    pub retryable: bool,
}

impl ResumeError {
    pub fn new(code: ErrorCode, message: impl Into<String>, retryable: bool) -> ResumeError {
        ResumeError {
            code,
            message: message.into(),
            retryable,
        }
    }

    /// The user pressed Cancel.
    pub fn cancelled() -> ResumeError {
        ResumeError::new(ErrorCode::Cancelled, "Cancelled.", false)
    }
}

impl fmt::Display for ResumeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ResumeError {}

/// What kind of file a resume came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Pdf,
    Docx,
    Txt,
    Image,
}

impl SourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SourceKind::Pdf => "pdf",
            SourceKind::Docx => "docx",
            SourceKind::Txt => "txt",
            SourceKind::Image => "image",
        }
    }
}

/// What reading a file hands to the AI step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Extracted {
    /// Text that was read on the device.
    Text {
        text: String,
        source: SourceKind,
        /// The file held more text than is sent.
        truncated: bool,
    },
    /// JPEG data URLs, one per page, at most [`MAX_IMAGE_PAGES`].
    Images {
        pages: Vec<String>,
        source: SourceKind,
        /// How many pages the file has.
        total_pages: usize,
    },
}

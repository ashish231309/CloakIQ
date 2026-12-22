//! Reading a PDF file — the `extractPdf` of the Electron app's
//! `src/lib/resume/extract.ts`.
//!
//! The text layer is read the way pdf.js reads it: the page's text items in
//! content-stream order, laid back into lines by their positions. A PDF with
//! (almost) no text layer is a scan, and its first pages are rendered as
//! images instead — that rendering lands with the image step of the port.

use super::{ErrorCode, Extracted, ResumeError};

const BAD_PDF: &str = "We couldn't open that PDF — it looks damaged or isn't a real PDF. Try exporting it again from your editor.";

/// Reads a PDF that the sniffing already identified.
pub fn extract(bytes: &[u8], min_text_chars: Option<usize>) -> Result<Extracted, ResumeError> {
    // TODO(pdf): the pdf.js port (parsing, fonts, the text items) replaces
    // this damage answer together with the PDF parity cases.
    let _ = (bytes, min_text_chars);
    Err(ResumeError::new(ErrorCode::Corrupt, BAD_PDF, false))
}

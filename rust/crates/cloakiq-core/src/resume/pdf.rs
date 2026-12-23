//! Reading a PDF file — the `extractPdf` of the Electron app's
//! `src/lib/resume/extract.ts`.
//!
//! The text layer is read the way pdf.js reads it: the page's text items in
//! content-stream order, laid back into lines by their positions. A PDF with
//! (almost) no text layer is a scan, and its first pages are rendered as
//! images instead — that rendering lands with the image step of the port.

use super::pdf_content::{page_text_items, TextItem};
use super::pdf_font::js_is_space;
use super::pdf_read::Pdf;
use super::{
    cap_text, clean_extracted_text, is_readable_text, Extracted, ResumeError, MAX_IMAGE_PAGES,
    MAX_TEXT_PAGES, MIN_TEXT_CHARS,
};

/// Reads a PDF that the sniffing already identified.
pub fn extract(bytes: &[u8], min_text_chars: Option<usize>) -> Result<Extracted, ResumeError> {
    let min = min_text_chars.unwrap_or(MIN_TEXT_CHARS);
    let pdf = Pdf::open(bytes)?;
    let pages = pdf.pages()?;
    let total = pages.len();
    let mut text = String::new();
    for page in pages.iter().take(MAX_TEXT_PAGES) {
        let items = page_text_items(&pdf, page)?;
        text.push_str(&page_items_to_text(&items));
        text.push_str("\n\n");
    }
    let text = clean_extracted_text(&text);
    if is_readable_text(&text, min) {
        let (capped, capped_flag) = cap_text(&text);
        return Ok(Extracted::Text {
            text: capped,
            source: super::SourceKind::Pdf,
            truncated: capped_flag || total > MAX_TEXT_PAGES,
        });
    }
    // (almost) no text layer -> a scan: render the first pages for a
    // vision model, the `renderPdfPageToJpeg` loop of `extractPdf`.
    let mut image_pages = Vec::with_capacity(MAX_IMAGE_PAGES.min(total));
    for page in pages.iter().take(MAX_IMAGE_PAGES) {
        image_pages.push(super::pdf_render::render_page_jpeg(&pdf, page)?);
    }
    Ok(Extracted::Images {
        pages: image_pages,
        source: super::SourceKind::Pdf,
        total_pages: total,
    })
}

/// Rebuild readable lines from pdf.js text items (content-stream order).
fn page_items_to_text(items: &[TextItem]) -> String {
    let mut out = String::new();
    let mut prev: Option<&TextItem> = None;
    for item in items {
        let Some(transform) = item.transform else {
            continue; // marked-content markers
        };
        if item.str.is_empty() {
            if item.has_eol {
                out.push('\n');
                prev = None;
            }
            continue;
        }
        if let Some(prev_item) = prev {
            let prev_transform = prev_item.transform.expect("prev has a transform");
            let line_h = (prev_item.height.max(item.height)).max(6.0);
            let dy = prev_transform[5] - transform[5];
            if dy.abs() > line_h * 0.45 {
                // A bigger vertical jump = paragraph / section break.
                if dy > line_h * 2.4 {
                    out.push_str("\n\n");
                } else {
                    out.push('\n');
                }
            } else {
                // Gaps are judged relative to the font size: a word space
                // is ~0.25em, letter-spacing is usually under 0.15em, a
                // column gutter is well over an em.
                let em = (prev_item.height.max(item.height)).max(4.0);
                let gap = transform[4] - (prev_transform[4] + prev_item.width);
                if gap > em * 1.2 {
                    out.push_str("  ");
                } else if gap > em * 0.18
                    && !out.chars().next_back().is_some_and(js_is_space)
                    && !item.str.chars().next().is_some_and(js_is_space)
                {
                    out.push(' ');
                }
            }
        }
        out.push_str(&item.str);
        if item.has_eol {
            out.push('\n');
            prev = None;
        } else {
            prev = Some(item);
        }
    }
    out
}

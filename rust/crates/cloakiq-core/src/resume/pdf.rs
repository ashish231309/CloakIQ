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

#[cfg(test)]
mod tests {
    use super::*;

    // A PDF whose cross-reference table is a stream, with the catalog and
    // the page tree inside an object stream.
    const XREF_STREAM_PDF: &[u8] = &[
        37, 80, 68, 70, 45, 49, 46, 53, 10, 37, 226, 227, 207, 211, 10, 51, 32, 48, 32, 111, 98,
        106, 10, 60, 60, 32, 47, 84, 121, 112, 101, 32, 47, 80, 97, 103, 101, 32, 47, 80, 97, 114,
        101, 110, 116, 32, 50, 32, 48, 32, 82, 32, 47, 77, 101, 100, 105, 97, 66, 111, 120, 32, 91,
        48, 32, 48, 32, 54, 49, 50, 32, 55, 57, 50, 93, 32, 47, 67, 111, 110, 116, 101, 110, 116,
        115, 32, 53, 32, 48, 32, 82, 32, 47, 82, 101, 115, 111, 117, 114, 99, 101, 115, 32, 60, 60,
        32, 47, 70, 111, 110, 116, 32, 60, 60, 32, 47, 70, 49, 32, 52, 32, 48, 32, 82, 32, 62, 62,
        32, 62, 62, 32, 62, 62, 10, 101, 110, 100, 111, 98, 106, 10, 52, 32, 48, 32, 111, 98, 106,
        10, 60, 60, 32, 47, 84, 121, 112, 101, 32, 47, 70, 111, 110, 116, 32, 47, 83, 117, 98, 116,
        121, 112, 101, 32, 47, 84, 121, 112, 101, 49, 32, 47, 66, 97, 115, 101, 70, 111, 110, 116,
        32, 47, 72, 101, 108, 118, 101, 116, 105, 99, 97, 32, 47, 69, 110, 99, 111, 100, 105, 110,
        103, 32, 47, 87, 105, 110, 65, 110, 115, 105, 69, 110, 99, 111, 100, 105, 110, 103, 32, 62,
        62, 10, 101, 110, 100, 111, 98, 106, 10, 53, 32, 48, 32, 111, 98, 106, 10, 60, 60, 32, 47,
        76, 101, 110, 103, 116, 104, 32, 53, 48, 32, 62, 62, 10, 115, 116, 114, 101, 97, 109, 10,
        66, 84, 32, 47, 70, 49, 32, 50, 52, 32, 84, 102, 32, 49, 48, 48, 32, 55, 48, 48, 32, 84,
        100, 32, 40, 72, 101, 108, 108, 111, 32, 72, 121, 98, 114, 105, 100, 32, 87, 111, 114, 108,
        100, 41, 32, 84, 106, 32, 69, 84, 10, 101, 110, 100, 115, 116, 114, 101, 97, 109, 10, 101,
        110, 100, 111, 98, 106, 10, 54, 32, 48, 32, 111, 98, 106, 10, 60, 60, 32, 47, 84, 121, 112,
        101, 32, 47, 79, 98, 106, 83, 116, 109, 32, 47, 78, 32, 50, 32, 47, 70, 105, 114, 115, 116,
        32, 57, 32, 47, 76, 101, 110, 103, 116, 104, 32, 55, 51, 32, 47, 70, 105, 108, 116, 101,
        114, 32, 47, 70, 108, 97, 116, 101, 68, 101, 99, 111, 100, 101, 32, 62, 62, 10, 115, 116,
        114, 101, 97, 109, 10, 120, 156, 51, 84, 48, 80, 48, 82, 48, 54, 86, 176, 177, 81, 208, 15,
        169, 44, 72, 85, 208, 119, 78, 44, 73, 204, 201, 79, 87, 208, 15, 72, 76, 79, 45, 6, 202,
        26, 40, 4, 41, 216, 217, 33, 20, 64, 196, 245, 189, 51, 83, 138, 21, 162, 141, 65, 210,
        177, 64, 93, 249, 165, 121, 37, 10, 134, 64, 133, 0, 147, 244, 22, 112, 10, 101, 110, 100,
        115, 116, 114, 101, 97, 109, 10, 101, 110, 100, 111, 98, 106, 10, 55, 32, 48, 32, 111, 98,
        106, 10, 60, 60, 32, 47, 84, 121, 112, 101, 32, 47, 88, 82, 101, 102, 32, 47, 83, 105, 122,
        101, 32, 56, 32, 47, 73, 110, 100, 101, 120, 32, 91, 48, 32, 56, 93, 32, 47, 87, 32, 91,
        49, 32, 52, 32, 50, 93, 32, 47, 82, 111, 111, 116, 32, 49, 32, 48, 32, 82, 32, 47, 76, 101,
        110, 103, 116, 104, 32, 52, 49, 32, 47, 70, 105, 108, 116, 101, 114, 32, 47, 70, 108, 97,
        116, 101, 68, 101, 99, 111, 100, 101, 32, 62, 62, 10, 115, 116, 114, 101, 97, 109, 10, 120,
        156, 99, 96, 0, 130, 255, 255, 153, 128, 36, 27, 3, 3, 132, 98, 100, 4, 82, 252, 12, 12,
        32, 170, 23, 66, 189, 3, 83, 140, 65, 16, 234, 31, 3, 3, 0, 141, 28, 4, 241, 10, 101, 110,
        100, 115, 116, 114, 101, 97, 109, 10, 101, 110, 100, 111, 98, 106, 10, 115, 116, 97, 114,
        116, 120, 114, 101, 102, 10, 53, 49, 48, 10, 37, 37, 69, 79, 70, 10,
    ];

    // The hybrid form: a classic table for the plain objects and a
    // cross-reference stream (/XRefStm) for the ones in an object stream,
    // as qpdf and Acrobat write them.
    const HYBRID_PDF: &[u8] = &[
        37, 80, 68, 70, 45, 49, 46, 53, 10, 37, 226, 227, 207, 211, 10, 51, 32, 48, 32, 111, 98,
        106, 10, 60, 60, 32, 47, 84, 121, 112, 101, 32, 47, 80, 97, 103, 101, 32, 47, 80, 97, 114,
        101, 110, 116, 32, 50, 32, 48, 32, 82, 32, 47, 77, 101, 100, 105, 97, 66, 111, 120, 32, 91,
        48, 32, 48, 32, 54, 49, 50, 32, 55, 57, 50, 93, 32, 47, 67, 111, 110, 116, 101, 110, 116,
        115, 32, 53, 32, 48, 32, 82, 32, 47, 82, 101, 115, 111, 117, 114, 99, 101, 115, 32, 60, 60,
        32, 47, 70, 111, 110, 116, 32, 60, 60, 32, 47, 70, 49, 32, 52, 32, 48, 32, 82, 32, 62, 62,
        32, 62, 62, 32, 62, 62, 10, 101, 110, 100, 111, 98, 106, 10, 52, 32, 48, 32, 111, 98, 106,
        10, 60, 60, 32, 47, 84, 121, 112, 101, 32, 47, 70, 111, 110, 116, 32, 47, 83, 117, 98, 116,
        121, 112, 101, 32, 47, 84, 121, 112, 101, 49, 32, 47, 66, 97, 115, 101, 70, 111, 110, 116,
        32, 47, 72, 101, 108, 118, 101, 116, 105, 99, 97, 32, 47, 69, 110, 99, 111, 100, 105, 110,
        103, 32, 47, 87, 105, 110, 65, 110, 115, 105, 69, 110, 99, 111, 100, 105, 110, 103, 32, 62,
        62, 10, 101, 110, 100, 111, 98, 106, 10, 53, 32, 48, 32, 111, 98, 106, 10, 60, 60, 32, 47,
        76, 101, 110, 103, 116, 104, 32, 53, 48, 32, 62, 62, 10, 115, 116, 114, 101, 97, 109, 10,
        66, 84, 32, 47, 70, 49, 32, 50, 52, 32, 84, 102, 32, 49, 48, 48, 32, 55, 48, 48, 32, 84,
        100, 32, 40, 72, 101, 108, 108, 111, 32, 72, 121, 98, 114, 105, 100, 32, 87, 111, 114, 108,
        100, 41, 32, 84, 106, 32, 69, 84, 10, 101, 110, 100, 115, 116, 114, 101, 97, 109, 10, 101,
        110, 100, 111, 98, 106, 10, 54, 32, 48, 32, 111, 98, 106, 10, 60, 60, 32, 47, 84, 121, 112,
        101, 32, 47, 79, 98, 106, 83, 116, 109, 32, 47, 78, 32, 50, 32, 47, 70, 105, 114, 115, 116,
        32, 57, 32, 47, 76, 101, 110, 103, 116, 104, 32, 55, 51, 32, 47, 70, 105, 108, 116, 101,
        114, 32, 47, 70, 108, 97, 116, 101, 68, 101, 99, 111, 100, 101, 32, 62, 62, 10, 115, 116,
        114, 101, 97, 109, 10, 120, 156, 51, 84, 48, 80, 48, 82, 48, 54, 86, 176, 177, 81, 208, 15,
        169, 44, 72, 85, 208, 119, 78, 44, 73, 204, 201, 79, 87, 208, 15, 72, 76, 79, 45, 6, 202,
        26, 40, 4, 41, 216, 217, 33, 20, 64, 196, 245, 189, 51, 83, 138, 21, 162, 141, 65, 210,
        177, 64, 93, 249, 165, 121, 37, 10, 134, 64, 133, 0, 147, 244, 22, 112, 10, 101, 110, 100,
        115, 116, 114, 101, 97, 109, 10, 101, 110, 100, 111, 98, 106, 10, 120, 114, 101, 102, 10,
        48, 32, 56, 10, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 32, 54, 53, 53, 51, 53, 32, 102,
        32, 10, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 32, 54, 53, 53, 51, 53, 32, 102, 32, 10,
        48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 32, 54, 53, 53, 51, 53, 32, 102, 32, 10, 48, 48,
        48, 48, 48, 48, 48, 48, 49, 53, 32, 48, 48, 48, 48, 48, 32, 110, 32, 10, 48, 48, 48, 48,
        48, 48, 48, 49, 52, 49, 32, 48, 48, 48, 48, 48, 32, 110, 32, 10, 48, 48, 48, 48, 48, 48,
        48, 50, 51, 56, 32, 48, 48, 48, 48, 48, 32, 110, 32, 10, 48, 48, 48, 48, 48, 48, 48, 51,
        51, 56, 32, 48, 48, 48, 48, 48, 32, 110, 32, 10, 48, 48, 48, 48, 48, 48, 48, 55, 52, 54,
        32, 48, 48, 48, 48, 48, 32, 110, 32, 10, 116, 114, 97, 105, 108, 101, 114, 10, 60, 60, 32,
        47, 83, 105, 122, 101, 32, 56, 32, 47, 82, 111, 111, 116, 32, 49, 32, 48, 32, 82, 32, 47,
        88, 82, 101, 102, 83, 116, 109, 32, 55, 52, 54, 32, 62, 62, 10, 115, 116, 97, 114, 116,
        120, 114, 101, 102, 10, 53, 49, 48, 10, 37, 37, 69, 79, 70, 10, 55, 32, 48, 32, 111, 98,
        106, 10, 60, 60, 32, 47, 84, 121, 112, 101, 32, 47, 88, 82, 101, 102, 32, 47, 83, 105, 122,
        101, 32, 56, 32, 47, 73, 110, 100, 101, 120, 32, 91, 48, 32, 56, 93, 32, 47, 87, 32, 91,
        49, 32, 52, 32, 50, 93, 32, 47, 82, 111, 111, 116, 32, 49, 32, 48, 32, 82, 32, 47, 76, 101,
        110, 103, 116, 104, 32, 52, 50, 32, 47, 70, 105, 108, 116, 101, 114, 32, 47, 70, 108, 97,
        116, 101, 68, 101, 99, 111, 100, 101, 32, 62, 62, 10, 115, 116, 114, 101, 97, 109, 10, 120,
        156, 99, 96, 0, 130, 255, 255, 153, 128, 36, 27, 3, 3, 132, 98, 100, 4, 82, 252, 12, 12,
        32, 170, 23, 66, 189, 3, 83, 140, 65, 96, 138, 233, 21, 3, 3, 0, 140, 228, 4, 222, 10, 101,
        110, 100, 115, 116, 114, 101, 97, 109, 10, 101, 110, 100, 111, 98, 106, 10, 115, 116, 97,
        114, 116, 120, 114, 101, 102, 10, 53, 49, 48, 10, 37, 37, 69, 79, 70, 10,
    ];

    #[test]
    fn reads_a_cross_reference_stream() {
        match extract(XREF_STREAM_PDF, Some(1)) {
            Ok(Extracted::Text { text, .. }) => {
                assert!(text.contains("Hello Hybrid World"), "got: {text}");
            }
            Ok(Extracted::Images { .. }) => panic!("expected text, got images"),
            Err(e) => panic!("expected text, got error: {}", e.message),
        }
    }

    #[test]
    fn reads_a_hybrid_xrefstm_pdf() {
        match extract(HYBRID_PDF, Some(1)) {
            Ok(Extracted::Text { text, .. }) => {
                assert!(text.contains("Hello Hybrid World"), "got: {text}");
            }
            Ok(Extracted::Images { .. }) => panic!("expected text, got images"),
            Err(e) => panic!("expected text, got error: {}", e.message),
        }
    }
}

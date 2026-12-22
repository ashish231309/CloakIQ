//! Reading a Word (.docx) file into resume text — the `extractDocx` of
//! `src/lib/resume/extract.ts`.
//!
//! The Electron app asks mammoth for an HTML view of the document and
//! walks it into text, falls back to mammoth's raw text when that view has
//! too little to show, and adds what mammoth never reads: the page
//! headers and footers and the text boxes, where templates hide the name.
//! mammoth is ported in [`docx_read`]; the walk of its HTML and the side
//! text are here, beside the ZIP and XML readers they need.

use super::docx_read::{self, Html, Tag};
use super::docx_zip::Zip;
use super::{cap_text, clean_extracted_text, ErrorCode, Extracted, ResumeError, SourceKind};
use crate::text;

/// How few non-space characters in the body makes mammoth's raw text the
/// better view (and in the side text, how few make the file unreadable).
const MIN_BODY_CHARS: usize = 20;

const BAD_DOCX: &str = "We couldn't open that Word file — it looks damaged or isn't a real .docx document. Try saving it again as .docx or PDF.";
const NO_TEXT: &str = "We couldn't find any readable text in that file. If it's a scan, upload it as a PDF or image instead.";

/// Reads a .docx that the sniffing already identified, the way
/// `extractDocx` does.
pub fn extract(bytes: &[u8]) -> Result<Extracted, ResumeError> {
    let corrupt = || ResumeError::new(ErrorCode::Corrupt, BAD_DOCX, false);
    // Preferred: the HTML view, which keeps tables and lists structured.
    let mut body = html_view(bytes).unwrap_or_default();
    if nonspace_len(&body) < MIN_BODY_CHARS {
        // The raw view when the HTML one has too little (or failed).
        body = raw_view(bytes).map_err(|_| corrupt())?;
    }
    let side = side_text(bytes, &body);
    let mut parts: Vec<&str> = Vec::new();
    parts.extend(side.head.iter().map(String::as_str));
    if !body.is_empty() {
        parts.push(&body);
    }
    parts.extend(side.tail.iter().map(String::as_str));
    let text = clean_extracted_text(&parts.join("\n\n"));
    if nonspace_len(&text) < MIN_BODY_CHARS {
        return Err(ResumeError::new(ErrorCode::NoText, NO_TEXT, false));
    }
    let (text, truncated) = cap_text(&text);
    Ok(Extracted::Text {
        text,
        source: SourceKind::Docx,
        truncated,
    })
}

/// The document as mammoth's HTML view, walked into text.
fn html_view(bytes: &[u8]) -> Result<String, ()> {
    let zip = Zip::open(bytes.to_vec())?;
    let document = docx_read::read(&zip)?;
    let html = docx_read::document_to_html(&document)?;
    Ok(html_to_text(&html))
}

/// The document as mammoth's raw text: every paragraph, double-spaced.
fn raw_view(bytes: &[u8]) -> Result<String, ()> {
    let zip = Zip::open(bytes.to_vec())?;
    let document = docx_read::read(&zip)?;
    Ok(docx_read::raw_text(&document))
}

// ─────────────────────────── the HTML walk ───────────────────────────

/// mammoth's HTML view walked into text — `htmlToText` of
/// `src/lib/resume/extract.ts`: table rows stay on one line, list items
/// get a `- `, and everything else becomes a line of its own.
pub(crate) fn html_to_text(nodes: &[Html]) -> String {
    let mut lines = Vec::new();
    walk(nodes, &mut lines);
    lines.join("\n")
}

const BLOCK_TAGS: [Tag; 8] = [
    Tag::P,
    Tag::H1,
    Tag::H2,
    Tag::H3,
    Tag::H4,
    Tag::H5,
    Tag::H6,
    Tag::Li,
];

fn walk(nodes: &[Html], lines: &mut Vec<String>) {
    for node in nodes {
        match node {
            Html::Element(Tag::Table, children) => walk_table(children, lines),
            Html::Element(Tag::Ul | Tag::Ol, children) => walk(children, lines),
            Html::Element(Tag::Li, _) => {
                let text = flat(&inline(node));
                if !text.is_empty() {
                    lines.push(format!("- {text}"));
                }
            }
            Html::Element(tag, children) if BLOCK_TAGS.contains(tag) => {
                if has_blocks(node) {
                    walk(children, lines);
                } else {
                    let text = flat(&inline(node));
                    if !text.is_empty() {
                        lines.push(text);
                    }
                }
            }
            Html::Element(_, children) => walk(children, lines),
            // A stray text node or break at this level has no line of its
            // own in the walker either.
            Html::Text(_) | Html::Br => {}
        }
    }
}

/// The rows of a table: direct `tr` children, and `tr` children of a
/// direct `thead` or `tbody`, in document order (`:scope > …` in the
/// original).
fn walk_table(children: &[Html], lines: &mut Vec<String>) {
    let mut rows: Vec<&Vec<Html>> = Vec::new();
    for child in children {
        match child {
            Html::Element(Tag::Tr, cells) => rows.push(cells),
            Html::Element(Tag::Thead, kids) | Html::Element(Tag::Tbody, kids) => {
                for kid in kids {
                    if let Html::Element(Tag::Tr, cells) = kid {
                        rows.push(cells);
                    }
                }
            }
            _ => {}
        }
    }
    for cells in rows {
        let cell_nodes: Vec<&Html> = cells
            .iter()
            .filter(|cell| matches!(cell, Html::Element(Tag::Td | Tag::Th, _)))
            .collect();
        // A data row — every cell a single short block — stays on one line;
        // a layout table (columns holding whole sections) is flattened cell
        // by cell so paragraphs are not glued together.
        let data_row = cell_nodes
            .iter()
            .all(|cell| !has_table(cell) && count_tag(cell, &[Tag::P, Tag::Li]) <= 1);
        if data_row {
            let row: Vec<String> = cell_nodes
                .iter()
                .map(|cell| flat(&inline(cell)))
                .filter(|text| !text.is_empty())
                .collect();
            if !row.is_empty() {
                lines.push(row.join(" | "));
            }
        } else {
            for cell in cell_nodes {
                walk(std::slice::from_ref(cell), lines);
            }
        }
    }
}

/// Everything a node prints inline: text, and newlines for `<br>`.
fn inline(node: &Html) -> String {
    let mut out = String::new();
    inline_into(node, &mut out);
    out
}

fn inline_into(node: &Html, out: &mut String) {
    match node {
        Html::Text(text) => out.push_str(text),
        Html::Br => out.push('\n'),
        Html::Element(_, children) => {
            for child in children {
                inline_into(child, out);
            }
        }
    }
}

/// Whether a node has a block among its descendants (`querySelector`, so
/// the node itself does not count).
fn has_blocks(node: &Html) -> bool {
    count_tag(node, &BLOCK_TAGS) > 0
}

fn has_table(node: &Html) -> bool {
    count_tag(node, &[Tag::Table]) > 0
}

/// How many descendants carry one of these tags.
fn count_tag(node: &Html, tags: &[Tag]) -> usize {
    match node {
        Html::Element(_, children) => children
            .iter()
            .map(|child| {
                let mine = match child {
                    Html::Element(tag, _) if tags.contains(tag) => 1,
                    _ => 0,
                };
                mine + count_tag(child, tags)
            })
            .sum(),
        _ => 0,
    }
}

/// `flat`: whitespace runs become one space, then the ends are trimmed,
/// as JavaScript's `replace(/\s+/g, " ").trim()` does.
fn flat(text: &str) -> String {
    text::trim(&text::collapse_whitespace(text)).to_string()
}

/// How many non-space characters a string has, counted the way JavaScript
/// counts string length (UTF-16 code units).
fn nonspace_len(text: &str) -> usize {
    text.chars()
        .filter(|ch| !text::is_space(*ch))
        .map(char::len_utf16)
        .sum()
}

// ─────────────────────────── the side text ───────────────────────────

/// Text mammoth does not return: page headers and footers first, the
/// document's text boxes last (`docxSideText`).
fn side_text(bytes: &[u8], body: &str) -> SideText {
    let mut side = SideText::default();
    let Ok(zip) = Zip::open(bytes.to_vec()) else {
        return side;
    };
    let body_norm = norm(body);
    let mut seen = std::collections::HashSet::new();
    // One try block in the original: a file that cannot be read stops the
    // rest, but what was already collected stays.
    read_side_files(&zip, &mut side, &mut seen, &body_norm);
    side
}

#[derive(Default)]
struct SideText {
    head: Vec<String>,
    tail: Vec<String>,
}

fn read_side_files(
    zip: &Zip,
    side: &mut SideText,
    seen: &mut std::collections::HashSet<String>,
    body_norm: &str,
) {
    let mut names: Vec<String> = zip
        .names()
        .into_iter()
        .filter(|name| is_header_or_footer(name))
        .collect();
    names.sort();
    for name in names {
        // A header that will not parse contributes nothing; the original's
        // DOMParser hands back an error document rather than throwing, so
        // the next file is still read.
        let Ok(root) = docx_read::parse_part(zip, &name) else {
            continue;
        };
        let into = if name.contains("header") {
            &mut side.head
        } else {
            &mut side.tail
        };
        for paragraph in root.elements_named("w:p") {
            // Only paragraphs of the header itself: one nested inside
            // another is the same text twice.
            if !paragraph.elements_named("w:p").is_empty() {
                continue;
            }
            consider(
                &docx_read::word_paragraph_text(paragraph),
                into,
                seen,
                body_norm,
            );
        }
    }
    if zip.exists("word/document.xml") {
        let Ok(root) = docx_read::parse_part(zip, "word/document.xml") else {
            return;
        };
        for text_box in root.elements_named("w:txbxContent") {
            for paragraph in text_box.elements_named("w:p") {
                consider(
                    &docx_read::word_paragraph_text(paragraph),
                    &mut side.tail,
                    seen,
                    body_norm,
                );
            }
        }
    }
}

/// `word/(header|footer)\d*.xml`.
fn is_header_or_footer(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("word/") else {
        return false;
    };
    let Some(stem) = rest.strip_suffix(".xml") else {
        return false;
    };
    let Some(digits) = stem
        .strip_prefix("header")
        .or_else(|| stem.strip_prefix("footer"))
    else {
        return false;
    };
    // `\d*`: zero or more ASCII digits.
    digits.bytes().all(|b| b.is_ascii_digit())
}

/// One line of a header, footer or text box, if it is worth showing:
/// flattened, not already seen, not a page number, not in the body.
fn consider(
    line: &str,
    into: &mut Vec<String>,
    seen: &mut std::collections::HashSet<String>,
    body_norm: &str,
) {
    let text = flat(line);
    if text.is_empty() {
        return;
    }
    let key = norm(&text);
    if seen.contains(&key) || is_page_number_line(&text) || body_norm.contains(&key) {
        return;
    }
    seen.insert(key);
    into.push(text);
}

/// `norm`: lowercased, whitespace runs to single spaces, trimmed.
fn norm(text: &str) -> String {
    text::trim(&text::collapse_whitespace(&text.to_lowercase())).to_string()
}

/// `^(?:page\s*)?\d+(?:\s*(?:of|\/)\s*\d+)?$`, case-insensitive.
fn is_page_number_line(text: &str) -> bool {
    let lower = text.to_lowercase();
    if digits_line(&lower) {
        return true;
    }
    if let Some(rest) = lower.strip_prefix("page") {
        let rest = rest.trim_start_matches(text::is_space);
        return digits_line(rest);
    }
    false
}

fn digits_line(text: &str) -> bool {
    let first = text
        .find(|ch: char| !ch.is_ascii_digit())
        .unwrap_or(text.len());
    if first == 0 {
        return false;
    }
    let rest = &text[first..];
    if rest.is_empty() {
        return true;
    }
    let rest = rest.trim_start_matches(text::is_space);
    let Some(rest) = rest.strip_prefix("of").or_else(|| rest.strip_prefix("/")) else {
        return false;
    };
    let rest = rest.trim_start_matches(text::is_space);
    let end = rest
        .find(|ch: char| !ch.is_ascii_digit())
        .unwrap_or(rest.len());
    end > 0 && end == rest.len()
}

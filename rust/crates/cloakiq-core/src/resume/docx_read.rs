//! mammoth's DOCX reader, ported: the parts of a .docx are found through
//! their relationships, read into a small document tree, and converted to
//! the HTML view the Electron app's `htmlToText` then walks.
//!
//! Ported from `node_modules/mammoth/lib/` (1.13.0): `docx-reader.js`,
//! `body-reader.js`, `styles-reader.js`, `numbering-xml.js`,
//! `relationships-reader.js`, `content-types-reader.js`,
//! `document-xml-reader.js`, `office-xml-reader.js`, `notes-reader.js`,
//! `document-to-html.js` and `options-reader.js` (the default style map).
//! Only what changes the extracted text is kept: run formatting is inline
//! and drops out, comments are never emitted (mammoth's style map has no
//! rule for a comment reference, so they are ignored), and images become
//! nothing the text walker would print — but a drawing whose relationship
//! is missing still fails the whole read, exactly as mammoth crashes on it.

use std::collections::{HashMap, HashSet};

use super::docx_dingbat;
use super::docx_xml::{self, Element, Node};
use super::docx_zip::Zip;

/// The namespace map of `office-xml-reader.js`: namespace URI to the
/// prefix mammoth's element names use.
pub(crate) const NS_MAP: &[(&str, &str)] = &[
    (
        "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
        "w",
    ),
    (
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
        "r",
    ),
    (
        "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing",
        "wp",
    ),
    ("http://schemas.openxmlformats.org/drawingml/2006/main", "a"),
    (
        "http://schemas.openxmlformats.org/drawingml/2006/picture",
        "pic",
    ),
    ("http://purl.oclc.org/ooxml/wordprocessingml/main", "w"),
    (
        "http://purl.oclc.org/ooxml/officeDocument/relationships",
        "r",
    ),
    (
        "http://purl.oclc.org/ooxml/drawingml/wordprocessingDrawing",
        "wp",
    ),
    ("http://purl.oclc.org/ooxml/drawingml/main", "a"),
    ("http://purl.oclc.org/ooxml/drawingml/picture", "pic"),
    (
        "http://schemas.openxmlformats.org/package/2006/content-types",
        "content-types",
    ),
    (
        "http://schemas.openxmlformats.org/package/2006/relationships",
        "relationships",
    ),
    (
        "http://schemas.openxmlformats.org/markup-compatibility/2006",
        "mc",
    ),
    ("urn:schemas-microsoft-com:vml", "v"),
    ("urn:schemas-microsoft-com:office:word", "office-word"),
    (
        "http://schemas.microsoft.com/office/word/2010/wordml",
        "wordml",
    ),
];

const REL_OFFICE_DOCUMENT: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";

/// What one paragraph's numbering is, as mammoth's `readNumberingProperties`
/// leaves it: the level's own index (a string, as it appears in the file)
/// and whether the format is not `bullet`.
#[derive(Debug, Clone)]
pub(crate) struct Numbering {
    level: String,
    is_ordered: bool,
}

/// A paragraph or run's style, as `readStyle` leaves it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Style {
    style_id: Option<String>,
    name: Option<String>,
}

/// The document tree: only the node kinds the text of a resume can come
/// from. (mammoth's `documents.js`.)
#[derive(Debug)]
pub(crate) enum Doc {
    Paragraph {
        children: Vec<Doc>,
        style: Style,
        numbering: Option<Numbering>,
    },
    Text(String),
    Tab,
    /// A line break (`w:br`), which the HTML view shows as `<br>`.
    LineBreak,
    /// Page and column breaks, which the HTML view drops.
    Break,
    NoteReference {
        note_type: &'static str,
        note_id: String,
    },
    Table {
        rows: Vec<Doc>,
    },
    TableRow {
        cells: Vec<Doc>,
        is_header: bool,
    },
    TableCell {
        children: Vec<Doc>,
        col_span: usize,
        /// `Some(true)` for a vertically merged continuation cell, which
        /// `calculateRowSpans` drops.
        v_merge: Option<bool>,
    },
    /// A note (footnote or endnote), only reached through the notes list.
    Note {
        body: Vec<Doc>,
    },
}

impl Doc {
    fn children(&self) -> &[Doc] {
        match self {
            Doc::Paragraph { children, .. }
            | Doc::Table { rows: children }
            | Doc::TableRow {
                cells: children, ..
            }
            | Doc::TableCell { children, .. }
            | Doc::Note { body: children } => children,
            Doc::Text(_) | Doc::Tab | Doc::LineBreak | Doc::Break | Doc::NoteReference { .. } => {
                &[]
            }
        }
    }
}

/// What one element read produced: its value, and the "extra" content
/// (mammoth's `ReadResult`) that `w:pict` puts after the paragraph it sits
/// in rather than inside it.
#[derive(Default)]
struct ReadResult {
    value: Vec<Doc>,
    extra: Vec<Doc>,
    /// mammoth's reader threw — an image relationship that does not
    /// resolve. The failure rides along until the top of the read.
    failed: bool,
}

impl ReadResult {
    fn one(doc: Doc) -> ReadResult {
        ReadResult {
            value: vec![doc],
            extra: Vec::new(),
            failed: false,
        }
    }

    fn empty() -> ReadResult {
        ReadResult::default()
    }

    fn failed() -> ReadResult {
        ReadResult {
            value: Vec::new(),
            extra: Vec::new(),
            failed: true,
        }
    }

    /// `insertExtra`: the extra content follows the value.
    fn insert_extra(mut self) -> ReadResult {
        if !self.extra.is_empty() {
            let extra = std::mem::take(&mut self.extra);
            self.value.extend(extra);
        }
        self
    }
}

fn combine(results: Vec<ReadResult>) -> ReadResult {
    let mut out = ReadResult::default();
    for result in results {
        out.value.extend(result.value);
        out.extra.extend(result.extra);
        out.failed |= result.failed;
    }
    out
}

/// The parts of the package, found the way `docx-reader.js` finds them.
struct PartPaths {
    main_document: String,
    styles: String,
    numbering: String,
    footnotes: String,
    endnotes: String,
}

/// Everything the body reader needs: the relationships of the part being
/// read, the style table, and the numbering table.
struct BodyReader<'a> {
    relationships: Relationships,
    styles: &'a Styles,
    numbering: &'a NumberingTable,
    deleted_paragraphs: Vec<Node>,
}

/// The document mammoth produced, with its notes.
pub(crate) struct Document {
    pub children: Vec<Doc>,
    notes: Notes,
}

#[derive(Default)]
struct Notes {
    /// Keyed as mammoth's `noteKey`: `"footnote-3"`.
    by_key: HashMap<String, Doc>,
}

impl Notes {
    fn resolve(&self, note_type: &str, note_id: &str) -> Option<&Doc> {
        self.by_key.get(&format!("{note_type}-{note_id}"))
    }
}

/// Reads one .docx into the document tree.
pub(crate) fn read(zip: &Zip) -> Result<Document, ()> {
    // mammoth reads the content types even though only the image lookup
    // uses them, so a broken one still fails the document.
    if zip.exists("[Content_Types].xml") {
        parse_part(zip, "[Content_Types].xml")?;
    }
    let parts = find_part_paths(zip)?;

    let styles = read_styles(zip, &parts.styles)?;
    let numbering = read_numbering(zip, &parts.numbering, &styles)?;

    let footnotes = read_notes(zip, &parts.footnotes, "footnote", &styles, &numbering)?;
    let endnotes = read_notes(zip, &parts.endnotes, "endnote", &styles, &numbering)?;
    let mut notes = Notes::default();
    for (note_id, note) in footnotes {
        notes.by_key.insert(format!("footnote-{note_id}"), note);
    }
    for (note_id, note) in endnotes {
        notes.by_key.insert(format!("endnote-{note_id}"), note);
    }

    let relationships = read_relationships_for(zip, &parts.main_document)?;
    let reader = BodyReader {
        relationships,
        styles: &styles,
        numbering: &numbering,
        deleted_paragraphs: Vec::new(),
    };
    let root = parse_part(zip, &parts.main_document)?;
    let body = root.first("w:body").ok_or(())?;
    let mut reader = reader;
    let read = reader.read_elements(&body.children);
    if read.failed {
        return Err(());
    }
    Ok(Document {
        notes,
        children: read.value,
    })
}

/// `findPartPaths`: the main document part from the package relationships,
/// then the parts related to it, each with mammoth's fallback path.
fn find_part_paths(zip: &Zip) -> Result<PartPaths, ()> {
    let package_rels = read_relationships_from(zip, "_rels/.rels")?;
    let main_document = find_part_path(
        zip,
        &package_rels,
        REL_OFFICE_DOCUMENT,
        "",
        "word/document.xml",
    );
    if !zip.exists(&main_document) {
        // "Could not find main document part. Are you sure this is a valid
        // .docx file?"
        return Err(());
    }
    let document_rels = read_relationships_for(zip, &main_document)?;
    let dirname = split_path(&main_document).0;
    let related = |name: &str| -> String {
        find_part_path(
            zip,
            &document_rels,
            &format!("{REL_OFFICE_DOCUMENT}/{name}"),
            &dirname,
            &format!("word/{name}.xml"),
        )
    };
    Ok(PartPaths {
        main_document,
        styles: related("styles"),
        numbering: related("numbering"),
        footnotes: related("footnotes"),
        endnotes: related("endnotes"),
    })
}

/// `findPartPath`: the first existing target of this relationship type,
/// relative to `base`, or the fallback path.
fn find_part_path(
    zip: &Zip,
    rels: &Relationships,
    rel_type: &str,
    base: &str,
    fallback: &str,
) -> String {
    for target in rels.targets_by_type(rel_type) {
        let joined = join_path(base, target);
        let normalised = joined.strip_prefix('/').unwrap_or(&joined).to_string();
        if zip.exists(&normalised) {
            return normalised;
        }
    }
    fallback.to_string()
}

fn split_path(path: &str) -> (String, String) {
    match path.rfind('/') {
        Some(at) => (path[..at].to_string(), path[at + 1..].to_string()),
        None => (String::new(), path.to_string()),
    }
}

/// mammoth's `joinPath`: skip empty parts, and an absolute part resets
/// everything before it.
fn join_path(base: &str, path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if !base.is_empty() {
        parts.push(base);
    }
    if path.starts_with('/') {
        parts.clear();
        parts.push(path);
    } else if !path.is_empty() {
        parts.push(path);
    }
    parts.join("/")
}

/// `<dir>/_rels/<name>.rels` for a part.
fn relationships_filename(part: &str) -> String {
    let (dirname, basename) = split_path(part);
    if dirname.is_empty() {
        format!("_rels/{basename}.rels")
    } else {
        format!("{dirname}/_rels/{basename}.rels")
    }
}

fn read_relationships_for(zip: &Zip, part: &str) -> Result<Relationships, ()> {
    read_relationships_from(zip, &relationships_filename(part))
}

fn read_relationships_from(zip: &Zip, path: &str) -> Result<Relationships, ()> {
    if !zip.exists(path) {
        return Ok(Relationships::default());
    }
    let root = parse_part(zip, path)?;
    let mut relationships = Relationships::default();
    for child in &root.children {
        if let Node::Element(element) = child {
            if element.name == "relationships:Relationship" {
                relationships.push(
                    element.attr("Id").unwrap_or("").to_string(),
                    element.attr("Type").unwrap_or("").to_string(),
                    element.attr("Target").unwrap_or("").to_string(),
                );
            }
        }
    }
    Ok(relationships)
}

/// `Relationships`: by id (last wins, as an object keyed by id would) and
/// by type in document order.
#[derive(Default)]
struct Relationships {
    target_by_id: HashMap<String, String>,
    targets_by_type: HashMap<String, Vec<String>>,
}

impl Relationships {
    fn push(&mut self, id: String, rel_type: String, target: String) {
        self.target_by_id.insert(id, target.clone());
        self.targets_by_type
            .entry(rel_type)
            .or_default()
            .push(target);
    }

    fn target_by_id(&self, id: &str) -> Option<&str> {
        self.target_by_id.get(id).map(String::as_str)
    }

    fn targets_by_type(&self, rel_type: &str) -> &[String] {
        self.targets_by_type
            .get(rel_type)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }
}

fn read_styles(zip: &Zip, path: &str) -> Result<Styles, ()> {
    if !zip.exists(path) {
        return Ok(Styles::default());
    }
    let root = parse_part(zip, path)?;
    let mut styles = Styles::default();
    for style_element in root.children_named("w:style") {
        let kind = style_element.attr("w:type").unwrap_or("");
        let style_id = style_element.attr("w:styleId").unwrap_or("").to_string();
        match kind {
            "numbering" => {
                // `readNumberingStyleElement`: the style points at a numId.
                let num_id = style_element
                    .first_or_empty("w:pPr")
                    .first_or_empty("w:numPr")
                    .first_or_empty("w:numId")
                    .attr("w:val")
                    .unwrap_or("")
                    .to_string();
                styles
                    .numbering_styles
                    .entry(style_id.clone())
                    .or_insert(NumberingStyle {
                        num_id,
                        style_id: style_id.clone(),
                    });
                styles.insert(kind, style_id, Style::default());
            }
            "paragraph" | "character" | "table" => {
                let name = style_element
                    .first("w:name")
                    .and_then(|name| name.attr("w:val"))
                    .map(str::to_string);
                styles.insert(
                    kind,
                    style_id.clone(),
                    Style {
                        style_id: Some(style_id),
                        name,
                    },
                );
            }
            _ => {}
        }
    }
    Ok(styles)
}

/// The style table, by type; the first definition of an id in a type wins
/// (ECMA-376 17.7.4.17, as mammoth implements it).
#[derive(Default)]
struct Styles {
    by_type: HashMap<String, HashMap<String, Style>>,
    numbering_styles: HashMap<String, NumberingStyle>,
}

struct NumberingStyle {
    num_id: String,
    #[allow(dead_code)]
    style_id: String,
}

impl Styles {
    fn insert(&mut self, kind: &str, style_id: String, style: Style) {
        let entry = self.by_type.entry(kind.to_string()).or_default();
        entry.entry(style_id).or_insert(style);
    }

    fn find(&self, kind: &str, style_id: &str) -> Option<&Style> {
        self.by_type.get(kind)?.get(style_id)
    }
}

fn read_numbering(zip: &Zip, path: &str, styles: &Styles) -> Result<NumberingTable, ()> {
    if !zip.exists(path) {
        return Ok(NumberingTable::default());
    }
    let root = parse_part(zip, path)?;
    let mut abstract_nums: Vec<(String, AbstractNum)> = Vec::new();
    for element in root.children_named("w:abstractNum") {
        let id = element.attr("w:abstractNumId").unwrap_or("").to_string();
        let existing = abstract_nums.iter().position(|(seen, _)| *seen == id);
        let mut levels: Vec<(String, Level)> = Vec::new();
        let mut level_without_index: Option<(String, Level)> = None;
        for level_element in element.children_named("w:lvl") {
            let is_ordered =
                level_element.first_or_empty("w:numFmt").attr("w:val") != Some("bullet");
            let paragraph_style_id = level_element
                .first_or_empty("w:pStyle")
                .attr("w:val")
                .map(str::to_string);
            let level = Level {
                is_ordered,
                paragraph_style_id,
            };
            match level_element.attr("w:ilvl") {
                Some(index) => {
                    if !levels.iter().any(|(seen, _)| seen == index) {
                        levels.push((index.to_string(), level));
                    }
                }
                None => {
                    // A level with no index is the fallback for level 0.
                    level_without_index = Some(("0".to_string(), level));
                }
            }
        }
        if let Some((index, level)) = level_without_index {
            if !levels.iter().any(|(seen, _)| *seen == index) {
                levels.push((index, level));
            }
        }
        let num_style_link = element
            .first_or_empty("w:numStyleLink")
            .attr("w:val")
            .map(str::to_string);
        let entry = (
            id,
            AbstractNum {
                levels: js_key_order(levels),
                num_style_link,
            },
        );
        match existing {
            // Reassigning an object key keeps its iteration position.
            Some(position) => abstract_nums[position] = entry,
            None => abstract_nums.push(entry),
        }
    }
    let abstract_nums = js_key_order(abstract_nums);

    let mut nums: HashMap<String, String> = HashMap::new();
    for element in root.children_named("w:num") {
        let num_id = element.attr("w:numId").unwrap_or("").to_string();
        // mammoth reads the abstractNumId without checking it exists.
        let abstract_num_id = element
            .first("w:abstractNumId")
            .and_then(|child| child.attr("w:val"))
            .ok_or(())?
            .to_string();
        nums.insert(num_id, abstract_num_id);
    }

    // `findLevelByParagraphStyleId` indexes every level of every abstract
    // number, last one winning, in the order JavaScript iterates the
    // objects: numeric keys first in ascending order, then the rest as they
    // were written.
    let mut by_style: HashMap<String, (String, Level)> = HashMap::new();
    for (_, abstract_num) in &abstract_nums {
        for (index, level) in &abstract_num.levels {
            if let Some(style_id) = &level.paragraph_style_id {
                by_style.insert(style_id.clone(), (index.clone(), level.clone()));
            }
        }
    }

    Ok(NumberingTable {
        nums,
        abstract_nums,
        by_style,
        numbering_styles: styles
            .numbering_styles
            .iter()
            .map(|(link, style)| (link.clone(), style.num_id.clone()))
            .collect(),
    })
}

#[derive(Clone)]
struct Level {
    is_ordered: bool,
    paragraph_style_id: Option<String>,
}

struct AbstractNum {
    levels: Vec<(String, Level)>,
    num_style_link: Option<String>,
}

#[derive(Default)]
struct NumberingTable {
    nums: HashMap<String, String>,
    abstract_nums: Vec<(String, AbstractNum)>,
    by_style: HashMap<String, (String, Level)>,
    /// `numberingStyles`: each numbering style to the number it points at,
    /// which `findLevel` follows when a level links through one.
    numbering_styles: HashMap<String, String>,
}

impl NumberingTable {
    /// `findLevel`, with mammoth's cycle guard across numStyleLink hops.
    fn find_level(&self, num_id: &str, level: &str) -> Option<Numbering> {
        let mut seen: HashSet<&str> = HashSet::new();
        let mut current = num_id;
        loop {
            if !seen.insert(current) {
                return None;
            }
            let abstract_id = self.nums.get(current)?;
            let abstract_num = self
                .abstract_nums
                .iter()
                .find(|(id, _)| id == abstract_id)
                .map(|(_, num)| num)?;
            match &abstract_num.num_style_link {
                None => {
                    let found = abstract_num
                        .levels
                        .iter()
                        .find(|(index, _)| index == level)?
                        .1
                        .clone();
                    return Some(Numbering {
                        level: level.to_string(),
                        is_ordered: found.is_ordered,
                    });
                }
                Some(link) => {
                    current = self.numbering_styles.get(link)?;
                }
            }
        }
    }

    fn find_level_by_style(&self, style_id: &str) -> Option<Numbering> {
        let (index, level) = self.by_style.get(style_id)?;
        Some(Numbering {
            level: index.clone(),
            is_ordered: level.is_ordered,
        })
    }
}

/// Sort a list of `(key, value)` the way JavaScript iterates an object's
/// keys: array-index keys (canonical, less than 2^32 - 1) first in
/// ascending numeric order, everything else in insertion order.
fn js_key_order<T>(entries: Vec<(String, T)>) -> Vec<(String, T)> {
    let mut indexed: Vec<(u64, usize, (String, T))> = Vec::new();
    let mut rest: Vec<(String, T)> = Vec::new();
    for (position, entry) in entries.into_iter().enumerate() {
        match parse_array_index(&entry.0) {
            Some(index) => indexed.push((index, position, entry)),
            None => rest.push(entry),
        }
    }
    indexed.sort_by_key(|(index, position, _)| (*index, *position));
    indexed
        .into_iter()
        .map(|(_, _, entry)| entry)
        .chain(rest)
        .collect()
}

fn parse_array_index(key: &str) -> Option<u64> {
    if key.is_empty() || !key.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if key.len() > 1 && key.starts_with('0') {
        return None;
    }
    let index: u64 = key.parse().ok()?;
    if index >= u32::MAX as u64 {
        return None;
    }
    Some(index)
}

fn read_notes(
    zip: &Zip,
    path: &str,
    note_type: &str,
    styles: &Styles,
    numbering: &NumberingTable,
) -> Result<Vec<(String, Doc)>, ()> {
    if !zip.exists(path) {
        return Ok(Vec::new());
    }
    let relationships = read_relationships_for(zip, path)?;
    let mut reader = BodyReader {
        relationships,
        styles,
        numbering,
        deleted_paragraphs: Vec::new(),
    };
    let root = parse_part(zip, path)?;
    let mut notes = Vec::new();
    for element in root.children_named(&format!("w:{note_type}")) {
        let kind = element.attr("w:type").unwrap_or("");
        if kind == "continuationSeparator" || kind == "separator" {
            continue;
        }
        let note_id = element.attr("w:id").unwrap_or("").to_string();
        let body = reader.read_elements(&element.children);
        if body.failed {
            return Err(());
        }
        notes.push((note_id, Doc::Note { body: body.value }));
    }
    Ok(notes)
}

pub(crate) fn parse_part(zip: &Zip, path: &str) -> Result<Element, ()> {
    let bytes = zip.read(path)?;
    let text = String::from_utf8_lossy(&bytes);
    let root = docx_xml::parse(&text, NS_MAP)?;
    Ok(collapse_alternate_content(root))
}

/// `office-xml-reader.js`'s `collapseAlternateContent`: an
/// `mc:AlternateContent` anywhere is replaced by its `mc:Fallback`'s
/// children (the Choice is never read).
fn collapse_alternate_content(mut root: Element) -> Element {
    if root.name == "mc:AlternateContent" {
        let fallback = root.first_or_empty("mc:Fallback");
        return fallback
            .children
            .iter()
            .find_map(|child| match child {
                Node::Element(element) => Some(element.clone()),
                _ => None,
            })
            .unwrap_or_else(|| Element {
                name: String::new(),
                attrs: Vec::new(),
                children: Vec::new(),
            });
    }
    let mut children = Vec::with_capacity(root.children.len());
    for child in std::mem::take(&mut root.children) {
        match child {
            Node::Element(element) if element.name == "mc:AlternateContent" => {
                let fallback = element.first_or_empty("mc:Fallback");
                children.extend(fallback.children.iter().cloned());
            }
            Node::Element(element) => {
                children.push(Node::Element(collapse_alternate_content(element)))
            }
            other => children.push(other),
        }
    }
    root.children = children;
    root
}

impl BodyReader<'_> {
    fn read_elements(&mut self, nodes: &[Node]) -> ReadResult {
        let mut results = Vec::new();
        for node in nodes {
            if let Node::Element(element) = node {
                results.push(self.read_element(element));
            }
        }
        combine(results)
    }

    fn read_element(&mut self, element: &Element) -> ReadResult {
        match element.name.as_str() {
            "w:p" => self.read_paragraph(element),
            "w:r" => self.read_run(element),
            "w:t" => match element.text() {
                Ok(text) => ReadResult::one(Doc::Text(text)),
                // `text()` needs exactly one text child; a comment or
                // CDATA section between two runs (both dropped when the
                // tree is converted) leaves two, and mammoth throws.
                Err(()) => ReadResult::failed(),
            },
            "w:instrText" => {
                // The instruction is never printed, but a malformed one
                // still throws in mammoth.
                match element.text() {
                    Ok(_) => ReadResult::empty(),
                    Err(()) => ReadResult::failed(),
                }
            }
            "w:tab" => ReadResult::one(Doc::Tab),
            "w:br" => match element.attr("w:type") {
                None | Some("textWrapping") => ReadResult::one(Doc::LineBreak),
                Some("page") | Some("column") => ReadResult::one(Doc::Break),
                Some(_) => ReadResult::empty(),
            },
            "w:noBreakHyphen" => ReadResult::one(Doc::Text("\u{2011}".to_string())),
            "w:softHyphen" => ReadResult::one(Doc::Text("\u{ad}".to_string())),
            "w:sym" => self.read_symbol(element),
            "w:tbl" => self.read_table(element),
            "w:tr" => self.read_table_row(element),
            "w:tc" => self.read_table_cell(element),
            "w:footnoteReference" => ReadResult::one(Doc::NoteReference {
                note_type: "footnote",
                note_id: element.attr("w:id").unwrap_or("").to_string(),
            }),
            "w:endnoteReference" => ReadResult::one(Doc::NoteReference {
                note_type: "endnote",
                note_id: element.attr("w:id").unwrap_or("").to_string(),
            }),
            "w:sdt" => self.read_sdt(element),
            "w:pict" => {
                // `toExtra`: the picture's content follows the paragraph it
                // sits in rather than joining the paragraph's children.
                let children = self.read_elements(&element.children);
                ReadResult {
                    value: Vec::new(),
                    extra: children.value,
                    failed: children.failed,
                }
            }
            "mc:AlternateContent" => {
                self.read_elements(&element.first_or_empty("mc:Fallback").children)
            }
            "wp:inline" | "wp:anchor" => self.read_drawing(element),
            "v:imagedata" => self.read_image_data(element),
            // Children read straight through: customXml, ins, moveTo and
            // friends, object, smartTag, drawing, the VML shapes, and the
            // text box content.
            "w:customXml"
            | "w:ins"
            | "w:moveFromRangeEnd"
            | "w:moveFromRangeStart"
            | "w:moveTo"
            | "w:moveToRangeEnd"
            | "w:moveToRangeStart"
            | "w:object"
            | "w:smartTag"
            | "w:drawing"
            | "v:roundrect"
            | "v:shape"
            | "v:textbox"
            | "v:group"
            | "v:rect"
            | "w:txbxContent"
            | "w:hyperlink" => self.read_elements(&element.children),
            // Ignored outright (mammoth's `ignoreElements`), and everything
            // else: an unrecognised element is a warning that does not stop
            // the read.
            _ => ReadResult::empty(),
        }
    }

    fn read_symbol(&self, element: &Element) -> ReadResult {
        let font = element.attr("w:font").unwrap_or("");
        let char_code = element.attr("w:char").unwrap_or("");
        // `dingbat-to-unicode`'s `hex`: the font name uppercased, the code
        // parsed as hexadecimal, then — for a `F0xx` code the table does not
        // have — the low byte tried on its own.
        let font_upper = font.to_uppercase();
        let mut code = parse_hex(char_code);
        let mut found = code.and_then(|code| docx_dingbat::glyph(&font_upper, code));
        if found.is_none() && char_code.len() == 4 && char_code.starts_with("F0") {
            code = parse_hex(&char_code[2..]);
            found = code.and_then(|code| docx_dingbat::glyph(&font_upper, code));
        }
        match found.and_then(char::from_u32) {
            Some(ch) => ReadResult::one(Doc::Text(ch.to_string())),
            // mammoth warns and drops the character; the warning does not
            // stop the read.
            None => ReadResult::empty(),
        }
    }

    fn read_paragraph(&mut self, element: &Element) -> ReadResult {
        let properties = element.first_or_empty("w:pPr");
        let is_deleted = properties.first_or_empty("w:rPr").first("w:del").is_some();
        if is_deleted {
            // 17.13.5.15: a deleted paragraph's contents join the next one.
            self.deleted_paragraphs
                .extend(element.children.iter().cloned());
            return ReadResult::empty();
        }
        let mut children_nodes: Vec<Node> = Vec::new();
        if !self.deleted_paragraphs.is_empty() {
            children_nodes.append(&mut self.deleted_paragraphs);
        }
        children_nodes.extend(element.children.iter().cloned());

        let style = self.read_style(properties, "w:pStyle", "paragraph");
        let numbering = read_numbering_properties(
            style.style_id.as_deref(),
            properties.first_or_empty("w:numPr"),
            self.numbering,
        );
        let children = self.read_elements(&children_nodes);
        let ReadResult {
            value,
            extra,
            failed,
        } = children;
        ReadResult {
            value: vec![Doc::Paragraph {
                children: value,
                style,
                numbering,
            }],
            extra,
            failed,
        }
        .insert_extra()
    }

    fn read_run(&mut self, element: &Element) -> ReadResult {
        // Run properties change only how the text looks, never which
        // characters the text holds, so they are not read.
        self.read_elements(&element.children)
    }

    fn read_style(&self, element: &Element, tag: &str, kind: &str) -> Style {
        let Some(style_element) = element.first(tag) else {
            return Style::default();
        };
        let Some(style_id) = style_element.attr("w:val") else {
            return Style::default();
        };
        let name = self
            .styles
            .find(kind, style_id)
            .and_then(|style| style.name.clone());
        // An id with no definition is a warning, which does not stop the
        // read; the name simply stays empty.
        Style {
            style_id: Some(style_id.to_string()),
            name,
        }
    }

    fn read_sdt(&mut self, element: &Element) -> ReadResult {
        let content = self.read_elements(&element.first_or_empty("w:sdtContent").children);
        let has_checkbox = element
            .first_or_empty("w:sdtPr")
            .first("wordml:checkbox")
            .is_some();
        if !has_checkbox {
            return content;
        }
        // A checkbox's first real character is the box itself, which the
        // text walker prints as nothing; with no character at all the whole
        // content becomes the box.
        let mut replaced = false;
        let mut value = Vec::with_capacity(content.value.len());
        for doc in content.value {
            let doc = replace_first_text(doc, &mut replaced);
            value.push(doc);
        }
        let extra = content.extra;
        let failed = content.failed;
        if !replaced {
            return ReadResult {
                value: Vec::new(),
                extra,
                failed,
            };
        }
        ReadResult {
            value,
            extra,
            failed,
        }
    }

    fn read_table(&mut self, element: &Element) -> ReadResult {
        let mut children = self.read_elements(&element.children);
        calculate_row_spans(&mut children.value);
        ReadResult::one(Doc::Table {
            rows: children.value,
        })
    }

    fn read_table_row(&mut self, element: &Element) -> ReadResult {
        let properties = element.first_or_empty("w:trPr");
        if properties.first("w:del").is_some() {
            // A deleted row is not in the table at all.
            return ReadResult::empty();
        }
        let is_header = properties.first("w:tblHeader").is_some();
        let cells = self.read_elements(&element.children);
        ReadResult::one(Doc::TableRow {
            cells: cells.value,
            is_header,
        })
    }

    fn read_table_cell(&mut self, element: &Element) -> ReadResult {
        let children = self.read_elements(&element.children);
        let properties = element.first_or_empty("w:tcPr");
        let col_span = properties
            .first_or_empty("w:gridSpan")
            .attr("w:val")
            .and_then(parse_decimal)
            .unwrap_or(1);
        let v_merge = properties
            .first("w:vMerge")
            .map(|merge| matches!(merge.attr("w:val"), None | Some("continue")));
        ReadResult::one(Doc::TableCell {
            children: children.value,
            col_span,
            v_merge,
        })
    }

    /// `readDrawingElement`: the chain of direct children down to the
    /// `a:blip`, and then the relationship that names the image — which,
    /// when it is missing, is where mammoth crashes.
    fn read_drawing(&mut self, element: &Element) -> ReadResult {
        let graphic = element.first("a:graphic");
        let graphic_data = graphic.and_then(|node| node.first("a:graphicData"));
        let pic = graphic_data.and_then(|node| node.first("pic:pic"));
        let blip_fill = pic.and_then(|node| node.first("pic:blipFill"));
        let blips: Vec<&Element> = blip_fill
            .into_iter()
            .filter_map(|node| node.first("a:blip"))
            .collect();
        let mut results = Vec::new();
        for blip in blips {
            results.push(self.read_blip(blip));
        }
        combine(results)
    }

    fn read_blip(&mut self, blip: &Element) -> ReadResult {
        if let Some(embed) = blip.attr("r:embed") {
            // `findEmbeddedImageFile` resolves the target before the image
            // is ever read, and an unknown relationship throws.
            let Some(target) = self.relationships.target_by_id(embed) else {
                return ReadResult::failed();
            };
            let _path = uri_to_zip_entry_name("word", target);
            return image_result();
        }
        if let Some(link) = blip.attr("r:link") {
            // An external link is only resolved when the image is read,
            // which the Electron app's convertImage hook never does.
            let _target = self.relationships.target_by_id(link);
            return image_result();
        }
        // No relationship at all: a warning, and no image.
        ReadResult::empty()
    }

    fn read_image_data(&mut self, element: &Element) -> ReadResult {
        match element.attr("r:id") {
            Some(id) => {
                let Some(target) = self.relationships.target_by_id(id) else {
                    return ReadResult::failed();
                };
                let _path = uri_to_zip_entry_name("word", target);
                image_result()
            }
            None => ReadResult::empty(),
        }
    }
}

/// The image node: dropped by the text walker, and never read from the
/// archive (the Electron app's convertImage hook returns an empty source).
fn image_result() -> ReadResult {
    ReadResult::empty()
}

/// The chain `uriToZipEntryName` walks: a target relative to `word`, or
/// absolute from the package root.
fn uri_to_zip_entry_name(base: &str, uri: &str) -> String {
    if let Some(rest) = uri.strip_prefix('/') {
        rest.to_string()
    } else {
        format!("{base}/{uri}")
    }
}

/// The first non-empty text of a checkbox's content becomes the box.
fn replace_first_text(doc: Doc, replaced: &mut bool) -> Doc {
    if *replaced {
        return doc;
    }
    match doc {
        Doc::Text(text) if !text.is_empty() => {
            *replaced = true;
            Doc::Text(String::new())
        }
        Doc::Paragraph {
            children,
            style,
            numbering,
        } => Doc::Paragraph {
            children: children
                .into_iter()
                .map(|child| replace_first_text(child, replaced))
                .collect(),
            style,
            numbering,
        },
        Doc::Table { rows } => Doc::Table {
            rows: rows
                .into_iter()
                .map(|row| replace_first_text(row, replaced))
                .collect(),
        },
        Doc::TableRow { cells, is_header } => Doc::TableRow {
            cells: cells
                .into_iter()
                .map(|cell| replace_first_text(cell, replaced))
                .collect(),
            is_header,
        },
        Doc::TableCell {
            children,
            col_span,
            v_merge,
        } => Doc::TableCell {
            children: children
                .into_iter()
                .map(|child| replace_first_text(child, replaced))
                .collect(),
            col_span,
            v_merge,
        },
        Doc::Note { body } => Doc::Note {
            body: body
                .into_iter()
                .map(|child| replace_first_text(child, replaced))
                .collect(),
        },
        other => other,
    }
}

/// `calculateRowSpans`: a vertically merged continuation cell is folded
/// into the cell above it and then dropped, taking its text with it —
/// unless the table's rows are not what mammoth expects, in which case the
/// merging is skipped entirely.
fn calculate_row_spans(rows: &mut [Doc]) {
    let unexpected_rows = rows.iter().any(|row| !matches!(row, Doc::TableRow { .. }));
    let unexpected_cells = rows.iter().any(|row| match row {
        Doc::TableRow { cells, .. } => cells
            .iter()
            .any(|cell| !matches!(cell, Doc::TableCell { .. })),
        _ => false,
    });
    if unexpected_rows || unexpected_cells {
        return;
    }
    let mut columns: HashSet<usize> = HashSet::new();
    for row in rows.iter_mut() {
        let Doc::TableRow { cells, .. } = row else {
            continue;
        };
        let mut index = 0usize;
        for cell in cells.iter_mut() {
            let Doc::TableCell {
                col_span, v_merge, ..
            } = cell
            else {
                continue;
            };
            if *v_merge == Some(true) && columns.contains(&index) {
                // Continues the cell above: dropped below.
            } else {
                columns.insert(index);
                *v_merge = Some(false);
            }
            index += *col_span;
        }
    }
    for row in rows.iter_mut() {
        if let Doc::TableRow { cells, .. } = row {
            cells.retain(|cell| {
                !matches!(
                    cell,
                    Doc::TableCell {
                        v_merge: Some(true),
                        ..
                    }
                )
            });
        }
    }
}

/// `readNumberingProperties`: the paragraph's own numPr, else the numbering
/// style its paragraph style points at, else level 0 of its numId.
fn read_numbering_properties(
    style_id: Option<&str>,
    num_pr: &Element,
    numbering: &NumberingTable,
) -> Option<Numbering> {
    let level = num_pr.first_or_empty("w:ilvl").attr("w:val");
    let num_id = num_pr.first_or_empty("w:numId").attr("w:val");
    if let (Some(level), Some(num_id)) = (level, num_id) {
        return numbering.find_level(num_id, level);
    }
    if let Some(style_id) = style_id {
        if numbering.by_style.contains_key(style_id) {
            return numbering.find_level_by_style(style_id);
        }
    }
    if let Some(num_id) = num_id {
        return numbering.find_level(num_id, "0");
    }
    None
}

/// `Element.text()`-style reading of a paragraph for the page-header
/// walker (`wordParagraphText` in `extract.ts`): `w:t` text, tabs, line
/// breaks — and nothing from `w:instrText` or `w:delText`.
pub(crate) fn word_paragraph_text(element: &Element) -> String {
    let mut out = String::new();
    walk_word_text(element, &mut out);
    out
}

fn walk_word_text(element: &Element, out: &mut String) {
    for child in &element.children {
        let Node::Element(child) = child else {
            continue;
        };
        if child.name.starts_with("w:") {
            match child.name.as_str() {
                "w:t" => out.push_str(&child.text_content()),
                "w:tab" => out.push('\t'),
                "w:br" | "w:cr" => out.push('\n'),
                "w:instrText" | "w:delText" => {}
                _ => walk_word_text(child, out),
            }
        } else {
            walk_word_text(child, out);
        }
    }
}

/// mammoth's `raw-text.js`: the second way to read a document, when the
/// HTML view could not be built.
pub(crate) fn raw_text(document: &Document) -> String {
    let mut out = String::new();
    for child in &document.children {
        raw_of(child, &mut out);
    }
    out
}

fn raw_of(doc: &Doc, out: &mut String) {
    match doc {
        Doc::Text(text) => out.push_str(text),
        Doc::Tab => out.push('\t'),
        other => {
            for child in other.children() {
                raw_of(child, out);
            }
            if matches!(other, Doc::Paragraph { .. }) {
                out.push_str("\n\n");
            }
        }
    }
}

/// What the HTML view of the document is, as the parts `htmlToText` walks.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Html {
    Text(String),
    /// `<br>`, which the walker turns into a newline.
    Br,
    Element(Tag, Vec<Html>),
}

/// The tags mammoth's default style map can produce and `htmlToText`
/// looks at. Inline wrappers (strong, em, a, sup, …) never change which
/// characters the walker prints, so they are not modelled.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Tag {
    P,
    H1,
    H2,
    H3,
    H4,
    H5,
    H6,
    Ul,
    Ol,
    Li,
    Table,
    Thead,
    Tbody,
    Tr,
    Td,
    Th,
}

/// The HTML view of the whole document, notes appended as mammoth does.
pub(crate) fn document_to_html(document: &Document) -> Result<Vec<Html>, ()> {
    let mut note_number = 0usize;
    let mut note_references: Vec<(&'static str, String)> = Vec::new();
    let body = convert_elements(
        &document.children,
        &mut note_references,
        &mut note_number,
        false,
    )?;
    // mammoth resolves every reference once the body is done, and a
    // reference with no note behind it crashes its converter.
    let references = std::mem::take(&mut note_references);
    let mut notes = Vec::new();
    for (note_type, note_id) in &references {
        let note = document.notes.resolve(note_type, note_id).ok_or(())?;
        // A note body may reference further notes; those go into a list
        // mammoth never reads again, but their numbers keep counting.
        let mut extra = Vec::new();
        notes.extend(convert(note, &mut extra, &mut note_number, false)?);
    }
    let mut out = body;
    if !notes.is_empty() {
        // mammoth's fresh `<ol>` of the resolved notes.
        out.push(Raw::element(Tag::Ol, notes));
    }
    Ok(simplify(out))
}

/// A converted node before mammoth's `Html.simplify`: the merge rules need
/// to know which tags an element may join (`ul|ol` in the list paths) and
/// whether it starts a fresh element (`:fresh`).
pub(crate) enum Raw {
    Text(String),
    Br,
    Element {
        tag: Tag,
        /// The path listed `ul|ol`: the element joins a preceding `ul` or
        /// `ol`, and writes `ul` when nothing precedes it.
        any_list: bool,
        fresh: bool,
        children: Vec<Raw>,
    },
}

impl Raw {
    /// An element from a fresh path — every tag outside the list rules.
    fn element(tag: Tag, children: Vec<Raw>) -> Raw {
        Raw::Element {
            tag,
            any_list: false,
            fresh: true,
            children,
        }
    }
}

/// `Html.simplify`: contentless elements disappear first, then siblings
/// merge the way `appendChild` merges them — a non-fresh element joins the
/// previous sibling of a matching tag, and each of its children is offered
/// to the (possibly merged) last child in turn. Fresh elements always
/// start their own.
fn simplify(nodes: Vec<Raw>) -> Vec<Html> {
    let mut merged: Vec<Raw> = Vec::new();
    for node in remove_empty(nodes) {
        append_raw(&mut merged, node);
    }
    merged.into_iter().map(raw_to_html).collect()
}

fn remove_empty(nodes: Vec<Raw>) -> Vec<Raw> {
    let mut out = Vec::new();
    for node in nodes {
        match node {
            Raw::Text(text) if text.is_empty() => {}
            Raw::Text(text) => out.push(Raw::Text(text)),
            Raw::Br => out.push(Raw::Br),
            Raw::Element {
                tag,
                any_list,
                fresh,
                children,
            } => {
                // Images are the only void elements mammoth keeps when
                // empty, and they are never read into this tree.
                let children = remove_empty(children);
                if !children.is_empty() {
                    out.push(Raw::Element {
                        tag,
                        any_list,
                        fresh,
                        children,
                    });
                }
            }
        }
    }
    out
}

/// `appendChild` of `simplify.js`, on the raw tree so the flags survive.
fn append_raw(into: &mut Vec<Raw>, child: Raw) {
    let child = match child {
        Raw::Element {
            tag,
            any_list,
            fresh: false,
            children,
        } => {
            let joins = match into.last() {
                Some(Raw::Element { tag: last_tag, .. }) => {
                    if any_list {
                        matches!(last_tag, Tag::Ul | Tag::Ol)
                    } else {
                        *last_tag == tag
                    }
                }
                _ => false,
            };
            if joins {
                if let Some(Raw::Element {
                    children: last_children,
                    ..
                }) = into.last_mut()
                {
                    let mut merged = std::mem::take(last_children);
                    for grand_child in children {
                        append_raw(&mut merged, grand_child);
                    }
                    *last_children = merged;
                }
                return;
            }
            Raw::Element {
                tag,
                any_list,
                fresh: false,
                children,
            }
        }
        other => other,
    };
    into.push(child);
}

fn raw_to_html(raw: Raw) -> Html {
    match raw {
        Raw::Text(text) => Html::Text(text),
        Raw::Br => Html::Br,
        Raw::Element { tag, children, .. } => {
            Html::Element(tag, children.into_iter().map(raw_to_html).collect())
        }
    }
}

fn convert_elements(
    docs: &[Doc],
    note_references: &mut Vec<(&'static str, String)>,
    note_number: &mut usize,
    is_table_header: bool,
) -> Result<Vec<Raw>, ()> {
    let mut out = Vec::new();
    for doc in docs {
        out.extend(convert(doc, note_references, note_number, is_table_header)?);
    }
    Ok(out)
}

fn convert(
    doc: &Doc,
    note_references: &mut Vec<(&'static str, String)>,
    note_number: &mut usize,
    is_table_header: bool,
) -> Result<Vec<Raw>, ()> {
    match doc {
        Doc::Paragraph {
            children,
            style,
            numbering,
        } => {
            let content =
                convert_elements(children, note_references, note_number, is_table_header)?;
            Ok(vec![paragraph_element(style, numbering, content)])
        }
        Doc::Text(text) => Ok(vec![Raw::Text(text.clone())]),
        Doc::Tab => Ok(vec![Raw::Text("\t".to_string())]),
        Doc::LineBreak => Ok(vec![Raw::Br]),
        Doc::Break => Ok(Vec::new()),
        Doc::NoteReference { note_type, note_id } => {
            note_references.push((note_type, note_id.clone()));
            *note_number += 1;
            Ok(vec![Raw::Text(format!("[{note_number}]"))])
        }
        Doc::Table { rows } => {
            // mammoth's `convertTableChildren`: rows before the first
            // non-header row form the head, the rest the body (with the
            // `!child.type === tableRow` precedence bug folded in — the
            // first non-header row is what it finds).
            let body_index = rows
                .iter()
                .position(|row| {
                    !matches!(
                        row,
                        Doc::TableRow {
                            is_header: true,
                            ..
                        }
                    )
                })
                .unwrap_or(rows.len());
            let children = if body_index == 0 {
                convert_elements(rows, note_references, note_number, false)?
            } else {
                let head =
                    convert_elements(&rows[..body_index], note_references, note_number, true)?;
                let body =
                    convert_elements(&rows[body_index..], note_references, note_number, false)?;
                vec![
                    Raw::element(Tag::Thead, head),
                    Raw::element(Tag::Tbody, body),
                ]
            };
            Ok(vec![Raw::element(Tag::Table, children)])
        }
        Doc::TableRow { cells, .. } => {
            let children = convert_elements(cells, note_references, note_number, is_table_header)?;
            Ok(vec![Raw::element(Tag::Tr, children)])
        }
        Doc::TableCell { children, .. } => {
            let children =
                convert_elements(children, note_references, note_number, is_table_header)?;
            let tag = if is_table_header { Tag::Th } else { Tag::Td };
            Ok(vec![Raw::element(tag, children)])
        }
        Doc::Note { body } => {
            // The note's paragraphs, then mammoth's back link, which the
            // walker prints as a trailing arrow.
            let mut children = convert_elements(body, note_references, note_number, false)?;
            children.push(Raw::Text(" ".to_string()));
            children.push(Raw::Text("\u{2191}".to_string()));
            Ok(vec![Raw::element(Tag::Li, children)])
        }
    }
}

/// `htmlPathForParagraph`: the default style map, first match wins — and
/// for a list, the path's chain of wrappers (`ul > li:fresh` at level 1,
/// `ul|ol > li > … > ul|ol > li:fresh` deeper), whose outer elements are
/// not fresh so that consecutive items merge the way mammoth's simplify
/// merges them.
fn paragraph_element(style: &Style, numbering: &Option<Numbering>, content: Vec<Raw>) -> Raw {
    let tag = paragraph_tag(style, numbering);
    if matches!(tag, Tag::Ul | Tag::Ol) {
        // The path's depth is one past the index level: `unordered-list(1)`
        // is a single `ul > li:fresh`, and each further level wraps once
        // more. The list rules only match index levels 0 to 4, so the depth
        // is 1 to 5.
        let depth = numbering
            .as_ref()
            .and_then(list_level)
            .map_or(1, |level| (level + 1).clamp(1, 5));
        return list_path(
            depth,
            numbering.as_ref().is_some_and(|n| n.is_ordered),
            content,
        );
    }
    Raw::element(tag, content)
}

fn list_path(level: usize, ordered: bool, content: Vec<Raw>) -> Raw {
    let exact = if ordered { Tag::Ol } else { Tag::Ul };
    // The innermost `li:fresh` holds the paragraph's content.
    let mut node = Raw::Element {
        tag: Tag::Li,
        any_list: false,
        fresh: true,
        children: content,
    };
    node = Raw::Element {
        tag: exact,
        any_list: false,
        fresh: false,
        children: vec![node],
    };
    if level == 1 {
        return node;
    }
    // Every level outwards: a non-fresh `li` inside a non-fresh `ul|ol`.
    for _ in 0..(level - 1) {
        node = Raw::Element {
            tag: Tag::Li,
            any_list: false,
            fresh: false,
            children: vec![node],
        };
        node = Raw::Element {
            tag: Tag::Ul,
            any_list: true,
            fresh: false,
            children: vec![node],
        };
    }
    node
}

fn paragraph_tag(style: &Style, numbering: &Option<Numbering>) -> Tag {
    // `p.Heading1` … `p.Heading6`, by style id (exact, as mammoth's
    // strict equality is).
    if let Some(id) = &style.style_id {
        if let Some(level) = heading_by_id(id) {
            return heading(level);
        }
    }
    // `p[style-name='Heading 1']` … `p[style-name='heading 6']`, by name
    // (case-insensitive, as mammoth's equalTo is).
    if let Some(name) = &style.name {
        if let Some(level) = heading_by_name(name) {
            return heading(level);
        }
    }
    // Apple Pages: the style id `Heading`, then the name `Heading`.
    if style.style_id.as_deref() == Some("Heading") {
        return Tag::H1;
    }
    if let Some(name) = &style.name {
        if name.to_uppercase() == "HEADING" {
            return Tag::H1;
        }
        // The footnote, endnote and annotation styles: paragraphs in them
        // are plain, and this rule comes before the list rules.
        if matches!(
            name.to_uppercase().as_str(),
            "FOOTNOTE TEXT" | "ENDNOTE TEXT" | "ANNOTATION TEXT" | "FOOTNOTE" | "ENDNOTE"
        ) {
            return Tag::P;
        }
    }
    // `p:unordered-list(n)` / `p:ordered-list(n)` for levels 1 to 5 — the
    // style reader stores `levelNumber - 1`, so the rules cover the index
    // levels 0 to 4, and a level at 5 or past it stays a plain paragraph.
    if let Some(numbering) = numbering {
        if let Some(level) = list_level(numbering) {
            if (0..5).contains(&level) {
                // Numbered lists are an `<ol>`, the rest `<ul>` — both walk
                // the same way afterwards.
                return if numbering.is_ordered {
                    Tag::Ol
                } else {
                    Tag::Ul
                };
            }
        }
    }
    Tag::P
}

fn heading(level: usize) -> Tag {
    match level {
        1 => Tag::H1,
        2 => Tag::H2,
        3 => Tag::H3,
        4 => Tag::H4,
        5 => Tag::H5,
        _ => Tag::H6,
    }
}

fn heading_by_id(style_id: &str) -> Option<usize> {
    let digits = style_id.strip_prefix("Heading")?;
    if digits.len() != 1 {
        return None;
    }
    let level: usize = digits.parse().ok()?;
    if (1..=6).contains(&level) {
        Some(level)
    } else {
        None
    }
}

fn heading_by_name(name: &str) -> Option<usize> {
    let upper = name.to_uppercase();
    let rest = upper.strip_prefix("HEADING ")?;
    if rest.len() == 1 {
        let level: usize = rest.parse().ok()?;
        if (1..=6).contains(&level) {
            return Some(level);
        }
    }
    None
}

/// The level a list rule matches against: the level index as a number,
/// with JavaScript's `==` between the file's string and the rule's number
/// (so `""` counts as 0 and `"1.0"` as 1).
fn list_level(numbering: &Numbering) -> Option<usize> {
    js_number(&numbering.level)
}

/// JavaScript's `Number(value)` for the small integers that appear as
/// level indexes: `""` is 0, whitespace is trimmed, and anything else
/// that does not parse is not a number at all.
fn js_number(value: &str) -> Option<usize> {
    let trimmed = value.trim_matches(|c: char| c.is_whitespace());
    if trimmed.is_empty() {
        return Some(0);
    }
    let parsed: f64 = trimmed.parse().ok()?;
    if parsed < 0.0 || parsed.fract() != 0.0 {
        return None;
    }
    if parsed > usize::MAX as f64 {
        return None;
    }
    Some(parsed as usize)
}

/// `parseInstrText`'s decimal parse for `w:gridSpan` (`parseInt(value,
/// 10)`): leading digits, or nothing.
fn parse_decimal(value: &str) -> Option<usize> {
    let digits: String = value
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        return None;
    }
    digits.parse().ok()
}

/// `dingbat-to-unicode`'s `parseInt(hex, 16)`: optional sign, `0x`
/// prefix, leading digits in base 16, trailing text ignored, nothing at
/// all is not a number.
fn parse_hex(value: &str) -> Option<u32> {
    let mut rest = value.trim_start();
    let negative = if let Some(stripped) = rest.strip_prefix('-') {
        rest = stripped;
        true
    } else if let Some(stripped) = rest.strip_prefix('+') {
        rest = stripped;
        false
    } else {
        false
    };
    if negative {
        return None; // a negative code point is not a character
    }
    let rest = rest
        .strip_prefix("0x")
        .or_else(|| rest.strip_prefix("0X"))
        .unwrap_or(rest);
    let digits: String = rest.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
    if digits.is_empty() {
        return None;
    }
    u32::from_str_radix(&digits, 16).ok()
}

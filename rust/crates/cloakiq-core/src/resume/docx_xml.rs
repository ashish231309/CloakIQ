//! Reading a WordprocessingML part into a tree, failing the way mammoth's
//! parser (@xmldom/xmldom 0.8.11) fails.
//!
//! mammoth records every warning the parser gives and refuses the document
//! afterwards, so a warning is as fatal here as an error: an unquoted
//! attribute value, an attribute with no value, an unknown entity, a
//! duplicated attribute, a tag with no closing tag anywhere after it. Names
//! are rewritten to the prefixes mammoth's readers expect (`w:p`, `mc:
//! Fallback`, …) from the namespace map of `office-xml-reader.js`; a prefix
//! the map does not know keeps its namespace in braces, and an undeclared
//! prefix is treated as no namespace at all.

use std::collections::HashMap;

/// One element of the tree. `name` is the converted name (`"w:p"`).
#[derive(Debug, Clone)]
pub(crate) struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

/// A child of an element: an element, character data, or a CDATA section.
/// mammoth drops CDATA and comments when it converts the tree, and
/// `textContent` counts CDATA but not comments, so both are kept apart.
#[derive(Debug, Clone)]
pub(crate) enum Node {
    Element(Element),
    Text(String),
    CData(String),
}

static EMPTY: Element = Element {
    name: String::new(),
    attrs: Vec::new(),
    children: Vec::new(),
};

impl Element {
    /// The first child element with exactly this name, as mammoth's `first`
    /// works (direct children only).
    pub(crate) fn first(&self, name: &str) -> Option<&Element> {
        self.children.iter().find_map(|child| match child {
            Node::Element(element) if element.name == name => Some(element),
            _ => None,
        })
    }

    /// `first`, or the shared empty element.
    pub(crate) fn first_or_empty(&self, name: &str) -> &Element {
        self.first(name).unwrap_or(&EMPTY)
    }

    /// The value of an attribute by its converted name.
    pub(crate) fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// The direct child elements with exactly this name, in order.
    pub(crate) fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> {
        self.children.iter().filter_map(move |child| match child {
            Node::Element(element) if element.name == name => Some(element),
            _ => None,
        })
    }

    /// What mammoth's `Element.text()` answers: no children is empty, one
    /// text child is its value, anything else is the "Not implemented"
    /// failure that makes the document unreadable.
    pub(crate) fn text(&self) -> Result<String, ()> {
        match self.children.as_slice() {
            [] => Ok(String::new()),
            [Node::Text(value)] => Ok(value.clone()),
            _ => Err(()),
        }
    }

    /// What `textContent` answers: every descendant's character data, with
    /// CDATA included and comments (which are not kept) excluded.
    pub(crate) fn text_content(&self) -> String {
        let mut out = String::new();
        self.collect_text(&mut out);
        out
    }

    fn collect_text(&self, out: &mut String) {
        for child in &self.children {
            match child {
                Node::Text(value) | Node::CData(value) => out.push_str(value),
                Node::Element(element) => element.collect_text(out),
            }
        }
    }

    /// Every descendant element with this name, at any depth — the DOM's
    /// `getElementsByTagNameNS`, which the page-header reader uses.
    pub(crate) fn elements_named(&self, name: &str) -> Vec<&Element> {
        let mut found = Vec::new();
        self.collect_named(name, &mut found);
        found
    }

    fn collect_named<'a>(&'a self, name: &str, found: &mut Vec<&'a Element>) {
        for child in &self.children {
            if let Node::Element(element) = child {
                if element.name == name {
                    found.push(element);
                }
                element.collect_named(name, found);
            }
        }
    }
}

/// Parses one part. `ns_map` maps namespace URIs to the prefixes mammoth
/// uses; see `office-xml-reader.js`.
pub(crate) fn parse(source: &str, ns_map: &[(&str, &str)]) -> Result<Element, ()> {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    if source.is_empty() {
        // xmldom reports "invalid doc source" for an empty string.
        return Err(());
    }
    Parser {
        source,
        ns_map,
        pos: 0,
        root: None,
        stack: Vec::new(),
        raw_names: Vec::new(),
        namespaces: vec![HashMap::new()],
    }
    .run()
}

struct Parser<'a> {
    source: &'a str,
    ns_map: &'a [(&'a str, &'a str)],
    pos: usize,
    root: Option<Element>,
    /// The open elements, outermost first.
    stack: Vec<Element>,
    /// Their names as written in the source, which is what an end tag is
    /// compared against (an end tag never sees the namespace rewriting).
    raw_names: Vec<String>,
    /// The in-scope prefix to namespace URI mappings, one frame per open
    /// element (frame zero is outside the document element).
    namespaces: Vec<HashMap<String, String>>,
}

impl<'a> Parser<'a> {
    fn run(mut self) -> Result<Element, ()> {
        while self.pos < self.source.len() {
            if self.source[self.pos..].starts_with('<') {
                if self.starts_with("</") {
                    self.read_end_tag()?;
                } else if self.starts_with("<!--") {
                    self.skip_comment()?;
                } else if self.starts_with("<![CDATA[") {
                    self.read_cdata()?;
                } else if self.starts_with("<?") {
                    self.skip_instruction()?;
                } else if self.starts_with("<!") {
                    self.skip_doctype()?;
                } else {
                    self.read_start_tag()?;
                }
            } else {
                self.read_text()?;
            }
        }
        // Elements left open at the end of the file are fine: xmldom only
        // refuses a document for the warnings recorded along the way.
        self.root.take().ok_or(())
    }

    fn starts_with(&self, prefix: &str) -> bool {
        self.source[self.pos..].starts_with(prefix)
    }

    /// Character data. Outside the document element it is dropped (xmldom
    /// appends whitespace to the document and throws the rest away), and
    /// each run between two markup constructs stays its own node, because
    /// a comment or CDATA section between two runs stops `normalize` from
    /// merging them.
    fn read_text(&mut self) -> Result<(), ()> {
        let start = self.pos;
        while self.pos < self.source.len() {
            // Step by character: a byte step would land inside a multi-byte
            // character and the next slice would panic.
            let ch = self.source[self.pos..]
                .chars()
                .next()
                .expect("a char at pos");
            if ch == '<' {
                break;
            }
            self.pos += ch.len_utf8();
        }
        if self.stack.is_empty() {
            return Ok(());
        }
        let value = decode_entities(&self.source[start..self.pos])?;
        if value.is_empty() {
            return Ok(());
        }
        let parent = self.stack.last_mut().expect("the stack is not empty");
        parent.children.push(Node::Text(value));
        Ok(())
    }

    fn read_cdata(&mut self) -> Result<(), ()> {
        let start = self.pos + 9;
        let end = self.source[start..]
            .find("]]>")
            .map(|i| start + i)
            .ok_or(())?;
        let value = self.source[start..end].to_string();
        self.pos = end + 3;
        if let Some(parent) = self.stack.last_mut() {
            parent.children.push(Node::CData(value));
        }
        Ok(())
    }

    fn skip_comment(&mut self) -> Result<(), ()> {
        let start = self.pos + 4;
        let end = self.source[start..]
            .find("-->")
            .map(|i| start + i)
            .ok_or(())?;
        self.pos = end + 3;
        Ok(())
    }

    fn skip_instruction(&mut self) -> Result<(), ()> {
        let start = self.pos + 2;
        let end = self.source[start..]
            .find("?>")
            .map(|i| start + i)
            .ok_or(())?;
        self.pos = end + 2;
        Ok(())
    }

    /// A DOCTYPE, with its internal subset skipped but not interpreted.
    fn skip_doctype(&mut self) -> Result<(), ()> {
        let mut depth = 0usize;
        while self.pos < self.source.len() {
            match self.source.as_bytes()[self.pos] {
                b'[' => depth += 1,
                b']' if depth > 0 => depth -= 1,
                b'>' if depth == 0 => {
                    self.pos += 1;
                    return Ok(());
                }
                _ => {}
            }
            self.pos += 1;
        }
        Err(())
    }

    fn read_end_tag(&mut self) -> Result<(), ()> {
        let start = self.pos + 2;
        // xmldom looks for `>` from tagStart + 3, so `</>` with no name at
        // all is the "end tag name is not complete" failure.
        let end = self.source[self.pos + 3..]
            .find('>')
            .map(|i| self.pos + 3 + i)
            .ok_or(())?;
        // xmldom trims trailing spaces from the name and then drops an end
        // tag that does not name the open element; only a case-only match
        // is a fatal error.
        let mut name_end = end;
        while name_end > start
            && matches!(
                self.source.as_bytes()[name_end - 1],
                b' ' | b'\t' | b'\n' | b'\r'
            )
        {
            name_end -= 1;
        }
        let name = &self.source[start..name_end];
        self.pos = end + 1;
        // xmldom compares the end tag with the element's name as written,
        // before any namespace rewriting: an exact match closes it, a
        // case-only difference is fatal, anything else is dropped.
        if let Some(open_raw) = self.raw_names.last() {
            if open_raw == name {
                self.close_top()?;
            } else if open_raw.to_lowercase() == name.to_lowercase() {
                return Err(());
            }
        }
        Ok(())
    }

    fn close_top(&mut self) -> Result<(), ()> {
        let element = self.stack.pop().ok_or(())?;
        self.raw_names.pop();
        self.namespaces.pop();
        match self.stack.last_mut() {
            Some(parent) => parent.children.push(Node::Element(element)),
            None => {
                if self.root.is_some() {
                    // "Only one element can be added and only after doctype".
                    return Err(());
                }
                self.root = Some(element);
            }
        }
        Ok(())
    }

    fn read_start_tag(&mut self) -> Result<(), ()> {
        let name_start = self.pos + 1;
        let name_end = scan_name(self.source, name_start).ok_or(())?;
        let name = self.source[name_start..name_end].to_string();
        self.pos = name_end;

        // Attributes: name, optional spaces, `=`, spaces, a quoted value.
        let mut attrs: Vec<(String, String)> = Vec::new();
        let mut xmlns: Vec<(String, String)> = Vec::new();
        let mut self_closing = false;
        loop {
            self.skip_spaces();
            match self.source.as_bytes().get(self.pos) {
                Some(b'>') => {
                    self.pos += 1;
                    break;
                }
                Some(b'/') if self.source[self.pos..].starts_with("/>") => {
                    self.pos += 2;
                    self_closing = true;
                    break;
                }
                None => return Err(()),
                _ => {}
            }
            let attr_start = self.pos;
            let attr_end = scan_name(self.source, attr_start).ok_or(())?;
            let attr_name = self.source[attr_start..attr_end].to_string();
            self.pos = attr_end;
            self.skip_spaces();
            if self.source.as_bytes().get(self.pos) != Some(&b'=') {
                // An attribute with no value is a warning, and mammoth
                // refuses the document after any warning.
                return Err(());
            }
            self.pos += 1;
            self.skip_spaces();
            let quote = match self.source.as_bytes().get(self.pos) {
                Some(&q @ (b'"' | b'\'')) => q,
                // An unquoted value is a warning too.
                _ => return Err(()),
            };
            self.pos += 1;
            let value_start = self.pos;
            let value_end = self.source[value_start..]
                .find(quote as char)
                .map(|i| value_start + i)
                .ok_or(())?;
            let raw = &self.source[value_start..value_end];
            self.pos = value_end + 1;
            let value = decode_entities(&normalize_attribute(raw))?;
            if attrs.iter().any(|(seen, _)| *seen == attr_name) {
                // "Attribute … redefined" is a fatalError.
                return Err(());
            }
            if attr_name == "xmlns" {
                xmlns.push((String::new(), value.clone()));
            } else if let Some(prefix) = attr_name.strip_prefix("xmlns:") {
                xmlns.push((prefix.to_string(), value.clone()));
            }
            attrs.push((attr_name, value));
        }

        // Just past `>`: the position xmldom calls elStartEnd when it
        // searches for this element's closing tag.
        let content_start = self.pos;
        if !self_closing && !self.has_closing_tag(&name, content_start) {
            // "unclosed xml attribute": xmldom records the warning and
            // mammoth refuses the document.
            return Err(());
        }

        // Resolve namespaces: this element's own declarations are in scope
        // for itself and its attributes.
        let mut scopes = self.namespaces.last().cloned().unwrap_or_default();
        for (prefix, uri) in &xmlns {
            scopes.insert(prefix.clone(), uri.clone());
        }
        let element_name = convert_name(&scopes, self.ns_map, &name, true);
        let converted = attrs
            .into_iter()
            .map(|(key, value)| (convert_name(&scopes, self.ns_map, &key, false), value))
            .collect();

        let element = Element {
            name: element_name,
            attrs: converted,
            children: Vec::new(),
        };
        if self_closing {
            match self.stack.last_mut() {
                Some(parent) => parent.children.push(Node::Element(element)),
                None => {
                    if self.root.is_some() {
                        // A second root element: "Only one element can be
                        // added and only after doctype".
                        return Err(());
                    }
                    self.root = Some(element);
                }
            }
        } else {
            if self.stack.is_empty() && self.root.is_some() {
                // A second root element.
                return Err(());
            }
            self.stack.push(element);
            self.raw_names.push(name);
            self.namespaces.push(scopes);
        }
        Ok(())
    }

    /// Whether the source has this element's closing tag after its start
    /// tag, with xmldom's two-step search: the last exact `</name>`, else
    /// the last `</name` prefix (which is how `</w:documentx>` still counts
    /// as a closing tag for `w:document`).
    fn has_closing_tag(&self, name: &str, content_start: usize) -> bool {
        let exact = format!("</{name}>");
        let prefix = format!("</{name}");
        let mut at = self.source.rfind(&exact).map_or(-1i64, |at| at as i64);
        if at < content_start as i64 {
            at = self.source.rfind(&prefix).map_or(-1i64, |at| at as i64);
        }
        at >= content_start as i64
    }

    fn skip_spaces(&mut self) {
        while let Some(ch) = self.source[self.pos..].chars().next() {
            if ch.is_ascii_whitespace() {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
    }
}

/// The name of an element or attribute under the in-scope namespaces, in
/// the form mammoth's readers compare against.
fn convert_name(
    scopes: &HashMap<String, String>,
    ns_map: &[(&str, &str)],
    raw: &str,
    is_element: bool,
) -> String {
    let (prefix, local) = match raw.split_once(':') {
        Some((prefix, local)) => (Some(prefix), local),
        None => (None, raw),
    };
    // An unprefixed attribute has no namespace; an unprefixed element uses
    // the default namespace, if one is declared.
    let uri = match (prefix, is_element) {
        (Some(prefix), _) => scopes.get(prefix).map(String::as_str),
        (None, true) => scopes.get("").map(String::as_str),
        (None, false) => None,
    };
    match uri {
        None => local.to_string(),
        Some(uri) => match ns_map.iter().find(|(known, _)| *known == uri) {
            Some((_, mapped)) => format!("{mapped}:{local}"),
            None => format!("{{{uri}}}{local}"),
        },
    }
}

/// XML's attribute value normalisation: tabs, newlines and carriage returns
/// become spaces (before the entities are decoded).
fn normalize_attribute(value: &str) -> String {
    value
        .chars()
        .map(|c| match c {
            '\t' | '\n' | '\r' => ' ',
            other => other,
        })
        .collect()
}

/// Decodes the character and entity references of a text or attribute
/// value, refusing the document for an entity xmldom does not know.
fn decode_entities(raw: &str) -> Result<String, ()> {
    if !raw.contains('&') {
        return Ok(raw.to_string());
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let end = after.find(';').ok_or(())?;
        let entity = &after[..end];
        if let Some(hex) = entity.strip_prefix('#') {
            let (digits, radix) = match hex.strip_prefix('x') {
                Some(digits) => (digits, 16),
                None => (hex, 10),
            };
            let code = u32::from_str_radix(digits, radix).map_err(|_| ())?;
            // JavaScript's fromCharCode is not fromCodePoint: a value
            // above 0xFFFF comes out as two surrogates, and one that is
            // not a character at all comes out as the low surrogate its
            // formula gives. Rust strings cannot hold those, so they become
            // the replacement character — a difference only a broken file
            // can reach.
            out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
        } else {
            match entity {
                "lt" => out.push('<'),
                "gt" => out.push('>'),
                "amp" => out.push('&'),
                "quot" => out.push('"'),
                "apos" => out.push('\''),
                // xmldom reports "entity not found" for anything else,
                // including &nbsp; — Word files do not use those.
                _ => return Err(()),
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Where a name ends: the first character must start one and the rest must
/// continue it, the XML name production restricted to the BMP (xmldom's
/// pattern, where an astral character is two surrogate units and neither
/// starts a name).
fn scan_name(source: &str, start: usize) -> Option<usize> {
    let mut chars = source.get(start..)?.char_indices();
    let (_, first) = chars.next()?;
    if !is_name_start(first) {
        return None;
    }
    let mut end = start + first.len_utf8();
    for (offset, ch) in chars {
        if !is_name_char(ch) {
            break;
        }
        end = start + offset + ch.len_utf8();
    }
    Some(end)
}

fn is_name_start(ch: char) -> bool {
    matches!(ch,
        'A'..='Z' | 'a'..='z' | '_' | '\u{c0}'..='\u{d6}' | '\u{d8}'..='\u{f6}'
        | '\u{f8}'..='\u{2ff}' | '\u{370}'..='\u{37d}' | '\u{37f}'..='\u{1fff}'
        | '\u{200c}'..='\u{200d}' | '\u{2070}'..='\u{218f}' | '\u{2c00}'..='\u{2fef}'
        | '\u{3001}'..='\u{d7ff}' | '\u{f900}'..='\u{fdfc}' | '\u{fe0}'..='\u{fe0f}'
        | '\u{fe10}'..='\u{fe19}' | '\u{fe30}'..='\u{fe6f}' | '\u{ff00}'..='\u{ff60}'
        | '\u{ffe0}'..='\u{ffe6}')
}

fn is_name_char(ch: char) -> bool {
    // `:` is a name character — without it every `w:`-prefixed name stops
    // at the colon and the tag parse fails.
    is_name_start(ch)
        || matches!(ch,
            ':' | '-' | '.' | '0'..='9' | '\u{b7}' | '\u{300}'..='\u{36f}' | '\u{203f}'..='\u{2040}')
}

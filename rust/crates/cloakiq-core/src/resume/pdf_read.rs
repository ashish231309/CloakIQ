//! The structure of a PDF file: the cross-reference table, the objects it
//! points at, and the filters over streams — what pdf.js's `xref` and
//! `parser` modules do, read far enough to run a page's content stream.

use super::docx_inflate::inflate;
use super::{ErrorCode, ResumeError, BAD_PDF, MSG_PASSWORD};

/// One object of a PDF file, as the parser sees it.
#[derive(Debug, Clone)]
#[allow(dead_code)] // `Bool` and `Str` objects are parsed, never asked for.
pub(crate) enum Obj {
    Null,
    Bool(bool),
    Int(i64),
    Real(f64),
    Name(String),
    Str(Vec<u8>),
    Array(Vec<Obj>),
    Dict(Dict),
    Ref(u32, u16),
    /// A stream: its dictionary and its raw (still encoded) bytes.
    Stream(Dict, Vec<u8>),
}

/// A PDF dictionary. Lookup is by name, as every consumer here wants.
#[derive(Debug, Clone, Default)]
pub(crate) struct Dict {
    entries: Vec<(String, Obj)>,
}

impl Dict {
    pub(crate) fn set(&mut self, key: String, value: Obj) {
        for entry in &mut self.entries {
            if entry.0 == key {
                entry.1 = value;
                return;
            }
        }
        self.entries.push((key, value));
    }

    pub(crate) fn get(&self, key: &str) -> Option<&Obj> {
        self.entries
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &Obj)> {
        self.entries
            .iter()
            .map(|(name, value)| (name.as_str(), value))
    }
}

/// A page worth reading: its content stream and the resources it may name.
pub(crate) struct Page {
    pub contents: Vec<u8>,
    pub resources: Dict,
    /// The media box: where text sits, the way the text pass has always read it.
    pub view: [f64; 4],
    /// The crop box clipped to the media box — pdf.js's `page.view`, which
    /// the renderer sizes its canvas from.
    pub render_view: [f64; 4],
    /// The page's `/Rotate`, brought to 0, 90, 180 or 270.
    pub rotate: i32,
}

/// An opened PDF: every object the table points at, plus the trailer.
pub(crate) struct Pdf {
    objects: Vec<Option<(u16, Obj)>>,
    trailer: Dict,
}

fn corrupt() -> ResumeError {
    ResumeError::new(ErrorCode::Corrupt, BAD_PDF, false)
}

fn password() -> ResumeError {
    ResumeError::new(ErrorCode::Password, MSG_PASSWORD, false)
}

/// Whitespace and delimiters, as the spec's table defines them.
fn is_special(ch: u8) -> bool {
    matches!(
        ch,
        0 | b'\t'
            | b'\n'
            | b'\x0c'
            | b'\r'
            | b' '
            | b'('
            | b')'
            | b'<'
            | b'>'
            | b'['
            | b']'
            | b'{'
            | b'}'
            | b'/'
            | b'%'
    )
}

fn is_whitespace(ch: u8) -> bool {
    matches!(ch, 0 | b'\t' | b'\n' | b'\x0c' | b'\r' | b' ')
}

/// One lexical token of a PDF file or of a content stream.
#[derive(Debug, Clone, PartialEq)]
#[allow(dead_code)] // `Bool` and `Null` are produced, never read back here.
pub(crate) enum Token {
    Eof,
    Cmd(String),
    Int(i64),
    Real(f64),
    Name(String),
    Str(Vec<u8>),
    Bool(bool),
    Null,
    /// `[`, `]`, `<<`, `>>`, `{`, `}`, `>` — punctuation as a command.
    Punct(&'static str),
}

impl Token {
    fn cmd(name: &str) -> Token {
        match name {
            "[" => Token::Punct("["),
            "]" => Token::Punct("]"),
            "<<" => Token::Punct("<<"),
            ">>" => Token::Punct(">>"),
            "{" => Token::Punct("{"),
            "}" => Token::Punct("}"),
            ">" => Token::Punct(">"),
            other => Token::Cmd(other.to_string()),
        }
    }
}

/// The lexer of `core/parser.js`: numbers with their quirks, literal and
/// hexadecimal strings, names, and commands. The invariant of pdf.js holds:
/// the token's first character has already been consumed when a `get_*`
/// helper starts, and `pos` points just past it.
pub(crate) struct Lexer<'a> {
    data: &'a [u8],
    pos: usize,
    /// Commands that exist, so `q1` lexes as `q` `1` instead of one command.
    known: bool,
}

impl<'a> Lexer<'a> {
    pub(crate) fn new(data: &'a [u8], known: bool) -> Lexer<'a> {
        Lexer {
            data,
            pos: 0,
            known,
        }
    }

    fn peek(&self) -> i32 {
        self.data
            .get(self.pos)
            .copied()
            .map(i32::from)
            .unwrap_or(-1)
    }

    fn next(&mut self) -> i32 {
        let ch = self.peek();
        if ch >= 0 {
            self.pos += 1;
        }
        ch
    }

    /// `core/parser.js` `getNumber`, with `first` already consumed: signs,
    /// line breaks after the sign, one dot, scientific notation only when a
    /// digit follows the exponent, and a bare sign reading as zero.
    fn get_number(&mut self, first: i32) -> Token {
        // Every character this function reads belongs to the number unless it
        // turns out to be a stopper, and a stopper has to stay unread: `792]`
        // is the number 792, then the array's `]`.
        let mut ch = first;
        let mut rewindable = false;
        let mut sign = 1.0f64;
        if ch == b'-' as i32 {
            sign = -1.0;
            ch = self.next();
            rewindable = ch >= 0;
            if ch == b'-' as i32 {
                ch = self.next();
            }
        } else if ch == b'+' as i32 {
            ch = self.next();
            rewindable = ch >= 0;
        }
        if ch == b'\n' as i32 || ch == b'\r' as i32 {
            while ch == b'\n' as i32 || ch == b'\r' as i32 {
                ch = self.next();
            }
            rewindable = ch >= 0;
        }
        let mut base = 0.0f64;
        let mut divide_by = 0.0f64;
        if ch == b'.' as i32 {
            divide_by = 10.0;
            ch = self.next();
            rewindable = ch >= 0;
        }
        if !(b'0' as i32..=b'9' as i32).contains(&ch) {
            if rewindable && ch >= 0 {
                self.pos -= 1;
            }
            return Token::Int(0);
        }
        let mut e_notation = false;
        let mut power = 0.0f64;
        let mut power_sign = 1.0f64;
        loop {
            if (b'0' as i32..=b'9' as i32).contains(&ch) {
                let digit = (ch - b'0' as i32) as f64;
                if e_notation {
                    power = power * 10.0 + digit;
                } else {
                    if divide_by != 0.0 {
                        divide_by *= 10.0;
                    }
                    base = base * 10.0 + digit;
                }
            } else if ch == b'.' as i32 {
                if divide_by == 0.0 {
                    divide_by = 10.0;
                } else {
                    if rewindable {
                        self.pos -= 1;
                    }
                    break;
                }
            } else if ch == b'E' as i32 || ch == b'e' as i32 {
                let next = self.peek();
                if next == b'+' as i32 || next == b'-' as i32 {
                    power_sign = if next == b'-' as i32 { -1.0 } else { 1.0 };
                    self.next();
                } else if !(b'0' as i32..=b'9' as i32).contains(&next) {
                    // The `e` does not continue the number: leave it for the
                    // next token.
                    if rewindable {
                        self.pos -= 1;
                    }
                    break;
                }
                e_notation = true;
            } else if ch == b'-' as i32 {
                // A minus in the middle is ignored, as Adobe does.
            } else {
                if rewindable {
                    self.pos -= 1;
                }
                break;
            }
            ch = self.next();
            rewindable = ch >= 0;
            if ch < 0 {
                break;
            }
            if e_notation && !(b'0' as i32..=b'9' as i32).contains(&ch) {
                self.pos -= 1;
                break;
            }
        }
        if divide_by != 0.0 {
            base /= divide_by;
        }
        if e_notation {
            base *= 10f64.powf(power_sign * power);
        }
        number_token(sign * base)
    }

    /// `getString`: a literal string with nesting and escapes. The opening
    /// `(` has already been consumed.
    fn get_string(&mut self) -> Token {
        let mut out: Vec<u8> = Vec::new();
        let mut depth = 1i32;
        loop {
            let ch = self.next();
            if ch < 0 {
                break; // unterminated, as the warning in pdf.js says
            }
            let ch = ch as u8;
            match ch {
                b'(' => {
                    depth += 1;
                    out.push(b'(');
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    out.push(b')');
                }
                b'\\' => {
                    let escaped = self.next();
                    if escaped < 0 {
                        break;
                    }
                    match escaped as u8 {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0c),
                        b'\\' | b'(' | b')' => out.push(escaped as u8),
                        c @ b'0'..=b'7' => {
                            let mut value = u32::from(c & 0x0f);
                            let mut ch = self.next();
                            if (b'0' as i32..=b'7' as i32).contains(&ch) {
                                value = (value << 3) + u32::from(ch as u8 & 0x0f);
                                ch = self.next();
                                if (b'0' as i32..=b'7' as i32).contains(&ch) {
                                    value = (value << 3) + u32::from(ch as u8 & 0x0f);
                                } else if ch >= 0 {
                                    self.pos -= 1;
                                }
                            } else if ch >= 0 {
                                self.pos -= 1;
                            }
                            out.push(value as u8);
                        }
                        b'\r' => {
                            if self.peek() == b'\n' as i32 {
                                self.next();
                            }
                        }
                        b'\n' => {}
                        other => out.push(other),
                    }
                }
                other => out.push(other),
            }
        }
        Token::Str(out)
    }

    /// `getHexString`: pairs of hex digits, an odd one padded with 0. The
    /// `<` has already been consumed.
    fn get_hex_string(&mut self) -> Token {
        let mut out: Vec<u8> = Vec::new();
        let mut first = -1i32;
        loop {
            let ch = self.next();
            if ch < 0 || ch == b'>' as i32 {
                break;
            }
            if is_whitespace(ch as u8) {
                continue;
            }
            let digit = hex_digit(ch as u8);
            if digit < 0 {
                continue; // invalid characters are ignored, with a warning
            }
            if first < 0 {
                first = digit;
            } else {
                out.push(((first << 4) | digit) as u8);
                first = -1;
            }
        }
        if first >= 0 {
            out.push((first << 4) as u8);
        }
        Token::Str(out)
    }

    /// `getName`: `/Name` with `#xx` escapes. The `/` has been consumed.
    fn get_name(&mut self) -> Token {
        let mut out: Vec<u8> = Vec::new();
        loop {
            let ch = self.next();
            if ch < 0 || is_special(ch as u8) {
                if ch >= 0 {
                    self.pos -= 1;
                }
                break;
            }
            if ch == b'#' as i32 {
                let hi = self.next();
                if hi < 0 || is_special(hi as u8) {
                    out.push(b'#');
                    if hi >= 0 {
                        self.pos -= 1;
                    }
                    break;
                }
                let x = hex_digit(hi as u8);
                if x < 0 {
                    out.push(b'#');
                    out.push(hi as u8);
                    continue;
                }
                let lo = self.next();
                let y = if lo >= 0 { hex_digit(lo as u8) } else { -1 };
                if y < 0 {
                    out.push(b'#');
                    out.push(hi as u8);
                    if lo >= 0 {
                        if is_special(lo as u8) {
                            self.pos -= 1;
                            break;
                        }
                        out.push(lo as u8);
                    }
                    continue;
                }
                out.push(((x << 4) | y) as u8);
            } else {
                out.push(ch as u8);
            }
        }
        Token::Name(String::from_utf8_lossy(&out).into_owned())
    }

    /// One token, as `Lexer.getObj` reads it: whitespace and comments
    /// skipped first, then the token proper.
    pub(crate) fn get_obj(&mut self) -> Result<Token, ResumeError> {
        let mut comment = false;
        loop {
            let ch = self.peek();
            if ch < 0 {
                return Ok(Token::Eof);
            }
            if comment {
                if ch == b'\n' as i32 || ch == b'\r' as i32 {
                    comment = false;
                }
            } else if ch == b'%' as i32 {
                comment = true;
            } else if !is_whitespace(ch as u8) {
                break;
            }
            self.next();
        }
        let ch = self.next();
        match ch {
            0x30..=0x39 | 0x2b | 0x2d | 0x2e => Ok(self.get_number(ch)),
            0x28 => Ok(self.get_string()),
            0x2f => Ok(self.get_name()),
            0x5b => Ok(Token::cmd("[")),
            0x5d => Ok(Token::cmd("]")),
            0x3c => {
                if self.peek() == b'<' as i32 {
                    self.next();
                    Ok(Token::cmd("<<"))
                } else {
                    Ok(self.get_hex_string())
                }
            }
            0x3e => {
                if self.peek() == b'>' as i32 {
                    self.next();
                    Ok(Token::cmd(">>"))
                } else {
                    Ok(Token::cmd(">"))
                }
            }
            0x7b => Ok(Token::cmd("{")),
            0x7d => Ok(Token::cmd("}")),
            0x29 => Err(corrupt()),
            _ => {
                let mut cmd = String::new();
                cmd.push(ch as u8 as char);
                if (ch as u8) < 0x20 || (ch as u8) > 0x7f {
                    let next = self.peek();
                    if (0x20..=0x7f).contains(&next) {
                        return Ok(Token::cmd(&cmd));
                    }
                }
                let mut found = self.known && KNOWN_COMMANDS.contains(&cmd.as_str());
                loop {
                    let next = self.peek();
                    // An operator ends at whitespace or at a delimiter: `R]`
                    // is the reference `R`, then the array's `]`.
                    if next < 0 || is_special(next as u8) {
                        break;
                    }
                    let next = next as u8 as char;
                    if found && !KNOWN_COMMANDS.contains(&format!("{cmd}{next}").as_str()) {
                        break;
                    }
                    if cmd.len() == 128 {
                        return Err(corrupt());
                    }
                    self.next();
                    cmd.push(next);
                    found = self.known && KNOWN_COMMANDS.contains(&cmd.as_str());
                }
                match cmd.as_str() {
                    "true" => Ok(Token::Bool(true)),
                    "false" => Ok(Token::Bool(false)),
                    "null" => Ok(Token::Null),
                    _ => Ok(Token::cmd(&cmd)),
                }
            }
        }
    }
}

fn hex_digit(ch: u8) -> i32 {
    match ch {
        b'0'..=b'9' => i32::from(ch - b'0'),
        b'a'..=b'f' => i32::from(ch - b'a') + 10,
        b'A'..=b'F' => i32::from(ch - b'A') + 10,
        _ => -1,
    }
}

/// JavaScript's `Number.isInteger` decides whether a lexed number can be
/// half of an indirect reference; integers in range stay exact.
fn number_token(value: f64) -> Token {
    if value.is_finite() && value.fract() == 0.0 && value.abs() <= i64::MAX as f64 {
        Token::Int(value as i64)
    } else {
        Token::Real(value)
    }
}

/// Every command of the evaluator's `opMap` — used when `known` is set, so
/// glued tokens like `q1` split correctly.
const KNOWN_COMMANDS: &[&str] = &[
    "w", "J", "j", "M", "d", "ri", "i", "gs", "q", "Q", "cm", "m", "l", "c", "v", "y", "h", "re",
    "S", "s", "f", "F", "f*", "B", "B*", "b", "b*", "n", "W", "W*", "BT", "ET", "Tc", "Tw", "Tz",
    "TL", "Tf", "Tr", "Ts", "Td", "TD", "Tm", "T*", "Tj", "TJ", "'", "\"", "d0", "d1", "CS", "cs",
    "SC", "SCN", "sc", "scn", "G", "g", "RG", "rg", "K", "k", "sh", "BI", "ID", "EI", "Do", "MP",
    "DP", "BMC", "BDC", "EMC", "BX", "EX",
];

/// The two-token parser of `core/parser.js`: references, dictionaries, and
/// (in files, not in content) streams.
struct Parser<'a> {
    lexer: Lexer<'a>,
    buf1: Token,
    buf2: Token,
    allow_streams: bool,
}

impl<'a> Parser<'a> {
    fn new(lexer: Lexer<'a>, allow_streams: bool) -> Result<Parser<'a>, ResumeError> {
        let mut parser = Parser {
            lexer,
            buf1: Token::Eof,
            buf2: Token::Eof,
            allow_streams,
        };
        parser.refill()?;
        Ok(parser)
    }

    fn refill(&mut self) -> Result<(), ResumeError> {
        self.buf1 = self.lexer.get_obj()?;
        self.buf2 = self.lexer.get_obj()?;
        Ok(())
    }

    fn shift(&mut self) -> Result<(), ResumeError> {
        self.buf1 = std::mem::replace(&mut self.buf2, Token::Eof);
        self.buf2 = self.lexer.get_obj()?;
        Ok(())
    }

    fn get_obj(&mut self) -> Result<Obj, ResumeError> {
        let buf1 = self.buf1.clone();
        self.shift()?;
        match buf1 {
            Token::Punct("[") => {
                let mut array = Vec::new();
                while !matches!(&self.buf1, Token::Punct("]")) && self.buf1 != Token::Eof {
                    array.push(self.get_obj()?);
                }
                if self.buf1 == Token::Eof {
                    return Err(corrupt());
                }
                self.shift()?;
                Ok(Obj::Array(array))
            }
            Token::Punct("<<") => {
                let mut dict = Dict::default();
                while !matches!(&self.buf1, Token::Punct(">>")) && self.buf1 != Token::Eof {
                    let key = match self.buf1.clone() {
                        Token::Name(name) => name,
                        _ => {
                            self.shift()?;
                            continue;
                        }
                    };
                    self.shift()?;
                    if self.buf1 == Token::Eof {
                        break;
                    }
                    let value = self.get_obj()?;
                    dict.set(key, value);
                }
                if self.buf1 == Token::Eof {
                    return Err(corrupt());
                }
                if matches!(&self.buf2, Token::Cmd(name) if name == "stream") {
                    if !self.allow_streams {
                        return Ok(Obj::Dict(dict));
                    }
                    return self.make_stream(dict);
                }
                self.shift()?;
                Ok(Obj::Dict(dict))
            }
            Token::Int(number) => {
                if let (Token::Int(gen), Token::Cmd(cmd)) = (&self.buf1, &self.buf2) {
                    if cmd == "R" && (0..=65535).contains(gen) && number >= 0 {
                        let reference = Obj::Ref(number as u32, *gen as u16);
                        self.shift()?;
                        self.shift()?;
                        return Ok(reference);
                    }
                }
                Ok(Obj::Int(number))
            }
            Token::Real(value) => Ok(Obj::Real(value)),
            Token::Name(name) => Ok(Obj::Name(name)),
            Token::Str(bytes) => Ok(Obj::Str(bytes)),
            Token::Bool(value) => Ok(Obj::Bool(value)),
            Token::Null => Ok(Obj::Null),
            Token::Punct(_) | Token::Cmd(_) | Token::Eof => Err(corrupt()),
        }
    }

    /// `makeStream`: the length from the dictionary when it is right, a
    /// scan for `endstream` when it is not.
    fn make_stream(&mut self, dict: Dict) -> Result<Obj, ResumeError> {
        // The lexer sits just past the `stream` keyword. Skip to the end of
        // that line now, before anything else is lexed: `shift` would
        // otherwise read the data's first token and the line end as its
        // leading whitespace, dropping both from the bytes (pdf.js's
        // `skipToNextLine` then `startPos = stream.pos - 1`).
        loop {
            match self.lexer.peek() {
                0x0d => {
                    self.lexer.next();
                    if self.lexer.peek() == b'\n' as i32 {
                        self.lexer.next();
                    }
                    break;
                }
                0x0a => {
                    self.lexer.next();
                    break;
                }
                -1 => break,
                _ => {
                    self.lexer.next();
                }
            }
        }
        let start = self.lexer.pos;
        self.shift()?; // consume `stream`; the bytes are already located
        let mut end = match dict.get("Length") {
            Some(Obj::Int(length)) if *length >= 0 => {
                let end = start + *length as usize;
                if end <= self.lexer.data.len() && self.lexer.data[end..].starts_with(b"endstream")
                {
                    Some(end)
                } else {
                    None
                }
            }
            _ => None,
        };
        if end.is_none() {
            // Scan for the keyword, as pdf.js falls back to.
            let needle = b"endstream";
            let mut found = None;
            let mut i = start;
            while i + needle.len() <= self.lexer.data.len() {
                if &self.lexer.data[i..i + needle.len()] == needle {
                    found = Some(i);
                    break;
                }
                i += 1;
            }
            end = Some(found.ok_or_else(corrupt)?);
        }
        let end = end.unwrap_or_default();
        let bytes = self.lexer.data[start..end].to_vec();
        self.lexer.pos = end + "endstream".len();
        self.refill()?;
        Ok(Obj::Stream(dict, bytes))
    }
}

/// What the cross-reference table says about one object.
#[derive(Debug, Clone, Copy)]
enum XrefEntry {
    Free,
    /// The object starts at this byte offset, with this generation.
    Offset {
        offset: usize,
        gen: u16,
    },
    /// The object sits inside an object stream, at this offset in the file.
    InStream {
        stream: usize,
        index: usize,
    },
}

impl Pdf {
    /// Opens a PDF: the header, the cross-reference table, the trailer
    /// chain, and every object they point at — and refuses a
    /// password-protected one, as pdf.js does when no password is given.
    pub(crate) fn open(data: &[u8]) -> Result<Pdf, ResumeError> {
        if !data.windows(5).any(|window| window == b"%PDF-") {
            return Err(corrupt());
        }
        // The last `startxref` in the file points at the newest section.
        let tail_start = data.len().saturating_sub(2048);
        let tail = &data[tail_start..];
        let marker = b"startxref";
        let mut startxref = None;
        let mut i = 0;
        while i + marker.len() <= tail.len() {
            if &tail[i..i + marker.len()] == marker {
                startxref = Some(tail_start + i);
            }
            i += 1;
        }
        let startxref = startxref.ok_or_else(corrupt)?;
        let mut lexer = Lexer::new(&data[startxref + marker.len()..], false);
        let offset = loop {
            match lexer.get_obj()? {
                Token::Int(value) if value >= 0 => break value as usize,
                Token::Eof => return Err(corrupt()),
                _ => {}
            }
        };
        if offset >= data.len() {
            return Err(corrupt());
        }

        // Newest section first; the first entry for an object wins.
        let mut entries: Vec<(u32, XrefEntry)> = Vec::new();
        let mut trailer = Dict::default();
        let mut seen_sections = 0usize;
        let mut next = Some(offset);
        while let Some(at) = next {
            if seen_sections > 64 {
                break;
            }
            seen_sections += 1;
            let (section, section_trailer) = read_xref_section(data, at)?;
            for (number, entry) in section {
                if !entries.iter().any(|(known, _)| *known == number) {
                    entries.push((number, entry));
                }
            }
            // A hybrid file: the trailer's /XRefStm is a cross-reference
            // stream holding the entries the table cannot express (the
            // objects inside object streams). They join the same list,
            // taking the place of any free placeholder the table left
            // for them; a real entry of the table's own still stands.
            if let Some(Obj::Int(at)) = section_trailer.get("XRefStm") {
                if *at > 0 && (*at as usize) < data.len() {
                    let (extra, _) = read_xref_section(data, *at as usize)?;
                    for (number, entry) in extra {
                        match entries.iter_mut().find(|(known, _)| *known == number) {
                            Some((_, known)) if matches!(known, XrefEntry::Free) => {
                                *known = entry;
                            }
                            Some(_) => {}
                            None => entries.push((number, entry)),
                        }
                    }
                }
            }
            for (key, value) in section_trailer.iter() {
                if trailer.get(key).is_none() {
                    trailer.set(key.to_string(), value.clone());
                }
            }
            next = match trailer.get("Prev") {
                Some(Obj::Int(value)) if *value > 0 && (*value as usize) < data.len() => {
                    Some(*value as usize)
                }
                _ => None,
            };
        }
        if trailer.get("Root").is_none() {
            return Err(corrupt());
        }
        if trailer.get("Encrypt").is_some() {
            // No password is tried here, matching a plain `getDocument` on a
            // file that needs one; owner-only files are read in full later.
            return Err(password());
        }

        // Every object the table points at, parsed now: a resume is small.
        // The generation is the table's, as pdf.js matches references with.
        let mut objects: Vec<Option<(u16, Obj)>> = Vec::new();
        let mut in_streams: Vec<(usize, u32, usize)> = Vec::new();
        for (number, entry) in &entries {
            let entry = *entry;
            let index = *number as usize;
            if objects.len() <= index {
                objects.resize(index + 1, None);
            }
            if objects[index].is_some() {
                continue;
            }
            match entry {
                XrefEntry::Free => {}
                XrefEntry::Offset { offset, gen } => {
                    let object = parse_object_at(data, offset, *number)?;
                    objects[index] = Some((gen, object));
                }
                XrefEntry::InStream {
                    stream,
                    index: slot,
                } => {
                    in_streams.push((stream, *number, slot));
                }
            }
        }
        // The members of an object stream are parsed once each. A
        // type-2 entry names the object stream by its object number;
        // the table says where that object starts.
        let mut loaded: Vec<(usize, Vec<(u32, Obj)>)> = Vec::new();
        for (stream, number, slot) in in_streams {
            let members = match loaded.iter().find(|(at, _)| *at == stream) {
                Some((_, members)) => members.clone(),
                None => {
                    let Some((_, XrefEntry::Offset { offset, .. })) =
                        entries.iter().find(|(known, _)| *known == stream as u32)
                    else {
                        continue;
                    };
                    let members = parse_object_stream(data, *offset)?;
                    loaded.push((stream, members.clone()));
                    members
                }
            };
            let Some((_, object)) = members.get(slot) else {
                continue;
            };
            let index = number as usize;
            if objects.len() <= index {
                objects.resize(index + 1, None);
            }
            objects[index] = Some((0, object.clone()));
        }

        Ok(Pdf { objects, trailer })
    }

    /// The object a reference points at, or null when it is not there.
    pub(crate) fn resolve<'a>(&'a self, obj: &'a Obj) -> &'a Obj {
        let mut current = obj;
        let mut hops = 0;
        while let Obj::Ref(number, gen) = current {
            hops += 1;
            if hops > 32 {
                return &Obj::Null;
            }
            let index = *number as usize;
            let Some(Some((stored_gen, stored))) = self.objects.get(index) else {
                return &Obj::Null;
            };
            if stored_gen != gen {
                return &Obj::Null;
            }
            current = stored;
        }
        current
    }

    /// An indirect object's value.
    pub(crate) fn fetch(&self, number: u32, gen: u16) -> Result<Obj, ResumeError> {
        let index = number as usize;
        match self.objects.get(index) {
            Some(Some((stored_gen, object))) if *stored_gen == gen => Ok(object.clone()),
            _ => Err(corrupt()),
        }
    }

    /// The page tree, flattened, with the resources and boxes it inherits.
    pub(crate) fn pages(&self) -> Result<Vec<Page>, ResumeError> {
        let root = match self.resolve(self.trailer.get("Root").unwrap_or(&Obj::Null)) {
            Obj::Dict(dict) => dict.clone(),
            _ => return Err(corrupt()),
        };
        let pages = match root.get("Pages") {
            Some(reference) => self.resolve(reference).clone(),
            None => return Err(corrupt()),
        };
        let Obj::Dict(pages_dict) = pages else {
            return Err(corrupt());
        };
        let mut out = Vec::new();
        let mut seen: Vec<u32> = Vec::new();
        self.collect_pages(&pages_dict, &Dict::default(), &mut out, &mut seen)?;
        Ok(out)
    }

    fn collect_pages(
        &self,
        node: &Dict,
        inherited: &Dict,
        out: &mut Vec<Page>,
        seen: &mut Vec<u32>,
    ) -> Result<(), ResumeError> {
        // Inherited attributes pass down the tree, per the spec.
        let mut inherited = inherited.clone();
        for key in ["Resources", "MediaBox", "CropBox", "Rotate"] {
            if let Some(value) = node.get(key) {
                inherited.set(key.to_string(), value.clone());
            }
        }
        if let Some(kids) = node.get("Kids") {
            let Obj::Array(kids) = self.resolve(kids).clone() else {
                return Err(corrupt());
            };
            for kid in kids {
                let node = match kid {
                    Obj::Ref(number, gen) => {
                        if seen.contains(&number) {
                            continue;
                        }
                        seen.push(number);
                        self.fetch(number, gen)?
                    }
                    direct => direct,
                };
                let Obj::Dict(kid_dict) = self.resolve(&node).clone() else {
                    // "Page dictionary kid reference points to wrong type of
                    // object." — a non-dict kid fails the whole document.
                    return Err(corrupt());
                };
                self.collect_pages(&kid_dict, &inherited, out, seen)?;
            }
            return Ok(());
        }
        // A leaf: the page itself.
        let contents = self.page_contents(node)?;
        let resources = match inherited.get("Resources") {
            Some(value) => match self.resolve(value) {
                Obj::Dict(dict) => dict.clone(),
                _ => Dict::default(),
            },
            None => Dict::default(),
        };
        let view = self.box_array(&inherited, "MediaBox").unwrap_or(LETTER);
        let crop = self.box_array(&inherited, "CropBox");
        // pdf.js: the crop box clipped to the media box, else the media box.
        let render_view = match crop {
            Some(crop) => [
                crop[0].max(view[0]),
                crop[1].max(view[1]),
                crop[2].min(view[2]),
                crop[3].min(view[3]),
            ],
            None => view,
        };
        let render_view = if render_view[2] > render_view[0] && render_view[3] > render_view[1] {
            render_view
        } else {
            view
        };
        let rotate = match inherited.get("Rotate") {
            Some(Obj::Int(value)) => {
                let value = value.rem_euclid(360);
                match value {
                    0..=89 => 0,
                    90..=179 => 90,
                    180..=269 => 180,
                    _ => 270,
                }
            }
            _ => 0,
        };
        out.push(Page {
            contents,
            resources,
            view,
            render_view,
            rotate,
        });
        Ok(())
    }

    fn box_array(&self, dict: &Dict, key: &str) -> Option<[f64; 4]> {
        let value = dict.get(key)?;
        let Obj::Array(items) = self.resolve(value) else {
            return None;
        };
        if items.len() != 4 {
            return None;
        }
        let mut view = [0.0f64; 4];
        for (slot, item) in view.iter_mut().zip(items) {
            *slot = match item {
                Obj::Int(value) => *value as f64,
                Obj::Real(value) => *value,
                _ => return None,
            };
        }
        // A box's corners may arrive in any order.
        if view[0] > view[2] {
            view.swap(0, 2);
        }
        if view[1] > view[3] {
            view.swap(1, 3);
        }
        Some(view)
    }

    /// A page's content stream: one stream or several, joined exactly as
    /// the spec's `StreamsSequenceStream` reads them — one after another.
    fn page_contents(&self, node: &Dict) -> Result<Vec<u8>, ResumeError> {
        let Some(value) = node.get("Contents") else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        match self.resolve(value) {
            Obj::Array(items) => {
                let items = items.clone();
                for item in &items {
                    if let Obj::Stream(dict, raw) = self.resolve(item) {
                        out.extend_from_slice(&stream_data(dict, raw)?);
                    }
                }
            }
            Obj::Stream(dict, raw) => out.extend_from_slice(&stream_data(dict, raw)?),
            _ => {}
        }
        Ok(out)
    }
}

/// The page size a file without a usable `/MediaBox` gets: US Letter.
const LETTER: [f64; 4] = [0.0, 0.0, 612.0, 792.0];

/// Parses `num gen obj … endobj` at a byte offset.
fn parse_object_at(data: &[u8], offset: usize, _number: u32) -> Result<Obj, ResumeError> {
    if offset >= data.len() {
        return Err(corrupt());
    }
    let mut parser = Parser::new(Lexer::new(&data[offset..], false), true)?;
    match parser.buf1.clone() {
        Token::Int(value) if value >= 0 => {}
        _ => return Err(corrupt()),
    }
    parser.shift()?;
    match parser.buf1.clone() {
        Token::Int(value) if (0..=65535).contains(&value) => {}
        _ => return Err(corrupt()),
    }
    parser.shift()?;
    if !matches!(parser.buf1.clone(), Token::Cmd(name) if name == "obj") {
        return Err(corrupt());
    }
    parser.shift()?;
    parser.get_obj()
}

/// The members of an object stream: `N` objects after the `First` offset.
fn parse_object_stream(data: &[u8], offset: usize) -> Result<Vec<(u32, Obj)>, ResumeError> {
    let object = parse_object_at(data, offset, 0)?;
    let Obj::Stream(dict, raw) = object else {
        return Err(corrupt());
    };
    let count = match dict.get("N") {
        Some(Obj::Int(value)) if *value >= 0 => *value as usize,
        _ => return Err(corrupt()),
    };
    let first = match dict.get("First") {
        Some(Obj::Int(value)) if *value >= 0 => *value as usize,
        _ => return Err(corrupt()),
    };
    let decoded = stream_data(&dict, &raw)?;
    let mut header = Lexer::new(&decoded[..first.min(decoded.len())], false);
    let mut members = Vec::with_capacity(count);
    let mut offsets = Vec::with_capacity(count);
    for _ in 0..count {
        let number = match header.get_obj()? {
            Token::Int(value) if value >= 0 => value as u32,
            _ => return Err(corrupt()),
        };
        let at = match header.get_obj()? {
            Token::Int(value) if value >= 0 => value as usize,
            _ => return Err(corrupt()),
        };
        offsets.push((number, at));
    }
    for (number, at) in offsets {
        let start = first + at;
        if start >= decoded.len() {
            return Err(corrupt());
        }
        let mut parser = Parser::new(Lexer::new(&decoded[start..], false), false)?;
        let object = parser.get_obj()?;
        members.push((number, object));
    }
    Ok(members)
}

/// One xref section: the classic table or a cross-reference stream.
fn read_xref_section(
    data: &[u8],
    offset: usize,
) -> Result<(Vec<(u32, XrefEntry)>, Dict), ResumeError> {
    let mut lexer = Lexer::new(&data[offset..], false);
    if matches!(lexer.get_obj()?, Token::Cmd(name) if name == "xref") {
        return read_xref_table(&mut lexer);
    }
    // A cross-reference stream: `num gen obj << /Type /XRef … >> stream`.
    let object = parse_object_at(data, offset, 0)?;
    let Obj::Stream(dict, raw) = object else {
        return Err(corrupt());
    };
    if !matches!(dict.get("Type"), Some(Obj::Name(name)) if name == "XRef") {
        return Err(corrupt());
    }
    let decoded = stream_data(&dict, &raw)?;
    let width: Vec<usize> = match dict.get("W") {
        Some(Obj::Array(items)) => items
            .iter()
            .map(|item| match item {
                Obj::Int(value) if *value >= 0 => *value as usize,
                _ => 0,
            })
            .collect(),
        _ => return Err(corrupt()),
    };
    if width.len() != 3 {
        return Err(corrupt());
    }
    let ranges: Vec<(usize, usize)> = match dict.get("Index") {
        Some(Obj::Array(items)) => items
            .chunks(2)
            .map(|pair| {
                let start = match pair.first() {
                    Some(Obj::Int(value)) if *value >= 0 => *value as usize,
                    _ => 0,
                };
                let count = match pair.get(1) {
                    Some(Obj::Int(value)) if *value >= 0 => *value as usize,
                    _ => 0,
                };
                (start, count)
            })
            .collect(),
        _ => {
            let size = match dict.get("Size") {
                Some(Obj::Int(value)) if *value >= 0 => *value as usize,
                _ => 0,
            };
            vec![(0, size)]
        }
    };
    let entry_len: usize = width.iter().sum();
    let mut entries = Vec::new();
    let mut cursor = 0usize;
    for (start, count) in ranges {
        for slot in 0..count {
            if cursor + entry_len > decoded.len() {
                break;
            }
            let entry = &decoded[cursor..cursor + entry_len];
            cursor += entry_len;
            let field = |at: usize| -> u64 {
                if width[at] == 0 {
                    return 0;
                }
                let from: usize = width[..at].iter().sum();
                let mut value = 0u64;
                for byte in &entry[from..from + width[at]] {
                    value = (value << 8) | u64::from(*byte);
                }
                value
            };
            let kind = field(0);
            let one = field(1);
            let two = field(2);
            let number = (start + slot) as u32;
            match kind {
                1 => entries.push((
                    number,
                    XrefEntry::Offset {
                        offset: one as usize,
                        gen: two.min(65535) as u16,
                    },
                )),
                2 => entries.push((
                    number,
                    XrefEntry::InStream {
                        stream: one as usize,
                        index: two as usize,
                    },
                )),
                _ => {}
            }
        }
    }
    // The stream dictionary itself is the trailer for this section.
    let mut trailer = Dict::default();
    for (key, value) in dict.iter() {
        if key != "Type" {
            trailer.set(key.to_string(), value.clone());
        }
    }
    Ok((entries, trailer))
}

/// The classic `xref` table: fixed-width lines of offsets, then `trailer`.
fn read_xref_table(lexer: &mut Lexer<'_>) -> Result<(Vec<(u32, XrefEntry)>, Dict), ResumeError> {
    let mut entries = Vec::new();
    loop {
        let first = lexer.get_obj()?;
        if matches!(&first, Token::Cmd(name) if name == "trailer") {
            break;
        }
        let start = match first {
            Token::Int(value) if value >= 0 => value as u32,
            _ => return Err(corrupt()),
        };
        let count = match lexer.get_obj()? {
            Token::Int(value) if value >= 0 => value as usize,
            _ => return Err(corrupt()),
        };
        for number in start..start.saturating_add(count as u32) {
            let offset = match lexer.get_obj()? {
                Token::Int(value) if value >= 0 => value as u64,
                _ => return Err(corrupt()),
            };
            let gen = match lexer.get_obj()? {
                Token::Int(value) if (0..=65535).contains(&value) => value as u16,
                _ => return Err(corrupt()),
            };
            let flag = match lexer.get_obj()? {
                Token::Cmd(name) => name,
                _ => return Err(corrupt()),
            };
            if flag == "n" {
                entries.push((
                    number,
                    XrefEntry::Offset {
                        offset: offset as usize,
                        gen,
                    },
                ));
            } else {
                entries.push((number, XrefEntry::Free));
            }
        }
    }
    let trailer = match Parser::new(
        Lexer {
            data: lexer.data,
            pos: lexer.pos,
            known: false,
        },
        false,
    )?
    .get_obj()?
    {
        Obj::Dict(dict) => dict,
        _ => return Err(corrupt()),
    };
    Ok((entries, trailer))
}

/// The decoded bytes of a stream, filters applied.
pub(crate) fn stream_data(dict: &Dict, raw: &[u8]) -> Result<Vec<u8>, ResumeError> {
    let filters: Vec<String> = match dict.get("Filter") {
        Some(Obj::Name(name)) => vec![name.clone()],
        Some(Obj::Array(items)) => items
            .iter()
            .filter_map(|item| match item {
                Obj::Name(name) => Some(name.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    let params: Vec<Option<Dict>> = match dict.get("DecodeParms") {
        Some(Obj::Dict(param)) => vec![Some(param.clone())],
        Some(Obj::Array(items)) => items
            .iter()
            .map(|item| match item {
                Obj::Dict(param) => Some(param.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    let mut data = raw.to_vec();
    for (index, filter) in filters.iter().enumerate() {
        let param = params.get(index).cloned().flatten();
        data = apply_filter(filter, param.as_ref(), &data)?;
    }
    Ok(data)
}

/// One filter of a stream, with its decode parameters.
pub(crate) fn apply_filter(
    name: &str,
    param: Option<&Dict>,
    data: &[u8],
) -> Result<Vec<u8>, ResumeError> {
    match name {
        "FlateDecode" | "Fl" => {
            let raw = zlib_inflate(data).map_err(|_| corrupt())?;
            Ok(apply_predictor(param, &raw)?)
        }
        "ASCIIHexDecode" | "AHx" => {
            let mut out = Vec::new();
            let mut first = -1i32;
            for &byte in data {
                if byte == b'>' {
                    break;
                }
                if is_whitespace(byte) {
                    continue;
                }
                let digit = hex_digit(byte);
                if digit < 0 {
                    continue;
                }
                if first < 0 {
                    first = digit;
                } else {
                    out.push(((first << 4) | digit) as u8);
                    first = -1;
                }
            }
            if first >= 0 {
                out.push((first << 4) as u8);
            }
            Ok(out)
        }
        "ASCII85Decode" | "A85" => ascii85(data),
        "RunLengthDecode" | "RL" => run_length(data),
        _ => Err(corrupt()),
    }
}

/// A PDF FlateDecode stream is a zlib stream (RFC 1950): two header bytes,
/// raw DEFLATE, a trailing Adler-32. The shared inflater reads raw DEFLATE,
/// so the wrapper comes off first; a stream without the wrapper still reads.
fn zlib_inflate(data: &[u8]) -> Result<Vec<u8>, ()> {
    if data.len() >= 6 && (data[0] & 0x0F) == 8 {
        let header = (u16::from(data[0]) << 8) | u16::from(data[1]);
        if header % 31 == 0 {
            return inflate(&data[2..]);
        }
    }
    inflate(data)
}

/// The PNG and TIFF predictors of `/DecodeParms`.
fn apply_predictor(param: Option<&Dict>, data: &[u8]) -> Result<Vec<u8>, ResumeError> {
    let Some(param) = param else {
        return Ok(data.to_vec());
    };
    let predictor = match param.get("Predictor") {
        Some(Obj::Int(value)) => *value,
        _ => return Ok(data.to_vec()),
    };
    if predictor <= 1 {
        return Ok(data.to_vec());
    }
    let colors = match param.get("Colors") {
        Some(Obj::Int(value)) if *value > 0 => *value as usize,
        _ => 1,
    };
    let bits = match param.get("BitsPerComponent") {
        Some(Obj::Int(value)) if *value > 0 => *value as usize,
        _ => 8,
    };
    let columns = match param.get("Columns") {
        Some(Obj::Int(value)) if *value > 0 => *value as usize,
        _ => 1,
    };
    let row_len = (colors * bits * columns).div_ceil(8);
    if predictor == 2 {
        // TIFF: each sample added to the one before it in the row.
        let mut out = data.to_vec();
        let mut row = 0;
        while row * row_len < out.len() {
            let end = ((row + 1) * row_len).min(out.len());
            for i in (row * row_len + 1)..end {
                out[i] = out[i].wrapping_add(out[i - 1]);
            }
            row += 1;
        }
        return Ok(out);
    }
    // PNG: a tag byte per row, then the per-tag filtering.
    let bpp = (colors * bits).div_ceil(8).max(1);
    let mut out = Vec::with_capacity(data.len());
    let mut previous = vec![0u8; row_len];
    let mut cursor = 0;
    while cursor < data.len() {
        let tag = data[cursor];
        cursor += 1;
        let end = (cursor + row_len).min(data.len());
        let row: Vec<u8> = data[cursor..end].to_vec();
        cursor = end;
        let mut current = vec![0u8; row.len()];
        for (i, &byte) in row.iter().enumerate() {
            let left = if i >= bpp { current[i - bpp] } else { 0 };
            let up = previous[i];
            let up_left = if i >= bpp { previous[i - bpp] } else { 0 };
            current[i] = match tag {
                0 => byte,
                1 => byte.wrapping_add(left),
                2 => byte.wrapping_add(up),
                3 => byte.wrapping_add(((u16::from(left) + u16::from(up)) / 2) as u8),
                4 => {
                    let p = i32::from(left) + i32::from(up) - i32::from(up_left);
                    let pa = (p - i32::from(left)).abs();
                    let pb = (p - i32::from(up)).abs();
                    let pc = (p - i32::from(up_left)).abs();
                    let nearest = if pa <= pb && pa <= pc {
                        left
                    } else if pb <= pc {
                        up
                    } else {
                        up_left
                    };
                    byte.wrapping_add(nearest)
                }
                _ => byte,
            };
        }
        out.extend_from_slice(&current);
        previous = current;
    }
    Ok(out)
}

fn ascii85(data: &[u8]) -> Result<Vec<u8>, ResumeError> {
    let mut out = Vec::new();
    let mut group: Vec<u8> = Vec::with_capacity(5);
    let mut i = 0;
    if data.starts_with(b"<~") {
        i = 2;
    }
    while i < data.len() {
        let byte = data[i];
        i += 1;
        if is_whitespace(byte) {
            continue;
        }
        if byte == b'~' {
            break;
        }
        if byte == b'z' && group.is_empty() {
            out.extend_from_slice(&[0, 0, 0, 0]);
            continue;
        }
        if !(b'!'..=b'u').contains(&byte) {
            continue;
        }
        group.push(byte - b'!');
        if group.len() == 5 {
            push_ascii85(&mut out, &group, 4)?;
            group.clear();
        }
    }
    if !group.is_empty() {
        let count = group.len();
        while group.len() < 5 {
            group.push(b'u');
        }
        push_ascii85(&mut out, &group, count - 1)?;
    }
    Ok(out)
}

fn push_ascii85(out: &mut Vec<u8>, group: &[u8], keep: usize) -> Result<(), ResumeError> {
    let mut value: u32 = 0;
    for &digit in group {
        value = value
            .checked_mul(85)
            .and_then(|value| value.checked_add(u32::from(digit)))
            .ok_or_else(corrupt)?;
    }
    out.extend_from_slice(&value.to_be_bytes()[..keep]);
    Ok(())
}

fn run_length(data: &[u8]) -> Result<Vec<u8>, ResumeError> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < data.len() {
        let length = data[i];
        i += 1;
        if length == 128 {
            break;
        }
        if length < 128 {
            let count = usize::from(length) + 1;
            if i + count > data.len() {
                return Err(corrupt());
            }
            out.extend_from_slice(&data[i..i + count]);
            i += count;
        } else {
            if i >= data.len() {
                return Err(corrupt());
            }
            let count = 257 - usize::from(length);
            out.extend(std::iter::repeat_n(data[i], count));
            i += 1;
        }
    }
    Ok(out)
}

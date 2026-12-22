//! A small JSON reader and writer.
//!
//! The workspace has no third-party dependencies in its core, so this is the
//! one parser everything shares: the settings store, the providers' requests
//! and replies, the Deepgram stream and the history file.

use std::fmt::{self, Write as _};

/// A JSON value. Objects keep their keys in the order they were read or built.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
}

/// What went wrong while reading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub message: String,
    /// The byte offset in the input where reading stopped.
    pub offset: usize,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at byte {}", self.message, self.offset)
    }
}

impl std::error::Error for ParseError {}

/// The deepest nesting accepted, so a hostile document cannot exhaust the stack.
const MAX_DEPTH: usize = 128;

impl Value {
    /// The member of an object, or `None` for anything else.
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Object(members) => members.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// The member of an object, or `Value::Null` when it is missing.
    pub fn at(&self, key: &str) -> &Value {
        self.get(key).unwrap_or(&Value::Null)
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Number(n) => Some(*n),
            _ => None,
        }
    }

    /// The number as a whole `i64`, when it is one.
    pub fn as_i64(&self) -> Option<i64> {
        self.as_f64()
            .filter(|n| n.fract() == 0.0 && n.abs() < 9.0e15)
            .map(|n| n as i64)
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Value]> {
        match self {
            Value::Array(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&[(String, Value)]> {
        match self {
            Value::Object(members) => Some(members),
            _ => None,
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    /// A string member, or `""` when it is missing or not a string.
    pub fn str_at(&self, key: &str) -> &str {
        self.at(key).as_str().unwrap_or("")
    }

    /// A number member, or `default` when it is missing or not a number.
    pub fn num_at(&self, key: &str, default: f64) -> f64 {
        self.at(key).as_f64().unwrap_or(default)
    }

    /// A boolean member, or `default` when it is missing or not a boolean.
    pub fn bool_at(&self, key: &str, default: bool) -> bool {
        self.at(key).as_bool().unwrap_or(default)
    }

    /// The value as compact JSON.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }

    fn write(&self, out: &mut String) {
        match self {
            Value::Null => out.push_str("null"),
            Value::Bool(true) => out.push_str("true"),
            Value::Bool(false) => out.push_str("false"),
            Value::Number(n) => write_number(*n, out),
            Value::String(s) => write_string(s, out),
            Value::Array(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.write(out);
                }
                out.push(']');
            }
            Value::Object(members) => {
                out.push('{');
                for (i, (key, value)) in members.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_string(key, out);
                    out.push(':');
                    value.write(out);
                }
                out.push('}');
            }
        }
    }
}

impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Value::String(s.to_string())
    }
}

impl From<String> for Value {
    fn from(s: String) -> Self {
        Value::String(s)
    }
}

impl From<bool> for Value {
    fn from(b: bool) -> Self {
        Value::Bool(b)
    }
}

impl From<f64> for Value {
    fn from(n: f64) -> Self {
        Value::Number(n)
    }
}

impl From<i64> for Value {
    fn from(n: i64) -> Self {
        Value::Number(n as f64)
    }
}

impl From<i32> for Value {
    fn from(n: i32) -> Self {
        Value::Number(f64::from(n))
    }
}

impl From<u32> for Value {
    fn from(n: u32) -> Self {
        Value::Number(f64::from(n))
    }
}

impl From<usize> for Value {
    fn from(n: usize) -> Self {
        Value::Number(n as f64)
    }
}

impl From<u64> for Value {
    fn from(n: u64) -> Self {
        Value::Number(n as f64)
    }
}

impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(v: Option<T>) -> Self {
        v.map_or(Value::Null, Into::into)
    }
}

/// Builds an object from its members.
pub fn object(members: Vec<(&str, Value)>) -> Value {
    Value::Object(
        members
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
    )
}

/// Builds an array.
pub fn array(items: Vec<Value>) -> Value {
    Value::Array(items)
}

fn write_number(n: f64, out: &mut String) {
    if !n.is_finite() {
        out.push_str("null");
    } else if n.fract() == 0.0 && n.abs() < 1.0e15 {
        let _ = write!(out, "{}", n as i64);
    } else {
        let _ = write!(out, "{n}");
    }
}

fn write_string(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Reads one JSON document. Trailing whitespace is allowed, anything else is not.
pub fn parse(input: &str) -> Result<Value, ParseError> {
    let mut reader = Reader {
        bytes: input.as_bytes(),
        pos: 0,
    };
    reader.skip_whitespace();
    let value = reader.value(0)?;
    reader.skip_whitespace();
    if reader.pos != reader.bytes.len() {
        return Err(reader.error("unexpected text after the value"));
    }
    Ok(value)
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn error(&self, message: &str) -> ParseError {
        ParseError {
            message: message.to_string(),
            offset: self.pos,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn expect(&mut self, byte: u8) -> Result<(), ParseError> {
        if self.peek() == Some(byte) {
            self.pos += 1;
            Ok(())
        } else {
            Err(self.error(&format!("expected '{}'", byte as char)))
        }
    }

    fn literal(&mut self, word: &str, value: Value) -> Result<Value, ParseError> {
        if self.bytes[self.pos..].starts_with(word.as_bytes()) {
            self.pos += word.len();
            Ok(value)
        } else {
            Err(self.error("invalid value"))
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, ParseError> {
        if depth > MAX_DEPTH {
            return Err(self.error("nesting is too deep"));
        }
        match self.peek() {
            None => Err(self.error("unexpected end of input")),
            Some(b'n') => self.literal("null", Value::Null),
            Some(b't') => self.literal("true", Value::Bool(true)),
            Some(b'f') => self.literal("false", Value::Bool(false)),
            Some(b'"') => Ok(Value::String(self.string()?)),
            Some(b'[') => {
                self.pos += 1;
                let mut items = Vec::new();
                self.skip_whitespace();
                if self.peek() == Some(b']') {
                    self.pos += 1;
                    return Ok(Value::Array(items));
                }
                loop {
                    self.skip_whitespace();
                    items.push(self.value(depth + 1)?);
                    self.skip_whitespace();
                    match self.peek() {
                        Some(b',') => self.pos += 1,
                        Some(b']') => {
                            self.pos += 1;
                            return Ok(Value::Array(items));
                        }
                        _ => return Err(self.error("expected ',' or ']'")),
                    }
                }
            }
            Some(b'{') => {
                self.pos += 1;
                let mut members: Vec<(String, Value)> = Vec::new();
                self.skip_whitespace();
                if self.peek() == Some(b'}') {
                    self.pos += 1;
                    return Ok(Value::Object(members));
                }
                loop {
                    self.skip_whitespace();
                    let key = self.string()?;
                    self.skip_whitespace();
                    self.expect(b':')?;
                    self.skip_whitespace();
                    let value = self.value(depth + 1)?;
                    members.retain(|(k, _)| *k != key);
                    members.push((key, value));
                    self.skip_whitespace();
                    match self.peek() {
                        Some(b',') => self.pos += 1,
                        Some(b'}') => {
                            self.pos += 1;
                            return Ok(Value::Object(members));
                        }
                        _ => return Err(self.error("expected ',' or '}'")),
                    }
                }
            }
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(_) => Err(self.error("invalid value")),
        }
    }

    fn number(&mut self) -> Result<Value, ParseError> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        let digits = |reader: &Self| {
            reader.bytes[reader.pos..]
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .count()
        };
        let int_digits = digits(self);
        if int_digits == 0 {
            return Err(self.error("invalid number"));
        }
        if self.bytes[start] == b'0' && int_digits > 1 {
            return Err(self.error("invalid number"));
        }
        self.pos += int_digits;
        if self.peek() == Some(b'.') {
            self.pos += 1;
            let fraction = digits(self);
            if fraction == 0 {
                return Err(self.error("invalid number"));
            }
            self.pos += fraction;
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let exponent = digits(self);
            if exponent == 0 {
                return Err(self.error("invalid number"));
            }
            self.pos += exponent;
        }
        let text = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| self.error("invalid number"))?;
        text.parse::<f64>()
            .map(Value::Number)
            .map_err(|_| self.error("invalid number"))
    }

    fn string(&mut self) -> Result<String, ParseError> {
        self.expect(b'"')?;
        let mut out = String::new();
        loop {
            let byte = self
                .peek()
                .ok_or_else(|| self.error("unterminated string"))?;
            match byte {
                b'"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                b'\\' => {
                    self.pos += 1;
                    let escape = self
                        .peek()
                        .ok_or_else(|| self.error("unterminated string"))?;
                    self.pos += 1;
                    match escape {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let first = self.hex4()?;
                            if (0xD800..0xDC00).contains(&first) {
                                // A high surrogate and the low one after it
                                // are one character.
                                let before_pair = self.pos;
                                let second = if self.peek() == Some(b'\\')
                                    && self.bytes.get(self.pos + 1) == Some(&b'u')
                                {
                                    self.pos += 2;
                                    Some(self.hex4()?)
                                } else {
                                    None
                                };
                                match second {
                                    Some(second) if (0xDC00..0xE000).contains(&second) => {
                                        let combined =
                                            0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00);
                                        out.push(
                                            char::from_u32(combined)
                                                .ok_or_else(|| self.error("invalid escape"))?,
                                        );
                                    }
                                    _ => {
                                        // Half a pair. JavaScript keeps it;
                                        // a Rust string cannot, so the
                                        // replacement character takes its
                                        // place. What follows is not the other
                                        // half and is read again on its own.
                                        out.push('\u{FFFD}');
                                        self.pos = before_pair;
                                    }
                                }
                            } else if (0xDC00..0xE000).contains(&first) {
                                out.push('\u{FFFD}');
                            } else {
                                out.push(
                                    char::from_u32(first)
                                        .ok_or_else(|| self.error("invalid escape"))?,
                                );
                            }
                        }
                        _ => return Err(self.error("invalid escape")),
                    }
                }
                b if b < 0x20 => return Err(self.error("control character in a string")),
                _ => {
                    // Copy the whole UTF-8 sequence.
                    let start = self.pos;
                    let len = utf8_len(byte);
                    if start + len > self.bytes.len() {
                        return Err(self.error("invalid UTF-8"));
                    }
                    let piece = std::str::from_utf8(&self.bytes[start..start + len])
                        .map_err(|_| self.error("invalid UTF-8"))?;
                    out.push_str(piece);
                    self.pos += len;
                }
            }
        }
    }

    fn hex4(&mut self) -> Result<u32, ParseError> {
        if self.pos + 4 > self.bytes.len() {
            return Err(self.error("invalid escape"));
        }
        let text = std::str::from_utf8(&self.bytes[self.pos..self.pos + 4])
            .map_err(|_| self.error("invalid escape"))?;
        let value = u32::from_str_radix(text, 16).map_err(|_| self.error("invalid escape"))?;
        self.pos += 4;
        Ok(value)
    }
}

fn utf8_len(first: u8) -> usize {
    match first {
        0x00..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        _ => 4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_every_kind_of_value() {
        let v = parse(r#"{"a": [1, -2.5, 1e3, true, false, null], "b": "x\ny", "c": {}}"#).unwrap();
        let items = v.at("a").as_array().unwrap();
        assert_eq!(items[0], Value::Number(1.0));
        assert_eq!(items[1], Value::Number(-2.5));
        assert_eq!(items[2], Value::Number(1000.0));
        assert_eq!(items[3], Value::Bool(true));
        assert_eq!(items[4], Value::Bool(false));
        assert!(items[5].is_null());
        assert_eq!(v.str_at("b"), "x\ny");
        assert_eq!(v.at("c").as_object().unwrap().len(), 0);
    }

    #[test]
    fn writes_compact_json_that_reads_back() {
        let v = object(vec![
            ("name", "CloakIQ \"Rust\"".into()),
            ("n", 42.into()),
            ("f", 0.5.into()),
            ("ok", true.into()),
            ("none", Value::Null),
            ("list", array(vec![1.into(), "two".into()])),
        ]);
        let text = v.to_json();
        assert_eq!(
            text,
            r#"{"name":"CloakIQ \"Rust\"","n":42,"f":0.5,"ok":true,"none":null,"list":[1,"two"]}"#
        );
        assert_eq!(parse(&text).unwrap(), v);
    }

    #[test]
    fn escapes_are_decoded() {
        let v = parse(r#""a\u00e9\ud83d\ude00\t\\\/\b\f\r""#).unwrap();
        assert_eq!(v.as_str().unwrap(), "aé😀\t\\/\u{8}\u{c}\r");
    }

    #[test]
    fn half_a_surrogate_pair_becomes_the_replacement_character() {
        // JSON.parse accepts these; the string it returns cannot be held in
        // a Rust string, so the replacement character takes the half's place.
        for (text, expected) in [
            (r#""\ud83d""#, "\u{FFFD}"),
            (r#""\ude00""#, "\u{FFFD}"),
            (r#""a\ud83db""#, "a\u{FFFD}b"),
            (r#""\ud83d\u0041""#, "\u{FFFD}A"),
            (r#""\ud83d\n""#, "\u{FFFD}\n"),
            (r#""\ud83d\ud83d\ude00""#, "\u{FFFD}\u{1f600}"),
            (r#""\ud83d\ude00\ude00""#, "\u{1f600}\u{FFFD}"),
        ] {
            assert_eq!(parse(text).unwrap().as_str().unwrap(), expected, "{text}");
        }
        assert!(parse(r#""\ud83d\x""#).is_err());
    }

    #[test]
    fn non_ascii_text_survives_a_round_trip() {
        let text = "¿cómo estás? — 日本語 🎯";
        let v = Value::from(text);
        assert_eq!(parse(&v.to_json()).unwrap(), v);
    }

    #[test]
    fn a_later_member_replaces_an_earlier_one() {
        let v = parse(r#"{"a": 1, "b": 2, "a": 3}"#).unwrap();
        assert_eq!(v.at("a").as_i64(), Some(3));
        assert_eq!(v.as_object().unwrap().len(), 2);
    }

    #[test]
    fn malformed_documents_are_rejected() {
        for bad in [
            "",
            "{",
            "[1,]",
            "{\"a\":}",
            "01",
            "1.",
            "1e",
            "\"abc",
            "\"\\x\"",
            "tru",
            "{} x",
            "[1 2]",
            "{\"a\" 1}",
            "-",
        ] {
            assert!(parse(bad).is_err(), "{bad:?} should not parse");
        }
    }

    #[test]
    fn deep_nesting_is_refused_rather_than_overflowing() {
        let deep = "[".repeat(MAX_DEPTH + 2) + &"]".repeat(MAX_DEPTH + 2);
        assert!(parse(&deep).is_err());
        let ok = "[".repeat(MAX_DEPTH) + &"]".repeat(MAX_DEPTH);
        assert!(parse(&ok).is_ok());
    }

    #[test]
    fn whitespace_is_allowed_around_the_document() {
        assert_eq!(
            parse(" \n\t[ 1 , 2 ]\r\n").unwrap(),
            array(vec![1.into(), 2.into()])
        );
    }

    #[test]
    fn missing_members_read_as_null() {
        let v = parse("{}").unwrap();
        assert!(v.at("nope").is_null());
        assert_eq!(v.str_at("nope"), "");
        assert_eq!(v.num_at("nope", 7.0), 7.0);
        assert!(v.bool_at("nope", true));
    }
}

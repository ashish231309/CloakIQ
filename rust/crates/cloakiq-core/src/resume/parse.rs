//! Whatever a language model answered -> a clean candidate profile.
//!
//! Ported from `src/lib/resume/parse.ts`.
//!
//! Models are unreliable JSON writers: they wrap the output in code fences,
//! add prose around it, leave trailing commas, use smart or single quotes,
//! forget to escape the quotes inside text, return arrays or objects where
//! a string was asked for, invent keys, or get cut off in the middle of an
//! object. The object is read by a small tolerant reader that accepts all
//! of that and knows when the input simply ended too early.

use crate::regex::{self, Regex};
use crate::resume::{profile_limit, ErrorCode, ResumeError, PROFILE_KEYS};
use crate::store::CandidateProfile;
use crate::text::{collapse_whitespace, is_space, trim, utf16_len, utf16_slice};

// --- The tolerant JSON reader ----------------------------------------------

/// A value the tolerant reader produced.
#[derive(Debug, Clone, PartialEq)]
pub enum Loose {
    Null,
    Bool(bool),
    Number(f64),
    Str(String),
    Array(Vec<Loose>),
    /// The members in the order they were written; a key written twice
    /// keeps its place and takes the later value.
    Object(Vec<(String, Loose)>),
}

/// The reader could not read a value.
struct LooseError {
    /// The input ended where the reader still needed more.
    at_end: bool,
}

type Read<T> = Result<T, LooseError>;

/// The characters the reader looks for, as the UTF-16 code units it reads.
const QUOTE: u16 = '"' as u16;
const APOSTROPHE: u16 = '\'' as u16;
const BACKTICK: u16 = '`' as u16;
const COMMA: u16 = ',' as u16;
const COLON: u16 = ':' as u16;
const OPEN_BRACE: u16 = '{' as u16;
const CLOSE_BRACE: u16 = '}' as u16;
const OPEN_BRACKET: u16 = '[' as u16;
const CLOSE_BRACKET: u16 = ']' as u16;
const SLASH: u16 = '/' as u16;
const STAR: u16 = '*' as u16;
const BACKSLASH: u16 = '\\' as u16;
const NEWLINE: u16 = '\n' as u16;
const SPACE: u16 = ' ' as u16;
const TAB: u16 = '\t' as u16;
const CARRIAGE_RETURN: u16 = '\r' as u16;
/// U+201C, the left double quotation mark.
const LEFT_DOUBLE: u16 = 0x201c;
/// U+2018, the left single quotation mark.
const LEFT_SINGLE: u16 = 0x2018;
/// U+201E, the double low-9 quotation mark.
const LOW_DOUBLE: u16 = 0x201e;
/// U+00AB, the left-pointing double angle quotation mark.
const LEFT_ANGLE: u16 = 0x00ab;
/// U+201D, the right double quotation mark.
const RIGHT_DOUBLE: u16 = 0x201d;
/// U+2019, the right single quotation mark.
const RIGHT_SINGLE: u16 = 0x2019;
/// U+00BB, the right-pointing double angle quotation mark.
const RIGHT_ANGLE: u16 = 0x00bb;

/// Reads values out of UTF-16 code units, as JavaScript does, so that an
/// escaped surrogate pair and a literal emoji are the same thing.
struct Reader<'a> {
    src: &'a [u16],
    pos: usize,
}

fn is_quote(c: u16) -> bool {
    matches!(
        c,
        QUOTE | APOSTROPHE | BACKTICK | LEFT_DOUBLE | LEFT_SINGLE | LOW_DOUBLE | LEFT_ANGLE
    )
}

/// The quote that closes a string opened by `open`.
fn closing_quote(open: u16) -> u16 {
    match open {
        LEFT_DOUBLE | LOW_DOUBLE => RIGHT_DOUBLE,
        LEFT_SINGLE => RIGHT_SINGLE,
        LEFT_ANGLE => RIGHT_ANGLE,
        other => other,
    }
}

fn is_closer(open: u16, c: u16) -> bool {
    if c == closing_quote(open) {
        return true;
    }
    // Models mix straight and curly quotes.
    if matches!(open, LEFT_DOUBLE | LOW_DOUBLE | LEFT_ANGLE) && (c == QUOTE || c == LEFT_DOUBLE) {
        return true;
    }
    open == LEFT_SINGLE && c == APOSTROPHE
}

fn is_ws(c: u16) -> bool {
    matches!(
        c,
        SPACE | TAB | NEWLINE | CARRIAGE_RETURN | 0xfeff | 0x200b | 0x00a0
    )
}

fn is_space_unit(unit: u16) -> bool {
    char::from_u32(unit as u32).is_some_and(is_space)
}

fn trim_units(units: &[u16]) -> &[u16] {
    let start = units
        .iter()
        .position(|unit| !is_space_unit(*unit))
        .unwrap_or(units.len());
    let end = units
        .iter()
        .rposition(|unit| !is_space_unit(*unit))
        .map_or(start, |at| at + 1);
    &units[start..end]
}

/// The code units of a piece of text.
fn units_of(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn find_units(haystack: &[u16], needle: &[u16]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

impl Reader<'_> {
    fn fail(&self) -> LooseError {
        LooseError {
            at_end: self.pos >= self.src.len(),
        }
    }

    fn at(&self, index: usize) -> Option<u16> {
        self.src.get(index).copied()
    }

    fn skip_ws(&mut self) {
        let n = self.src.len();
        while self.pos < n {
            let c = self.src[self.pos];
            if is_ws(c) {
                self.pos += 1;
            } else if c == SLASH && self.at(self.pos + 1) == Some(SLASH) {
                while self.pos < n && self.src[self.pos] != NEWLINE {
                    self.pos += 1;
                }
            } else if c == SLASH && self.at(self.pos + 1) == Some(STAR) {
                self.pos = match find_units(&self.src[self.pos + 2..], &[STAR, SLASH]) {
                    Some(end) => self.pos + 4 + end,
                    None => n,
                };
            } else {
                break;
            }
        }
    }

    /// After a candidate closing quote, does what follows look like the end
    /// of a JSON string?
    fn closes_string(&self, after_quote: usize) -> bool {
        let n = self.src.len();
        let mut j = after_quote;
        let mut saw_newline = false;
        loop {
            while j < n && is_ws(self.src[j]) {
                if self.src[j] == NEWLINE {
                    saw_newline = true;
                }
                j += 1;
            }
            if j < n && self.src[j] == SLASH && self.at(j + 1) == Some(SLASH) {
                while j < n && self.src[j] != NEWLINE {
                    j += 1;
                }
            } else if j < n && self.src[j] == SLASH && self.at(j + 1) == Some(STAR) {
                j = match find_units(&self.src[j + 2..], &[STAR, SLASH]) {
                    Some(end) => j + 4 + end,
                    None => n,
                };
            } else {
                break;
            }
        }
        if j >= n {
            return true;
        }
        let c = self.src[j];
        if matches!(c, COMMA | CLOSE_BRACE | CLOSE_BRACKET | COLON) {
            return true;
        }
        // A missing comma between members: the next member starts on a new
        // line with a quote.
        saw_newline && is_quote(c)
    }

    fn string(&mut self) -> Read<String> {
        let n = self.src.len();
        let open = self.src[self.pos];
        self.pos += 1;
        let mut out: Vec<u16> = Vec::new();
        while self.pos < n {
            let c = self.src[self.pos];
            if c == BACKSLASH {
                let Some(next) = self.at(self.pos + 1) else {
                    self.pos = n;
                    break;
                };
                self.pos += 2;
                match next {
                    0x6e => out.push(NEWLINE),
                    0x74 => out.push(TAB),
                    0x72 | 0x62 | 0x66 => {}
                    0x75 => {
                        let end = (self.pos + 4).min(n);
                        let hex = &self.src[self.pos..end];
                        if hex.len() == 4 && hex.iter().all(|digit| is_hex_digit(*digit)) {
                            let mut value = 0u16;
                            for digit in hex {
                                value = value * 16 + hex_value(*digit);
                            }
                            out.push(value);
                            self.pos += 4;
                        } else {
                            out.push(0x75);
                        }
                    }
                    other => out.push(other),
                }
                continue;
            }
            if is_closer(open, c) && self.closes_string(self.pos + 1) {
                self.pos += 1;
                return Ok(String::from_utf16_lossy(&out));
            }
            // Raw newlines and unescaped inner quotes are taken as they are.
            out.push(c);
            self.pos += 1;
        }
        Err(self.fail())
    }

    fn bare(&mut self) -> Read<Loose> {
        let n = self.src.len();
        let start = self.pos;
        while self.pos < n
            && !matches!(
                self.src[self.pos],
                COMMA | CLOSE_BRACE | CLOSE_BRACKET | NEWLINE
            )
        {
            self.pos += 1;
        }
        let word = trim_units(&self.src[start..self.pos]);
        if word.is_empty() {
            return Err(self.fail());
        }
        let lower = String::from_utf16_lossy(word).to_lowercase();
        Ok(match lower.as_str() {
            "null" | "none" | "undefined" | "nil" => Loose::Null,
            "true" => Loose::Bool(true),
            "false" => Loose::Bool(false),
            _ => match number(word) {
                Some(value) => Loose::Number(value),
                None => Loose::Str(String::from_utf16_lossy(word)),
            },
        })
    }

    fn value(&mut self, depth: usize) -> Read<Loose> {
        if depth > 40 {
            return Err(self.fail());
        }
        self.skip_ws();
        if self.pos >= self.src.len() {
            return Err(self.fail());
        }
        let c = self.src[self.pos];
        match c {
            OPEN_BRACE => self.object(depth).map(Loose::Object),
            OPEN_BRACKET => self.array(depth).map(Loose::Array),
            c if is_quote(c) => self.string().map(Loose::Str),
            _ => self.bare(),
        }
    }

    fn object(&mut self, depth: usize) -> Read<Vec<(String, Loose)>> {
        let n = self.src.len();
        self.pos += 1;
        let mut members: Vec<(String, Loose)> = Vec::new();
        loop {
            self.skip_ws();
            if self.pos >= n {
                return Err(self.fail());
            }
            let c = self.src[self.pos];
            if c == CLOSE_BRACE {
                self.pos += 1;
                return Ok(js_order(members));
            }
            // Stray, trailing and doubled commas are skipped.
            if c == COMMA {
                self.pos += 1;
                continue;
            }
            let key = if is_quote(c) {
                self.string()?
            } else {
                let start = self.pos;
                while self.pos < n
                    && !matches!(
                        self.src[self.pos],
                        COLON | NEWLINE | CLOSE_BRACE | OPEN_BRACE
                    )
                {
                    self.pos += 1;
                }
                let key = trim_units(&self.src[start..self.pos]);
                if key.is_empty() {
                    return Err(self.fail());
                }
                String::from_utf16_lossy(key)
            };
            self.skip_ws();
            if self.pos >= n {
                return Err(self.fail());
            }
            if self.src[self.pos] != COLON {
                return Err(self.fail());
            }
            self.pos += 1;
            let value = self.value(depth + 1)?;
            match members.iter_mut().find(|(name, _)| *name == key) {
                Some(slot) => slot.1 = value,
                None => members.push((key, value)),
            }
            self.skip_ws();
            if self.pos >= n {
                return Err(self.fail());
            }
            if self.src[self.pos] == COMMA {
                self.pos += 1;
            }
            // Anything else is a missing comma: the loop reads the next
            // member.
        }
    }

    fn array(&mut self, depth: usize) -> Read<Vec<Loose>> {
        let n = self.src.len();
        self.pos += 1;
        let mut items: Vec<Loose> = Vec::new();
        loop {
            self.skip_ws();
            if self.pos >= n {
                return Err(self.fail());
            }
            let c = self.src[self.pos];
            if c == CLOSE_BRACKET {
                self.pos += 1;
                return Ok(items);
            }
            if c == COMMA {
                self.pos += 1;
                continue;
            }
            items.push(self.value(depth + 1)?);
            self.skip_ws();
            if self.pos >= n {
                return Err(self.fail());
            }
            if self.src[self.pos] == COMMA {
                self.pos += 1;
            }
        }
    }
}

/// The order JavaScript lists an object's keys in: whole-number keys first,
/// smallest first, then the rest in the order they were written. The order
/// decides which of several values is taken, so it has to be the same.
fn js_order(members: Vec<(String, Loose)>) -> Vec<(String, Loose)> {
    let index = |key: &str| -> Option<u32> {
        if key.is_empty() || key.len() > 10 || !key.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        if key.len() > 1 && key.starts_with('0') {
            return None;
        }
        // 2^32 - 1 is not an array index; 2^32 - 2 is the last one.
        key.parse::<u32>().ok().filter(|value| *value < u32::MAX)
    };
    if !members.iter().any(|(key, _)| index(key).is_some()) {
        return members;
    }
    let mut numbers: Vec<(u32, (String, Loose))> = Vec::new();
    let mut named: Vec<(String, Loose)> = Vec::new();
    for (key, value) in members {
        match index(&key) {
            Some(number) => numbers.push((number, (key, value))),
            None => named.push((key, value)),
        }
    }
    numbers.sort_by_key(|(number, _)| *number);
    numbers
        .into_iter()
        .map(|(_, member)| member)
        .chain(named)
        .collect()
}

fn is_hex_digit(unit: u16) -> bool {
    matches!(unit, 0x30..=0x39 | 0x41..=0x46 | 0x61..=0x66)
}

fn hex_value(unit: u16) -> u16 {
    match unit {
        0x30..=0x39 => unit - 0x30,
        0x41..=0x46 => unit - 0x41 + 10,
        _ => unit - 0x61 + 10,
    }
}

/// A bare word that is a number, as JavaScript's number grammar writes it:
/// `-?digits(.digits)?(e[+-]?digits)?`.
fn number(word: &[u16]) -> Option<f64> {
    let digits = |i: &mut usize| {
        let start = *i;
        while word
            .get(*i)
            .is_some_and(|digit| (0x30..=0x39).contains(digit))
        {
            *i += 1;
        }
        *i > start
    };
    let mut i = 0;
    if word.first() == Some(&(b'-' as u16)) {
        i += 1;
    }
    if !digits(&mut i) {
        return None;
    }
    if word.get(i) == Some(&(b'.' as u16)) {
        i += 1;
        if !digits(&mut i) {
            return None;
        }
    }
    if matches!(word.get(i), Some(0x65 | 0x45)) {
        i += 1;
        if matches!(word.get(i), Some(0x2b | 0x2d)) {
            i += 1;
        }
        if !digits(&mut i) {
            return None;
        }
    }
    if i != word.len() {
        return None;
    }
    String::from_utf16_lossy(word).parse::<f64>().ok()
}

/// `String(number)` in JavaScript.
fn js_number(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value == 0.0 {
        return "0".to_string();
    }
    if value < 0.0 {
        return format!("-{}", js_number(-value));
    }
    if value.is_infinite() {
        return "Infinity".to_string();
    }
    // The shortest digits that read back as the same number, and where the
    // point goes: value = digits * 10^(point - digits.len()).
    let scientific = format!("{value:e}");
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let digits = digits.trim_end_matches('0');
    let digits = if digits.is_empty() { "0" } else { digits };
    let point = exponent.parse::<i32>().unwrap_or(0) + 1;
    let k = digits.len() as i32;
    if k <= point && point <= 21 {
        format!("{digits}{}", "0".repeat((point - k) as usize))
    } else if 0 < point && point <= 21 {
        format!(
            "{}.{}",
            &digits[..point as usize],
            &digits[point as usize..]
        )
    } else if -6 < point && point <= 0 {
        format!("0.{}{}", "0".repeat((-point) as usize), digits)
    } else {
        let exponent = point - 1;
        let sign = if exponent >= 0 { "+" } else { "-" };
        let rest = &digits[1..];
        if rest.is_empty() {
            format!("{}e{}{}", &digits[..1], sign, exponent.abs())
        } else {
            format!("{}.{}e{}{}", &digits[..1], rest, sign, exponent.abs())
        }
    }
}

// --- Key mapping -----------------------------------------------------------

fn norm_key(key: &str) -> String {
    key.to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .collect()
}

/// Close variants of the 12 keys that were asked for. Anything else is an
/// unknown key and is ignored.
const ALIASES: &[(&str, &str)] = &[
    ("name", "fullName"),
    ("candidatename", "fullName"),
    ("yourname", "fullName"),
    ("emailaddress", "email"),
    ("mail", "email"),
    ("emailid", "email"),
    ("phonenumber", "phone"),
    ("mobile", "phone"),
    ("mobilenumber", "phone"),
    ("contactnumber", "phone"),
    ("telephone", "phone"),
    ("address", "location"),
    ("city", "location"),
    ("currentlocation", "location"),
    ("professionalsummary", "summary"),
    ("profilesummary", "summary"),
    ("objective", "summary"),
    ("careerobjective", "summary"),
    ("about", "summary"),
    ("technicalskills", "skills"),
    ("keyskills", "skills"),
    ("coreskills", "skills"),
    ("skillset", "skills"),
    ("workexperience", "experience"),
    ("professionalexperience", "experience"),
    ("employment", "experience"),
    ("employmenthistory", "experience"),
    ("workhistory", "experience"),
    ("personalprojects", "projects"),
    ("keyprojects", "projects"),
    ("academicprojects", "projects"),
    ("educationalqualification", "education"),
    ("academics", "education"),
    ("qualifications", "education"),
    ("educationdetails", "education"),
    ("certification", "certifications"),
    ("certificates", "certifications"),
    ("certs", "certifications"),
    ("licenses", "certifications"),
    ("linkedinurl", "linkedin"),
    ("linkedinprofile", "linkedin"),
    ("linkedinlink", "linkedin"),
    ("githuburl", "github"),
    ("githubprofile", "github"),
    ("githublink", "github"),
];

fn canonical_key(key: &str) -> Option<&'static str> {
    let wanted = norm_key(key);
    PROFILE_KEYS
        .iter()
        .find(|name| norm_key(name) == wanted)
        .copied()
}

fn alias_key(key: &str) -> Option<&'static str> {
    let wanted = norm_key(key);
    ALIASES
        .iter()
        .find(|(alias, _)| *alias == wanted)
        .map(|(_, key)| *key)
}

/// The known keys of an object, in the order they were written.
fn map_keys(obj: &[(String, Loose)]) -> Vec<(String, Loose)> {
    let mut out: Vec<(String, Loose)> = Vec::new();
    for (key, value) in obj {
        if let Some(canon) = canonical_key(key) {
            if !out.iter().any(|(name, _)| name == canon) {
                out.push((canon.to_string(), value.clone()));
            }
        }
    }
    for (key, value) in obj {
        if let Some(alias) = alias_key(key) {
            let taken = out.iter().any(|(name, existing)| {
                name == alias
                    && !matches!(existing, Loose::Null)
                    && *existing != Loose::Str(String::new())
            });
            if !taken {
                match out.iter_mut().find(|(name, _)| name == alias) {
                    Some(slot) => slot.1 = value.clone(),
                    None => out.push((alias.to_string(), value.clone())),
                }
            }
        }
    }
    out
}

fn known_key_count(obj: &[(String, Loose)]) -> usize {
    obj.iter()
        .filter(|(key, _)| canonical_key(key).is_some() || alias_key(key).is_some())
        .count()
}

/// `{"profile": {...12 keys...}}` -> the inner object.
fn unwrap_object(obj: Vec<(String, Loose)>) -> Vec<(String, Loose)> {
    if known_key_count(&obj) >= 3 {
        return obj;
    }
    for (_, value) in &obj {
        if let Loose::Object(members) = value {
            if known_key_count(members) >= 3 {
                return members.clone();
            }
        }
    }
    obj
}

// --- Finding the object in the model's text --------------------------------

const THINK: &str = r"<think(?:ing)?>[\s\S]*?</think(?:ing)?>";

fn clean_model_text(raw: &str) -> String {
    // Reasoning models think first; what they thought is not the answer.
    let pattern = Regex::new(THINK, true).expect("the think pattern");
    let text = pattern.replace_all(raw, " ");
    text.chars()
        .filter(|c| !(('\u{200b}'..='\u{200d}').contains(c) || *c == '\u{feff}'))
        .collect()
}

/// What [`extract_json_object`] found.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractedJson {
    /// The object, with its keys as the model wrote them.
    pub obj: Option<Vec<(String, Loose)>>,
    /// The text started a JSON object but ended before it was complete.
    pub truncated: bool,
    /// A valid but empty `{}` was found: the model had nothing to report.
    pub empty_object: bool,
}

/// Finds the first object in `raw` that reads and looks like a profile.
/// Handles fences, prose around it, trailing commas, smart and single
/// quotes, unescaped inner quotes, raw newlines in strings, `null` and
/// `None`, and objects nested under a wrapper key.
pub fn extract_json_object(raw: &str) -> ExtractedJson {
    let text = clean_model_text(raw);
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut truncated = false;
    let mut empty_object = false;
    // Once one candidate has failed to read, the objects NESTED inside it (a
    // project, an experience entry) must not be mistaken for the profile
    // itself, so they have to look like a real profile: 3 or more known
    // keys.
    let mut failed = false;
    let mut attempts = 0;
    let mut next = find_units(&units, &[OPEN_BRACE]);
    while let Some(at) = next {
        if attempts >= 30 {
            break;
        }
        attempts += 1;
        let mut reader = Reader {
            src: &units,
            pos: at,
        };
        match reader.value(0) {
            Ok(Loose::Object(members)) => {
                if members.is_empty() {
                    empty_object = true;
                }
                let inner = unwrap_object(members);
                if known_key_count(&inner) >= if failed { 3 } else { 1 } {
                    return ExtractedJson {
                        obj: Some(inner),
                        truncated: false,
                        empty_object: false,
                    };
                }
            }
            Ok(_) => {}
            Err(error) => {
                failed = true;
                if error.at_end {
                    truncated = true;
                }
            }
        }
        next = find_units(&units[at + 1..], &[OPEN_BRACE]).map(|found| at + 1 + found);
    }
    ExtractedJson {
        obj: None,
        truncated,
        empty_object,
    }
}

// --- Turning values into text ----------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldKind {
    Line,
    List,
    Lines,
    Text,
}

fn field_kind(key: &str) -> FieldKind {
    match key {
        "summary" => FieldKind::Text,
        "skills" | "certifications" => FieldKind::List,
        "experience" | "projects" | "education" => FieldKind::Lines,
        _ => FieldKind::Line,
    }
}

const PLACEHOLDER: &str = r"^(?:n\s*\/\s*a|n\.a|na|none|null|nil|undefined|unknown|not\s+(?:provided|available|mentioned|specified|found|applicable|listed|given|stated)|no\s+(?:data|info|information|details?)|tbd|[-–—_.?*]+)$";

/// Whether a value is one of the ways a model says "there is nothing here".
pub fn is_placeholder(s: &str) -> bool {
    let cut = trim(s).trim_end_matches(|c| c == '.' || is_space(c));
    Regex::new(PLACEHOLDER, true)
        .expect("the placeholder pattern")
        .is_match(cut)
}

/// The first member whose key is one of `names` and whose value is neither
/// null nor empty.
fn lookup<'a>(o: &'a [(String, Loose)], names: &[&str]) -> Option<&'a Loose> {
    let wanted: Vec<String> = names.iter().map(|name| norm_key(name)).collect();
    o.iter()
        .find(|(key, value)| {
            wanted.contains(&norm_key(key))
                && !matches!(value, Loose::Null)
                && *value != Loose::Str(String::new())
        })
        .map(|(_, value)| value)
}

fn scalar(v: &Loose) -> String {
    match v {
        Loose::Null | Loose::Bool(_) => String::new(),
        Loose::Str(s) => trim(s).to_string(),
        Loose::Number(n) => js_number(*n),
        Loose::Array(items) => items
            .iter()
            .map(scalar)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("; "),
        Loose::Object(members) => members
            .iter()
            .map(|(_, value)| scalar(value))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
    }
}

fn pick_text(o: &[(String, Loose)], names: &[&str]) -> String {
    lookup(o, names).map(scalar).unwrap_or_default()
}

fn dates_of(o: &[(String, Loose)]) -> String {
    let whole = pick_text(
        o,
        &[
            "dates", "duration", "period", "years", "date", "tenure", "timeline",
        ],
    );
    if !whole.is_empty() {
        return whole;
    }
    let from = pick_text(o, &["start", "startdate", "from", "startyear", "begin"]);
    let to = pick_text(o, &["end", "enddate", "to", "endyear", "until", "present"]);
    if !from.is_empty() && !to.is_empty() {
        return format!("{from} - {to}");
    }
    if from.is_empty() {
        to
    } else {
        from
    }
}

/// A part that is only added when it is there, with what goes before it.
fn part(out: &mut String, text: &str, before: &str) {
    if !text.is_empty() {
        out.push_str(before);
        out.push_str(text);
    }
}

fn object_to_text(o: &[(String, Loose)], key: &str, depth: usize) -> String {
    let mut out = String::new();
    match key {
        "experience" => {
            let role = pick_text(o, &["role", "title", "position", "jobtitle", "designation"]);
            let company = pick_text(
                o,
                &[
                    "company",
                    "employer",
                    "organization",
                    "organisation",
                    "org",
                    "companyname",
                ],
            );
            if !role.is_empty() || !company.is_empty() {
                let dates = dates_of(o);
                let detail = pick_text(
                    o,
                    &[
                        "achievements",
                        "highlights",
                        "bullets",
                        "responsibilities",
                        "description",
                        "details",
                        "summary",
                        "points",
                    ],
                );
                out.push_str(&role);
                if !company.is_empty() {
                    if !role.is_empty() {
                        out.push_str(" @ ");
                    }
                    out.push_str(&company);
                }
                if !dates.is_empty() {
                    out.push_str(&format!(" ({dates})"));
                }
                part(&mut out, &detail, " — ");
                return out;
            }
        }
        "projects" => {
            let name = pick_text(o, &["name", "title", "project", "projectname"]);
            if !name.is_empty() {
                let tech = pick_text(
                    o,
                    &[
                        "tech",
                        "technologies",
                        "stack",
                        "techstack",
                        "tools",
                        "technologiesused",
                        "builtwith",
                    ],
                );
                let desc = pick_text(
                    o,
                    &[
                        "description",
                        "impact",
                        "details",
                        "highlights",
                        "summary",
                        "outcome",
                        "achievements",
                    ],
                );
                out.push_str(&name);
                part(&mut out, &tech, " — ");
                part(&mut out, &desc, " — ");
                return out;
            }
        }
        "education" => {
            let degree = pick_text(
                o,
                &["degree", "qualification", "course", "program", "studytype"],
            );
            let school = pick_text(
                o,
                &[
                    "institution",
                    "school",
                    "university",
                    "college",
                    "institute",
                ],
            );
            if !degree.is_empty() || !school.is_empty() {
                let field = pick_text(
                    o,
                    &["field", "major", "fieldofstudy", "specialization", "branch"],
                );
                let year = pick_text(
                    o,
                    &[
                        "year",
                        "graduationyear",
                        "dates",
                        "enddate",
                        "passingyear",
                        "duration",
                    ],
                );
                let grade = pick_text(o, &["grade", "gpa", "cgpa", "score", "percentage"]);
                let tail = [year, grade]
                    .iter()
                    .filter(|s| !s.is_empty())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ");
                out.push_str(&degree);
                part(&mut out, &field, ", ");
                if !school.is_empty() {
                    if !degree.is_empty() {
                        out.push_str(" — ");
                    }
                    out.push_str(&school);
                }
                if !tail.is_empty() {
                    out.push_str(&format!(" ({tail})"));
                }
                return out;
            }
        }
        "certifications" => {
            let name = pick_text(o, &["name", "title", "certification", "certificate"]);
            if !name.is_empty() {
                let issuer = pick_text(o, &["issuer", "organization", "authority", "provider"]);
                let issued = pick_text(o, &["year", "date", "issued"]);
                let meta = [issuer, issued]
                    .iter()
                    .filter(|s| !s.is_empty())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ");
                out.push_str(&name);
                if !meta.is_empty() {
                    out.push_str(&format!(" ({meta})"));
                }
                return out;
            }
        }
        _ => {}
    }
    // An unknown shape (skills grouped by category): flatten the values.
    let separator = if field_kind(key) == FieldKind::List {
        ", "
    } else {
        " — "
    };
    o.iter()
        .map(|(_, value)| trim(&to_text(value, key, depth + 1)).to_string())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(separator)
}

fn to_text(v: &Loose, key: &str, depth: usize) -> String {
    if depth > 6 {
        return String::new();
    }
    match v {
        Loose::Null | Loose::Bool(_) => String::new(),
        Loose::Str(s) => s.clone(),
        Loose::Number(n) => js_number(*n),
        Loose::Array(items) => {
            let separator = match field_kind(key) {
                FieldKind::List => ", ",
                FieldKind::Text => " ",
                _ => "\n",
            };
            items
                .iter()
                .map(|item| trim(&to_text(item, key, depth + 1)).to_string())
                .filter(|s| !s.is_empty() && !is_placeholder(s))
                .collect::<Vec<_>>()
                .join(separator)
        }
        Loose::Object(members) => object_to_text(members, key, depth),
    }
}

// --- Per-field clean-up ----------------------------------------------------

const BULLET: &str = r"^\s*(?:[-*•·●▪◦►▶➢✓✔→–—]+|\d{1,2}[.)])\s+";
const EMAIL: &str = r"[A-Za-z0-9._%+'-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}";
const PHONE: &str = r"\+?\(?\d[\d\s().-]{5,}\d";
const MARKDOWN_LINK: &str = r"\]\(\s*((?:https?:\/\/)?[^)\s]+)\s*\)";
const PROFILE_LABEL: &str = r"^(?:linkedin|github)(?:\s+profile)?\s*[:\-–]\s*";
const SCHEME: &str = r"^[a-z][a-z0-9+.-]*:\/\/";
const WWW: &str = r"^www\.";
const HANDLE: &str = r"^[A-Za-z0-9][A-Za-z0-9._-]{0,99}$";
const LINKEDIN_PATH: &str = r"^(?:in|pub|company)\/";
const LINKEDIN_HOST: &str = r"(^|\.)linkedin\.com$";
const HOST: &str = r"^[a-z0-9-]+(?:\.[a-z0-9-]+)+$";
const NAME_SEPARATOR: &str = r"\s+[|•·]\s+|\s{2,}";
const LIST_SEPARATOR: &str = r"\s*[,;|•·●▪◦]\s*";
const PIPE_SEPARATOR: &str = r"\s+\|\s+";
const ENTRY_MARK: &str = r"[@(]|\s[-–—]\s";
const OPAQUE: &str = r"[A-Za-z0-9_\-.]{24,}";

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn unit_slice(units: &[u16], start: usize, end: usize) -> &[u16] {
    let end = end.min(units.len());
    let start = start.min(end);
    &units[start..end]
}

/// The last place in `units` where `needle` starts.
fn rfind_units(units: &[u16], needle: &[u16]) -> Option<usize> {
    if needle.is_empty() || needle.len() > units.len() {
        return None;
    }
    units
        .windows(needle.len())
        .rposition(|window| window == needle)
}

fn cut_at_word(s: &str, limit: usize) -> String {
    let all = units(s);
    if all.len() <= limit {
        return s.to_string();
    }
    let slice = unit_slice(&all, 0, limit.saturating_sub(1));
    let space = rfind_units(slice, &[SPACE]);
    let cut = match space {
        Some(space) if space as f64 > limit as f64 * 0.6 => &slice[..space],
        _ => slice,
    };
    let cut = trim_end_units(cut, |unit| {
        is_space_unit(unit) || matches!(unit, COMMA | 0x3b | COLON | 0x2d | 0x2013 | 0x2014 | 0x28)
    });
    let mut out = String::from_utf16_lossy(cut);
    out.push('\u{2026}');
    out
}

fn trim_end_units(units: &[u16], member: impl Fn(u16) -> bool) -> &[u16] {
    let end = units
        .iter()
        .rposition(|unit| !member(*unit))
        .map_or(0, |at| at + 1);
    &units[..end]
}

/// Cuts a field to its limit, at a line, an item or a word where it can.
pub fn clamp_field(key: &str, s: &str) -> String {
    let limit = profile_limit(key);
    let all = units(s);
    if all.len() <= limit {
        return s.to_string();
    }
    match field_kind(key) {
        FieldKind::Lines => {
            let mut kept: Vec<&[u16]> = Vec::new();
            let mut len = 0usize;
            let mut first: Option<&[u16]> = None;
            for line in all.split(|unit| *unit == b'\n' as u16) {
                if first.is_none() {
                    first = Some(line);
                }
                let add = usize::from(!kept.is_empty()) + line.len();
                if len + add > limit {
                    break;
                }
                kept.push(line);
                len += add;
            }
            if !kept.is_empty() {
                let mut out = String::new();
                for (index, line) in kept.iter().enumerate() {
                    if index > 0 {
                        out.push('\n');
                    }
                    out.push_str(&String::from_utf16_lossy(line));
                }
                return out;
            }
            cut_at_word(&String::from_utf16_lossy(first.unwrap_or(&[])), limit)
        }
        FieldKind::List => {
            let head = unit_slice(&all, 0, limit);
            let comma = rfind_units(head, &[COMMA, SPACE]);
            let text = match comma {
                Some(comma) if comma as f64 > limit as f64 * 0.5 => {
                    String::from_utf16_lossy(&head[..comma])
                }
                // The head is exactly as long as the limit, so cutting it
                // at a word leaves it as it is.
                _ => cut_at_word(&String::from_utf16_lossy(head), limit),
            };
            text.trim_end_matches(|c| c == ',' || is_space(c))
                .to_string()
        }
        FieldKind::Text => {
            let head = unit_slice(&all, 0, limit);
            let sentence = [". ", "! ", "? "]
                .iter()
                .filter_map(|end| rfind_units(head, &units_of(end)))
                .max();
            if let Some(end) = sentence {
                if end as f64 > limit as f64 * 0.55 {
                    return String::from_utf16_lossy(&head[..end + 1]);
                }
            }
            cut_at_word(s, limit)
        }
        FieldKind::Line => cut_at_word(s, limit),
    }
}

/// Which profile URL a value is meant to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UrlKind {
    LinkedIn,
    GitHub,
}

impl UrlKind {
    pub fn as_str(self) -> &'static str {
        match self {
            UrlKind::LinkedIn => "linkedin",
            UrlKind::GitHub => "github",
        }
    }

    pub fn from_name(name: &str) -> Option<UrlKind> {
        match name {
            "linkedin" => Some(UrlKind::LinkedIn),
            "github" => Some(UrlKind::GitHub),
            _ => None,
        }
    }
}

/// The text from the character `from` on.
fn tail(s: &str, from: usize) -> &str {
    s.char_indices()
        .nth(from)
        .map_or("", |(byte, _)| &s[byte..])
}

/// Takes a prefix off `s` when the pattern matches at its start.
fn strip_start(s: &str, pattern: &str, ignore_case: bool) -> String {
    let regex = Regex::new(pattern, ignore_case).expect("a pattern that compiles");
    match regex.find_all(s).first() {
        Some(&(0, end)) => tail(s, end).to_string(),
        _ => s.to_string(),
    }
}

/// linkedin / github -> "linkedin.com/in/handle" / "github.com/handle":
/// no scheme, no www, no query, no trailing slash.
pub fn normalize_profile_url(raw: &str, kind: UrlKind) -> String {
    let mut s = trim(raw).to_string();

    // [text](url)
    let link = Regex::new(MARKDOWN_LINK, false).expect("the markdown link pattern");
    if let Some(groups) = link.captures(&s) {
        if let Some(Some(span)) = groups.get(1) {
            s = regex::slice(&s, *span).to_string();
        }
    }

    // <url> (url) "url" url. url,
    s = s
        .trim_start_matches(['<', '(', '[', '"', '\''])
        .trim_end_matches(['>', ')', ']', '"', '\'', '.', ',', ';'])
        .to_string();
    s = trim(&s).to_string();

    // "LinkedIn: linkedin.com/in/x"
    s = strip_start(&s, PROFILE_LABEL, true);
    s = strip_start(&s, SCHEME, true);
    s = strip_start(&s, WWW, true);

    let before_query = s.split(['?', '#']).next().unwrap_or("");
    let multi_token = trim(before_query).chars().any(is_space);
    let cut = s
        .find(|c: char| matches!(c, '?' | '#') || is_space(c))
        .unwrap_or(s.len());
    s = s[..cut].trim_end_matches('/').to_string();

    if s.is_empty() || is_placeholder(&s) {
        return String::new();
    }

    let handle_only = !s.contains('/') && !s.contains('.');
    if handle_only {
        // A bare handle must be ONE token that looks like a handle; free
        // text ("not a url!!") is not one.
        let handle = s.strip_prefix('@').unwrap_or(&s);
        let looks_like = Regex::new(HANDLE, false)
            .expect("the handle pattern")
            .is_match(handle);
        if multi_token || !looks_like {
            return String::new();
        }
        s = match kind {
            UrlKind::LinkedIn => format!("linkedin.com/in/{handle}"),
            UrlKind::GitHub => format!("github.com/{handle}"),
        };
    } else if kind == UrlKind::LinkedIn
        && Regex::new(LINKEDIN_PATH, true)
            .expect("the LinkedIn path pattern")
            .is_match(&s)
    {
        s = format!("linkedin.com/{s}");
    } else if kind == UrlKind::GitHub && s.starts_with('@') {
        s = format!("github.com/{}", &s[1..]);
    }

    let (mut host, path) = match s.find('/') {
        Some(slash) => (s[..slash].to_lowercase(), s[slash..].to_string()),
        None => (s.to_lowercase(), String::new()),
    };
    // in.linkedin.com, uk.linkedin.com ...
    if kind == UrlKind::LinkedIn
        && Regex::new(LINKEDIN_HOST, false)
            .expect("the LinkedIn host pattern")
            .is_match(&host)
    {
        host = "linkedin.com".to_string();
    }
    if !Regex::new(HOST, false)
        .expect("the host pattern")
        .is_match(&host)
    {
        return String::new();
    }
    // No profile handle.
    if path.is_empty() && (host == "linkedin.com" || host == "github.com") {
        return String::new();
    }
    host + &path
}

/// Every run of blanks becomes one space.
fn collapse_blanks(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_blank = false;
    for c in text.chars() {
        if matches!(c, ' ' | '\t' | '\u{c}' | '\u{b}' | '\u{a0}') {
            in_blank = true;
        } else {
            if in_blank {
                out.push(' ');
                in_blank = false;
            }
            out.push(c);
        }
    }
    if in_blank {
        out.push(' ');
    }
    out
}

fn strip_bullet(line: &str) -> &str {
    let regex = Regex::new(BULLET, false).expect("the bullet pattern");
    match regex.find_all(line).first() {
        Some(&(0, end)) => tail(line, end),
        _ => line,
    }
}

fn finalize_field(key: &str, text: &str) -> String {
    let kind = field_kind(key);
    let mut flat = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                flat.push('\n');
            }
            '\u{200b}'..='\u{200d}' | '\u{feff}' | '\u{ad}' => {}
            other => flat.push(other),
        }
    }
    let flat = collapse_blanks(&flat);

    let mut lines: Vec<String> = flat
        .split('\n')
        .map(|line| {
            let line = if matches!(kind, FieldKind::Lines | FieldKind::List) {
                strip_bullet(line)
            } else {
                line
            };
            trim(line).to_string()
        })
        .filter(|line| !line.is_empty() && !is_placeholder(line))
        .collect();
    if lines.is_empty() {
        return String::new();
    }

    let out = match key {
        "email" => {
            let joined = lines.join(" ");
            Regex::new(EMAIL, false)
                .expect("the email pattern")
                .find(&joined)
                .map_or(String::new(), |span| {
                    regex::slice(&joined, span).to_string()
                })
        }
        "phone" => {
            let joined = lines.join(" ");
            let found = Regex::new(PHONE, false)
                .expect("the phone pattern")
                .find(&joined)
                .map(|span| regex::slice(&joined, span).to_string());
            match found {
                Some(matched) => {
                    let digits = matched.chars().filter(char::is_ascii_digit).count();
                    if (7..=15).contains(&digits) {
                        trim(&collapse_whitespace(&matched)).to_string()
                    } else {
                        String::new()
                    }
                }
                None => String::new(),
            }
        }
        "linkedin" | "github" => {
            let kind = if key == "linkedin" {
                UrlKind::LinkedIn
            } else {
                UrlKind::GitHub
            };
            normalize_profile_url(&lines[0], kind)
        }
        "fullName" => {
            let separator = Regex::new(NAME_SEPARATOR, false).expect("the name separator");
            let first = match separator.find_all(&lines[0]).first() {
                Some(&(start, _)) => regex::slice(&lines[0], (0, start)),
                None => &lines[0][..],
            };
            trim(&collapse_whitespace(first)).to_string()
        }
        "location" => trim(&collapse_whitespace(&lines.join(", "))).to_string(),
        "summary" => trim(&collapse_whitespace(&lines.join(" "))).to_string(),
        _ => {
            if kind == FieldKind::List {
                let joined = lines.join(", ");
                let separator = Regex::new(LIST_SEPARATOR, false).expect("the list separator");
                let mut seen: Vec<String> = Vec::new();
                let mut items: Vec<String> = Vec::new();
                for piece in separator.split(&joined) {
                    let item = trim(piece);
                    if item.is_empty() || is_placeholder(item) {
                        continue;
                    }
                    let lower = item.to_lowercase();
                    if seen.contains(&lower) {
                        continue;
                    }
                    seen.push(lower);
                    items.push(item.to_string());
                }
                items.join(", ")
            } else {
                lines = lines.iter().map(|line| collapse_whitespace(line)).collect();
                // Some models glue the entries into ONE line separated by
                // " | ". Split only when every piece looks like a complete
                // entry (long enough and carrying "@", "(" or a " - "
                // separator), so a genuine "Role | Company" line stays.
                if lines.len() == 1 && lines[0].contains(" | ") {
                    let separator = Regex::new(PIPE_SEPARATOR, false).expect("the pipe separator");
                    let mark = Regex::new(ENTRY_MARK, false).expect("the entry mark");
                    let pieces: Vec<&str> = separator
                        .split(&lines[0])
                        .into_iter()
                        .map(trim)
                        .filter(|piece| !piece.is_empty())
                        .collect();
                    if pieces.len() >= 2
                        && pieces
                            .iter()
                            .all(|piece| utf16_len(piece) >= 20 && mark.is_match(piece))
                    {
                        lines = pieces.iter().map(|piece| piece.to_string()).collect();
                    }
                }
                lines.join("\n")
            }
        }
    };
    clamp_field(key, &out)
}

// --- The profile -----------------------------------------------------------

/// Any object -> a profile with all 12 fields as clean, clamped strings.
pub fn normalize_profile(input: &[(String, Loose)]) -> CandidateProfile {
    let mut result = CandidateProfile::default();
    let mapped = map_keys(&unwrap_object(input.to_vec()));
    for key in PROFILE_KEYS {
        let text = mapped
            .iter()
            .find(|(name, _)| name == key)
            .map_or(String::new(), |(_, value)| to_text(value, key, 0));
        result.set_field(key, &finalize_field(key, &text));
    }
    result
}

/// How many fields hold something.
pub fn count_filled(profile: &CandidateProfile) -> usize {
    PROFILE_KEYS
        .iter()
        .filter(|key| !trim(profile.field(key)).is_empty())
        .count()
}

const NO_DETAILS: &str = "We couldn't find any resume details in that file. Check that it is a resume, or fill the fields in by hand.";

/// The model's answer -> a profile.
pub fn parse_resume_response(raw: &str) -> Result<CandidateProfile, ResumeError> {
    let found = extract_json_object(raw);
    let Some(obj) = found.obj else {
        if found.truncated {
            return Err(ResumeError::new(
                ErrorCode::Truncated,
                "The AI's answer was cut off before it finished. Please try again.",
                true,
            ));
        }
        if found.empty_object {
            return Err(ResumeError::new(ErrorCode::NoDetails, NO_DETAILS, false));
        }
        return Err(ResumeError::new(
            ErrorCode::BadJson,
            "The AI answered in an unexpected format. Please try again.",
            true,
        ));
    };
    let profile = normalize_profile(&obj);
    if count_filled(&profile) == 0 {
        return Err(ResumeError::new(ErrorCode::NoDetails, NO_DETAILS, false));
    }
    Ok(profile)
}

/// What an imported profile does to the form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeResult {
    pub next: CandidateProfile,
    /// The keys whose value actually changed, for the highlight.
    pub changed: Vec<&'static str>,
    /// The keys that now hold resume-derived values, so that a later
    /// "Replace" or "Remove" knows what is the resume's.
    pub filled: Vec<&'static str>,
}

/// Applies an imported profile on top of the current form values.
///
/// A field the resume provides overwrites the current value. A field the
/// resume does NOT provide keeps the user's own value, unless it was filled
/// by the PREVIOUS import and not edited since, which is then cleared.
pub fn merge_imported_profile(
    current: &CandidateProfile,
    imported: &CandidateProfile,
    previously_auto_filled: &[&str],
) -> MergeResult {
    let mut next = current.clone();
    let mut changed: Vec<&'static str> = Vec::new();
    let mut filled: Vec<&'static str> = Vec::new();
    for key in PROFILE_KEYS {
        let value = trim(imported.field(key));
        if !value.is_empty() {
            if next.field(key) != value {
                changed.push(key);
            }
            next.set_field(key, value);
            filled.push(key);
        } else if previously_auto_filled.contains(&key) && !next.field(key).is_empty() {
            next.set_field(key, "");
            changed.push(key);
        }
    }
    MergeResult {
        next,
        changed,
        filled,
    }
}

/// Clears exactly the fields a resume filled, and the user has not edited
/// since.
pub fn remove_auto_filled(current: &CandidateProfile, auto_filled: &[&str]) -> CandidateProfile {
    let mut next = current.clone();
    for key in auto_filled {
        next.set_field(key, "");
    }
    next
}

/// Strips anything token-like (long opaque strings) before provider text is
/// shown to the user, and cuts what is left at `max`.
pub fn redact_for_display(text: &str, max: usize) -> String {
    let opaque = Regex::new(OPAQUE, false).expect("the opaque pattern");
    let cleaned = trim(&collapse_whitespace(&opaque.replace_all(text, "\u{2026}"))).to_string();
    if utf16_len(&cleaned) > max {
        let end = max.saturating_sub(1);
        let end = if max == 0 {
            utf16_len(&cleaned).saturating_sub(1)
        } else {
            end
        };
        format!("{}\u{2026}", utf16_slice(&cleaned, 0, end))
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resume::ErrorCode;

    fn object(text: &str) -> Vec<(String, Loose)> {
        extract_json_object(text)
            .obj
            .unwrap_or_else(|| panic!("no object in {text:?}"))
    }

    fn profile(text: &str) -> CandidateProfile {
        parse_resume_response(text).unwrap_or_else(|err| panic!("{text:?}: {err}"))
    }

    #[test]
    fn an_answer_in_any_shape_is_read() {
        // Fences and prose around it, a trailing comma, single quotes.
        assert_eq!(
            profile("Here you go:\n```json\n{'fullName':'Ada Lovelace',}\n```").full_name,
            "Ada Lovelace"
        );
        // A quote inside the text does not end the string.
        assert_eq!(
            profile(r#"{"summary":"He said "hi" and left"}"#).summary,
            r#"He said "hi" and left"#
        );
        // What a reasoning model thought is not its answer.
        assert_eq!(
            profile(r#"<think>{"fullName":"Wrong"}</think>{"fullName":"Ada"}"#).full_name,
            "Ada"
        );
        // An answer that stops in the middle is known to be cut off.
        let error = parse_resume_response(r#"{"fullName":"Ada","email":"#).unwrap_err();
        assert_eq!(error.code, ErrorCode::Truncated);
        assert!(error.retryable);
        // One that holds nothing is not worth asking again.
        let error = parse_resume_response("{}").unwrap_err();
        assert_eq!(error.code, ErrorCode::NoDetails);
        assert!(!error.retryable);
        // Anything else is a bad answer.
        let error = parse_resume_response("I am sorry.").unwrap_err();
        assert_eq!(error.code, ErrorCode::BadJson);
        assert!(error.retryable);
    }

    #[test]
    fn keys_are_mapped_and_the_rest_is_left_alone() {
        // The 12 keys win; a close variant fills what they leave empty.
        let p = profile(
            r#"{"fullName":"Second","name":"First","email":null,"mail":"a@b.co","favoriteColor":"blue"}"#,
        );
        assert_eq!(p.full_name, "Second");
        assert_eq!(p.email, "a@b.co");
        assert_eq!(
            profile(r#"{"name":"Ada","Name":"Grace","NAME":"Hopper"}"#).full_name,
            "Ada"
        );
        // An object under a wrapper key is the profile.
        assert_eq!(
            profile(r#"{"profile":{"fullName":"Ada","email":"a@b.co","skills":"Rust"}}"#).full_name,
            "Ada"
        );
        // An answer with nothing in it.
        let error = parse_resume_response(r#"{"fullName":"","email":""}"#).unwrap_err();
        assert_eq!(error.code, ErrorCode::NoDetails);
    }

    #[test]
    fn whole_number_keys_come_first() {
        let members = object(r#"{"b":"bee","1":"one","0":"zero","a":"ay","fullName":"Ada"}"#);
        let keys: Vec<&str> = members.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(keys, ["0", "1", "b", "a", "fullName"]);
        // A key written twice keeps its place and takes the later value.
        let members = object(r#"{"a":1,"b":2,"a":3,"fullName":"Ada"}"#);
        assert_eq!(members.len(), 3);
        assert_eq!(members[0].0, "a");
        assert_eq!(members[0].1, Loose::Number(3.0));
    }

    #[test]
    fn values_of_any_shape_become_text() {
        let p = profile(
            r#"{"experience":[{"role":"Engineer","company":"Acme","start":"2019","end":"2024","achievements":["Built X","Cut Y by 30%"]}],"skills":["Rust","Go"],"education":{"degree":"BSc","field":"Maths","institution":"X","year":2017}}"#,
        );
        assert_eq!(
            p.experience,
            "Engineer @ Acme (2019 - 2024) — Built X; Cut Y by 30%"
        );
        assert_eq!(p.skills, "Rust, Go");
        assert_eq!(p.education, "BSc, Maths — X (2017)");
        // A number is written the way JavaScript writes it.
        let p = profile(r#"{"fullName":1e21,"location":1e-7,"summary":2020}"#);
        assert_eq!(p.full_name, "1e+21");
        assert_eq!(p.location, "1e-7");
        assert_eq!(p.summary, "2020");
    }

    #[test]
    fn urls_are_normalised() {
        let url = normalize_profile_url;
        assert_eq!(
            url("https://www.linkedin.com/in/ada/?trk=x", UrlKind::LinkedIn),
            "linkedin.com/in/ada"
        );
        assert_eq!(url("in/ada", UrlKind::LinkedIn), "linkedin.com/in/ada");
        assert_eq!(
            url("uk.linkedin.com/in/ada", UrlKind::LinkedIn),
            "linkedin.com/in/ada"
        );
        assert_eq!(url("@ada", UrlKind::GitHub), "github.com/ada");
        assert_eq!(
            url("[Ada](https://github.com/ada)", UrlKind::GitHub),
            "github.com/ada"
        );
        // Free text is not a handle, and a bare domain has no profile.
        assert_eq!(url("not a url!!", UrlKind::GitHub), "");
        assert_eq!(url("linkedin.com", UrlKind::LinkedIn), "");
        assert_eq!(url("N/A", UrlKind::GitHub), "");
    }

    #[test]
    fn fields_are_cleaned_and_clamped() {
        // Bullets go, and so does a line that says nothing.
        assert_eq!(
            finalize_field(
                "experience",
                "  - Engineer at Acme\n* Engineer at Beta\nN/A\n"
            ),
            "Engineer at Acme\nEngineer at Beta"
        );
        // A list is one comma-separated line, without repeats.
        assert_eq!(finalize_field("skills", "Rust; Go•Rust\nN/A"), "Rust, Go");
        assert_eq!(
            finalize_field("email", "Contact: ada@example.com"),
            "ada@example.com"
        );
        assert_eq!(finalize_field("phone", "12345"), "");
        assert_eq!(
            finalize_field("phone", "Tel: +44 (20) 7946-0000 ext 5"),
            "+44 (20) 7946-0000"
        );
        // A field is cut at a word, with the limit counted in UTF-16 units.
        assert_eq!(
            clamp_field("fullName", &"a".repeat(81)),
            format!("{}…", "a".repeat(79))
        );
        assert_eq!(
            clamp_field(
                "education",
                &format!("{}\n{}", "a".repeat(349), "b".repeat(10))
            ),
            "a".repeat(349)
        );
    }

    #[test]
    fn an_import_fills_the_form_and_can_be_taken_back() {
        let mut imported = CandidateProfile::default();
        imported.set_field("fullName", "Ada Lovelace");
        imported.set_field("skills", "Rust");
        let merged = merge_imported_profile(&CandidateProfile::default(), &imported, &[]);
        assert_eq!(merged.changed, ["fullName", "skills"]);
        assert_eq!(merged.filled, ["fullName", "skills"]);
        assert_eq!(merged.next.full_name, "Ada Lovelace");

        // A second resume without those fields clears what the first one
        // filled, and nothing else.
        let mut typed = merged.next.clone();
        typed.set_field("location", "London");
        let merged = merge_imported_profile(
            &typed,
            &CandidateProfile::default(),
            &["fullName", "skills"],
        );
        assert_eq!(merged.changed, ["fullName", "skills"]);
        assert_eq!(merged.next.full_name, "");
        assert_eq!(merged.next.location, "London");
        assert!(merged.filled.is_empty());

        let removed = remove_auto_filled(&typed, &["skills"]);
        assert_eq!(removed.skills, "");
        assert_eq!(removed.full_name, "Ada Lovelace");
    }

    #[test]
    fn token_like_text_is_not_shown() {
        assert_eq!(
            redact_for_display("token sk-abcdefghijklmnopqrstuvwxyz012345 here", 160),
            "token … here"
        );
        // A long run of letters is a token, however it is cut.
        assert_eq!(redact_for_display(&"x".repeat(200), 10), "…");
        assert_eq!(
            redact_for_display("a b c d e f g h i j k l m n o p", 10),
            "a b c d e…"
        );
        assert_eq!(redact_for_display("a\nb", 160), "a b");
    }
}

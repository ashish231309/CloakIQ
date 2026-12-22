//! A small backtracking regular-expression matcher.
//!
//! The core has no third-party dependencies, and the interview prompts need
//! the patterns that decide whether a question is about the candidate (ported
//! from `src/lib/prompts.ts`). This is the part of the JavaScript syntax those
//! patterns use, with the same meaning:
//!
//! - literals, `.`, `^`, `$` and `\b`
//! - classes such as `[a-z]`, `[^.?!]` and `[\w']`, and the escapes `\w`, `\d`, `\s`
//!   with their negations `\W`, `\D`, `\S`
//! - groups `( ... )` and `(?: ... )`, and alternation with `|`
//! - `*`, `+`, `?`, `{n}`, `{n,}` and `{n,m}`, each with an optional `?` to
//!   make it lazy
//! - the `i` flag
//!
//! `\w`, `\d` and `\b` are ASCII, as they are in JavaScript without the `u`
//! flag, and so is case folding. A match is looked for at every position, so
//! [`Regex::is_match`] answers what `RegExp.prototype.test` answers. Nothing
//! is captured, unless asked for with [`Regex::captures`]. [`Regex::find_all`],
//! [`Regex::replace_all`] and [`Regex::split`] do what the global flag does.

use std::fmt;

/// A pattern that could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxError {
    pub message: String,
    /// The position in the pattern, in characters.
    pub offset: usize,
}

impl fmt::Display for SyntaxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at character {}", self.message, self.offset)
    }
}

impl std::error::Error for SyntaxError {}

/// Where each capture group of a match starts and ends, in characters.
/// Group 0 is the whole match.
pub type Captures = [Option<(usize, usize)>];

/// A compiled pattern.
#[derive(Debug, Clone, PartialEq)]
pub struct Regex {
    node: Node,
    ignore_case: bool,
    /// How many capture groups the pattern has.
    groups: usize,
}

#[derive(Debug, Clone, PartialEq)]
enum Node {
    Empty,
    Char(char),
    Any,
    Class(Class),
    Concat(Vec<Node>),
    Alt(Vec<Node>),
    Repeat {
        node: Box<Node>,
        min: u32,
        max: Option<u32>,
        greedy: bool,
    },
    WordBoundary,
    Start,
    End,
    /// A capture group; `index` counts from 1, as JavaScript counts them.
    Group {
        index: usize,
        node: Box<Node>,
    },
}

#[derive(Debug, Clone, PartialEq)]
struct Class {
    negated: bool,
    items: Vec<ClassItem>,
}

#[derive(Debug, Clone, PartialEq)]
enum ClassItem {
    Char(char),
    Range(char, char),
    Word,
    Digit,
    Space,
    NotWord,
    NotDigit,
    NotSpace,
}

impl Regex {
    /// Compiles `pattern`. With `ignore_case` the pattern matches the way the
    /// JavaScript `i` flag does.
    pub fn new(pattern: &str, ignore_case: bool) -> Result<Regex, SyntaxError> {
        let mut parser = Parser {
            chars: pattern.chars().collect(),
            pos: 0,
            groups: 0,
        };
        let node = parser.alternation()?;
        if parser.pos != parser.chars.len() {
            return Err(parser.error("a ) without a ("));
        }
        Ok(Regex {
            node,
            ignore_case,
            groups: parser.groups,
        })
    }

    /// Whether the pattern matches anywhere in `text`.
    pub fn is_match(&self, text: &str) -> bool {
        let chars: Vec<char> = text.chars().collect();
        let mut groups: Vec<Option<(usize, usize)>> = vec![None; self.groups + 1];
        (0..=chars.len()).any(|start| {
            self.node
                .matches(&chars, start, self.ignore_case, &mut groups, &mut |_, _| {
                    true
                })
        })
    }

    /// Where the leftmost match of the pattern in `text` starts and ends,
    /// in characters. It is the match JavaScript's `exec` returns: the
    /// leftmost one, and of those the one a greedy pattern reaches first.
    pub fn find(&self, text: &str) -> Option<(usize, usize)> {
        self.captures(text)
            .and_then(|groups| groups.first().copied().flatten())
    }

    /// The leftmost match with its capture groups: where each group starts
    /// and ends in characters, group 0 being the whole match. A group that
    /// took no part in the match is `None`.
    pub fn captures(&self, text: &str) -> Option<Vec<Option<(usize, usize)>>> {
        self.captures_from(&text.chars().collect::<Vec<char>>(), 0)
    }

    /// Every match of the pattern in `text`, from left to right and not
    /// overlapping: where each starts and ends, in characters, as
    /// [`Regex::find`] gives them.
    pub fn find_all(&self, text: &str) -> Vec<(usize, usize)> {
        self.matches(text, false)
    }

    /// [`Regex::find_all`] in bytes, for the callers that cut `text` up.
    fn matches(&self, text: &str, in_bytes: bool) -> Vec<(usize, usize)> {
        let chars: Vec<char> = text.chars().collect();
        let mut bytes: Vec<usize> = text.char_indices().map(|(byte, _)| byte).collect();
        bytes.push(text.len());
        let mut found = Vec::new();
        let mut from = 0;
        while let Some(groups) = self.captures_from(&chars, from) {
            let Some((start, end)) = groups[0] else {
                break;
            };
            found.push(if in_bytes {
                (bytes[start], bytes[end])
            } else {
                (start, end)
            });
            // A pattern that matches nothing would match in the same place
            // for ever; the search goes on at the next character.
            from = if end > start { end } else { start + 1 };
            if from > chars.len() {
                break;
            }
        }
        found
    }

    /// `text` with every match of the pattern replaced by `with`.
    pub fn replace_all(&self, text: &str, with: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        for (start, end) in self.matches(text, true) {
            out.push_str(&text[last..start]);
            out.push_str(with);
            last = end;
        }
        out.push_str(&text[last..]);
        out
    }

    /// The pieces of `text` between the matches of the pattern, as
    /// `String.prototype.split` gives them for a pattern that never matches
    /// the empty text.
    pub fn split<'a>(&self, text: &'a str) -> Vec<&'a str> {
        let mut pieces = Vec::new();
        let mut last = 0;
        for (start, end) in self.matches(text, true) {
            pieces.push(&text[last..start]);
            last = end;
        }
        pieces.push(&text[last..]);
        pieces
    }

    /// The leftmost match that starts at or after `from` characters.
    fn captures_from(&self, chars: &[char], from: usize) -> Option<Vec<Option<(usize, usize)>>> {
        for start in from..=chars.len() {
            let mut groups: Vec<Option<(usize, usize)>> = vec![None; self.groups + 1];
            let matched = self.node.matches(
                chars,
                start,
                self.ignore_case,
                &mut groups,
                &mut |end, groups| {
                    groups[0] = Some((start, end));
                    true
                },
            );
            if matched {
                return Some(groups);
            }
        }
        None
    }
}

/// The byte offset of the character `chars` of `text`, or its length when
/// there are fewer.
fn byte_of(text: &str, chars: usize) -> usize {
    text.char_indices()
        .nth(chars)
        .map_or(text.len(), |(byte, _)| byte)
}

/// The text between two character offsets of `text`, as [`Regex::find`]
/// and [`Regex::captures`] give them.
pub fn slice(text: &str, span: (usize, usize)) -> &str {
    let start = byte_of(text, span.0);
    let end = if span.1 <= span.0 {
        start
    } else {
        byte_of(text, span.1)
    };
    &text[start..end]
}

impl Node {
    /// Whether the node matches at `pos` and the rest of the pattern, given
    /// as the continuation `k`, matches after it. `groups` holds the
    /// captures so far and is handed on with every step of the match.
    fn matches(
        &self,
        text: &[char],
        pos: usize,
        ignore_case: bool,
        groups: &mut Captures,
        k: &mut dyn FnMut(usize, &mut Captures) -> bool,
    ) -> bool {
        match self {
            Node::Empty => k(pos, groups),
            Node::Char(expected) => {
                pos < text.len()
                    && same_char(*expected, text[pos], ignore_case)
                    && k(pos + 1, groups)
            }
            Node::Any => pos < text.len() && text[pos] != '\n' && k(pos + 1, groups),
            Node::Class(class) => {
                pos < text.len() && class.contains(text[pos], ignore_case) && k(pos + 1, groups)
            }
            Node::Concat(items) => concat(items, text, pos, ignore_case, groups, k),
            Node::Alt(options) => options
                .iter()
                .any(|option| option.matches(text, pos, ignore_case, groups, k)),
            Node::Repeat { .. } => repeat(self, 0, text, pos, ignore_case, groups, k),
            Node::WordBoundary => is_word_boundary(text, pos) && k(pos, groups),
            Node::Start => pos == 0 && k(pos, groups),
            Node::End => pos == text.len() && k(pos, groups),
            Node::Group { index, node } => {
                let before = groups[*index];
                let matched = node.matches(text, pos, ignore_case, groups, &mut |end, groups| {
                    let previous = groups[*index];
                    groups[*index] = Some((pos, end));
                    // What follows the group may fail, and then another
                    // way through the group is tried: the capture of the
                    // way that failed is put back.
                    if k(end, groups) {
                        true
                    } else {
                        groups[*index] = previous;
                        false
                    }
                });
                if !matched {
                    groups[*index] = before;
                }
                matched
            }
        }
    }
}

fn concat(
    items: &[Node],
    text: &[char],
    pos: usize,
    ignore_case: bool,
    groups: &mut Captures,
    k: &mut dyn FnMut(usize, &mut Captures) -> bool,
) -> bool {
    match items.split_first() {
        None => k(pos, groups),
        Some((head, rest)) => head.matches(text, pos, ignore_case, groups, &mut |next, groups| {
            concat(rest, text, next, ignore_case, groups, k)
        }),
    }
}

/// A repetition that has already matched `count` times.
fn repeat(
    node: &Node,
    count: u32,
    text: &[char],
    pos: usize,
    ignore_case: bool,
    groups: &mut Captures,
    k: &mut dyn FnMut(usize, &mut Captures) -> bool,
) -> bool {
    let Node::Repeat {
        node: inner,
        min,
        max,
        greedy,
    } = node
    else {
        return k(pos, groups);
    };
    let can_take = max.is_none_or(|max| count < max);
    let take = |groups: &mut Captures, k: &mut dyn FnMut(usize, &mut Captures) -> bool| -> bool {
        can_take
            && inner.matches(text, pos, ignore_case, groups, &mut |next, groups| {
                // An iteration that consumed nothing ends the repetition, as
                // it does in JavaScript, so `(?:a*)*` cannot go round forever.
                next != pos && repeat(node, count + 1, text, next, ignore_case, groups, k)
            })
    };
    // The order of the two tries is what makes a quantifier greedy or lazy.
    match (count < *min, *greedy) {
        (true, _) => take(groups, k),
        (false, true) => take(groups, k) || k(pos, groups),
        (false, false) => k(pos, groups) || take(groups, k),
    }
}

/// The character JavaScript compares under the `i` flag: its upper-case form,
/// except that a non-ASCII character whose upper-case form is ASCII (such as
/// `ſ`, whose upper-case form is `S`) is left alone.
fn canonicalize(c: char) -> char {
    let mut upper = c.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(u), None) if c.is_ascii() || !u.is_ascii() => u,
        _ => c,
    }
}

fn same_char(expected: char, found: char, ignore_case: bool) -> bool {
    if ignore_case {
        canonicalize(expected) == canonicalize(found)
    } else {
        expected == found
    }
}

impl Class {
    fn contains(&self, c: char, ignore_case: bool) -> bool {
        let c = if ignore_case { canonicalize(c) } else { c };
        let hit = self.items.iter().any(|item| match item {
            ClassItem::Char(x) => same_char(*x, c, ignore_case),
            ClassItem::Range(lo, hi) => {
                (*lo..=*hi).contains(&c)
                    || (ignore_case && (*lo..=*hi).any(|x| canonicalize(x) == c))
            }
            ClassItem::Word => c.is_ascii_alphanumeric() || c == '_',
            ClassItem::Digit => c.is_ascii_digit(),
            ClassItem::Space => is_space(c),
            ClassItem::NotWord => !(c.is_ascii_alphanumeric() || c == '_'),
            ClassItem::NotDigit => !c.is_ascii_digit(),
            ClassItem::NotSpace => !is_space(c),
        });
        hit != self.negated
    }
}

/// What `\s` matches in JavaScript.
fn is_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// What `\w` matches in JavaScript without the `u` flag.
fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn is_word_boundary(text: &[char], pos: usize) -> bool {
    let before = pos > 0 && is_word(text[pos - 1]);
    let after = pos < text.len() && is_word(text[pos]);
    before != after
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
    /// How many capture groups have been opened so far.
    groups: usize,
}

/// What an escape sequence in a pattern stands for.
enum Escape {
    Char(char),
    Word,
    Digit,
    Space,
    NotWord,
    NotDigit,
    NotSpace,
    Boundary,
}

impl Parser {
    fn error(&self, message: &str) -> SyntaxError {
        SyntaxError {
            message: message.to_string(),
            offset: self.pos,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek();
        if c.is_some() {
            self.pos += 1;
        }
        c
    }

    fn alternation(&mut self) -> Result<Node, SyntaxError> {
        let mut options = vec![self.sequence()?];
        while self.peek() == Some('|') {
            self.pos += 1;
            options.push(self.sequence()?);
        }
        Ok(if options.len() == 1 {
            options.pop().unwrap_or(Node::Empty)
        } else {
            Node::Alt(options)
        })
    }

    fn sequence(&mut self) -> Result<Node, SyntaxError> {
        let mut items = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            let atom = self.atom()?;
            items.push(self.quantified(atom)?);
        }
        Ok(match items.len() {
            0 => Node::Empty,
            1 => items.pop().unwrap_or(Node::Empty),
            _ => Node::Concat(items),
        })
    }

    fn atom(&mut self) -> Result<Node, SyntaxError> {
        let Some(c) = self.next() else {
            return Err(self.error("the pattern ends here"));
        };
        match c {
            '(' => {
                let index = if self.peek() == Some('?') {
                    if self.chars.get(self.pos + 1) != Some(&':') {
                        return Err(self.error("only (?: ...) groups are supported"));
                    }
                    self.pos += 2;
                    None
                } else {
                    self.groups += 1;
                    Some(self.groups)
                };
                let node = self.alternation()?;
                if self.next() != Some(')') {
                    return Err(self.error("a ( without a )"));
                }
                Ok(match index {
                    Some(index) => Node::Group {
                        index,
                        node: Box::new(node),
                    },
                    None => node,
                })
            }
            '[' => Ok(Node::Class(self.class()?)),
            '.' => Ok(Node::Any),
            '^' => Ok(Node::Start),
            '$' => Ok(Node::End),
            '\\' => match self.escape()? {
                Escape::Char(c) => Ok(Node::Char(c)),
                Escape::Boundary => Ok(Node::WordBoundary),
                Escape::Word => Ok(Node::Class(single(ClassItem::Word))),
                Escape::Digit => Ok(Node::Class(single(ClassItem::Digit))),
                Escape::Space => Ok(Node::Class(single(ClassItem::Space))),
                Escape::NotWord => Ok(Node::Class(single(ClassItem::NotWord))),
                Escape::NotDigit => Ok(Node::Class(single(ClassItem::NotDigit))),
                Escape::NotSpace => Ok(Node::Class(single(ClassItem::NotSpace))),
            },
            '*' | '+' | '?' => Err(self.error("nothing to repeat")),
            c => Ok(Node::Char(c)),
        }
    }

    fn escape(&mut self) -> Result<Escape, SyntaxError> {
        let Some(c) = self.next() else {
            return Err(self.error("a \\ at the end of the pattern"));
        };
        Ok(match c {
            'b' => Escape::Boundary,
            'w' => Escape::Word,
            'd' => Escape::Digit,
            's' => Escape::Space,
            'W' => Escape::NotWord,
            'D' => Escape::NotDigit,
            'S' => Escape::NotSpace,
            'n' => Escape::Char('\n'),
            'r' => Escape::Char('\r'),
            't' => Escape::Char('\t'),
            'f' => Escape::Char('\u{c}'),
            'v' => Escape::Char('\u{b}'),
            '0' => Escape::Char('\0'),
            c => Escape::Char(c),
        })
    }

    /// Reads a class; the `[` has been consumed.
    fn class(&mut self) -> Result<Class, SyntaxError> {
        let negated = self.peek() == Some('^');
        if negated {
            self.pos += 1;
        }
        let mut items: Vec<ClassItem> = Vec::new();
        loop {
            let Some(c) = self.next() else {
                return Err(self.error("a [ without a ]"));
            };
            if c == ']' {
                break;
            }
            let first = self.class_atom(c)?;
            // `a-z` is a range, but a `-` first, last or before the closing
            // bracket is an ordinary character.
            let is_range = self.peek() == Some('-')
                && self
                    .chars
                    .get(self.pos + 1)
                    .is_some_and(|next| *next != ']');
            if is_range {
                if let ClassItem::Char(lo) = first {
                    self.pos += 1;
                    let Some(c) = self.next() else {
                        return Err(self.error("a [ without a ]"));
                    };
                    if let ClassItem::Char(hi) = self.class_atom(c)? {
                        if lo > hi {
                            return Err(self.error("a range that runs backwards"));
                        }
                        items.push(ClassItem::Range(lo, hi));
                        continue;
                    }
                    return Err(self.error("a range needs two characters"));
                }
            }
            items.push(first);
        }
        Ok(Class { negated, items })
    }

    fn class_atom(&mut self, c: char) -> Result<ClassItem, SyntaxError> {
        if c != '\\' {
            return Ok(ClassItem::Char(c));
        }
        Ok(match self.escape()? {
            Escape::Char(c) => ClassItem::Char(c),
            Escape::Word => ClassItem::Word,
            Escape::Digit => ClassItem::Digit,
            Escape::Space => ClassItem::Space,
            Escape::NotWord => ClassItem::NotWord,
            Escape::NotDigit => ClassItem::NotDigit,
            Escape::NotSpace => ClassItem::NotSpace,
            Escape::Boundary => return Err(self.error("\\b is not allowed in a class")),
        })
    }

    /// Applies the quantifier that follows an atom, when there is one.
    fn quantified(&mut self, atom: Node) -> Result<Node, SyntaxError> {
        let (min, max) = match self.peek() {
            Some('*') => {
                self.pos += 1;
                (0, None)
            }
            Some('+') => {
                self.pos += 1;
                (1, None)
            }
            Some('?') => {
                self.pos += 1;
                (0, Some(1))
            }
            Some('{') => match self.braces() {
                Some((min, max, end)) => {
                    self.pos = end;
                    (min, max)
                }
                // A `{` that does not open a quantifier is an ordinary
                // character, as it is in JavaScript.
                None => return Ok(atom),
            },
            _ => return Ok(atom),
        };
        let greedy = self.peek() != Some('?');
        if !greedy {
            self.pos += 1;
        }
        Ok(Node::Repeat {
            node: Box::new(atom),
            min,
            max,
            greedy,
        })
    }

    /// Reads `{n}`, `{n,}` or `{n,m}`. Returns the bounds and the position
    /// after the closing brace, or `None` when the text is none of them.
    fn braces(&self) -> Option<(u32, Option<u32>, usize)> {
        let mut i = self.pos + 1;
        let min = self.number(&mut i)?;
        let (min, max) = if self.chars.get(i) == Some(&',') {
            i += 1;
            let max = self.number(&mut i);
            (min, max)
        } else {
            (min, Some(min))
        };
        if self.chars.get(i) != Some(&'}') {
            return None;
        }
        Some((min, max, i + 1))
    }

    fn number(&self, i: &mut usize) -> Option<u32> {
        let start = *i;
        let mut value: u32 = 0;
        while let Some(digit) = self.chars.get(*i).and_then(|c| c.to_digit(10)) {
            value = value.checked_mul(10)?.checked_add(digit)?;
            *i += 1;
        }
        (*i > start).then_some(value)
    }
}

fn single(item: ClassItem) -> Class {
    Class {
        negated: false,
        items: vec![item],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches(pattern: &str, text: &str) -> bool {
        Regex::new(pattern, false)
            .unwrap_or_else(|err| panic!("{pattern}: {err}"))
            .is_match(text)
    }

    fn matches_i(pattern: &str, text: &str) -> bool {
        Regex::new(pattern, true)
            .unwrap_or_else(|err| panic!("{pattern}: {err}"))
            .is_match(text)
    }

    #[test]
    fn literals_match_anywhere() {
        assert!(matches("cat", "a cat sat"));
        assert!(!matches("cat", "a dog sat"));
        assert!(matches("", "anything"));
    }

    #[test]
    fn the_flag_ignores_ascii_case_only() {
        assert!(matches_i("cat", "CAT"));
        assert!(matches_i("[a-z]+", "ABC"));
        // The Kelvin sign and the long s are not the letters they look like.
        assert!(!matches_i("k", "\u{212a}"));
        assert!(!matches_i("s", "\u{17f}"));
        assert!(!matches_i("i", "\u{131}"));
        assert!(!matches_i("\\w", "\u{17f}"));
        assert!(matches_i("é", "É"));
    }

    #[test]
    fn anchors_and_boundaries() {
        assert!(matches("^cat", "cat sat"));
        assert!(!matches("^cat", "a cat"));
        assert!(matches("sat$", "cat sat"));
        assert!(!matches("sat$", "sat down"));
        assert!(matches("\\bcat\\b", "a cat sat"));
        assert!(!matches("\\bcat\\b", "concatenate"));
        assert!(matches("\\bcat", "cat"));
        assert!(!matches("cat\\b", "cats"));
    }

    #[test]
    fn the_negated_escapes_are_what_is_left_over() {
        assert!(matches("\\S", "a"));
        assert!(!matches("\\S", " "));
        assert!(!matches("\\S", "\u{a0}"));
        assert!(matches("\\D", "a"));
        assert!(!matches("\\D", "7"));
        assert!(matches("\\W", "-"));
        assert!(!matches("\\W", "_"));
        // What is a word is ASCII only, so anything else is not one.
        assert!(matches("\\W", "é"));
        // In a class they are two sets side by side, and `[\s\S]` is
        // everything, line ends included.
        assert!(matches("a[\\s\\S]b", "a\nb"));
        assert!(matches("a[\\s\\S]b", "a b"));
        assert!(matches("[\\D]+", "12a34"));
        assert!(matches("[\\w\\W]+", "a-b"));
        // The flag does not change what is not a word, a digit or a space.
        assert!(matches_i("\\W", "É"));
        assert!(matches_i("\\S", "É"));
    }

    #[test]
    fn classes_and_escapes() {
        assert!(matches("[abc]", "cat"));
        assert!(!matches("[^abc]", "cab"));
        assert!(matches("[^abc]", "dog"));
        assert!(matches("[a-c]+", "abc"));
        assert!(matches("[a-c]+", "abd"));
        assert!(!matches("[a-c]+", "xyz"));
        assert!(matches("[- ]", "-"));
        assert!(matches("[\\w']+", "it's_1"));
        assert!(matches("\\d+", "x42"));
        assert!(!matches("\\d+", "x"));
        assert!(matches("a\\sb", "a b"));
        assert!(matches("a\\.b", "a.b"));
        assert!(!matches("a\\.b", "axb"));
    }

    #[test]
    fn groups_and_alternation() {
        assert!(matches("(?:cat|dog)s?", "dogs"));
        assert!(matches("a(b|c)d", "acd"));
        assert!(!matches("a(b|c)d", "aed"));
        assert!(matches("(?:ab)+", "abab"));
    }

    #[test]
    fn quantifiers() {
        assert!(matches("a*", "bbb"));
        assert!(matches("a+b", "aaab"));
        assert!(!matches("a+b", "b"));
        assert!(matches("colou?r", "color"));
        assert!(matches("a{3}", "aaa"));
        assert!(!matches("a{3}", "aa"));
        assert!(matches("a{2,}", "aaaa"));
        assert!(!matches("a{2,}b", "ab"));
        assert!(matches("a{2,3}b", "aaab"));
        // The match may start anywhere, so four a's still contain three.
        assert!(matches("a{2,3}b", "aaaab"));
        assert!(!matches("^a{2,3}b", "aaaab"));
        assert!(!matches("^a{2,3}b$", "aaaab"));
        // A lazy quantifier looks for the same texts, in another order.
        assert!(matches("a{2,3}?b", "aaab"));
        assert!(matches("a{2,3}?b", "aaaab"));
        assert!(!matches("a{2,3}?b", "ab"));
        assert!(matches("a{,2}", "a{,2}"));
    }

    #[test]
    fn a_repetition_that_matches_nothing_stops() {
        assert!(matches("(?:a*)*b", "b"));
        assert!(matches("(?:a*)+b", "aaab"));
        assert!(matches("(?:|a)*b", "aab"));
    }

    #[test]
    fn a_bounded_class_backtracks() {
        // The class takes as much as it can, then gives characters back
        // until what follows matches.
        assert!(matches("[^.?!]{0,24}about", "xxxx about"));
        assert!(matches("[^.?!]{0,24}about", "about"));
        // It never crosses a full stop, a question mark or an exclamation mark.
        assert!(matches("[^.?!]{1,}about", "x about"));
        assert!(!matches("[^.?!]{1,}about", "x.about"));
        // The bounds are counted.
        assert!(matches("[0-9]{2,4}x", "12x"));
        assert!(matches("[0-9]{2,4}x", "1234x"));
        assert!(!matches("^[0-9]{2,4}x", "12345x"));
        assert!(!matches("[0-9]{2,4}x", "1x"));
    }

    #[test]
    fn the_patterns_from_the_prompts_compile() {
        for pattern in crate::prompts_data::PERSONAL_PATTERNS {
            assert!(Regex::new(pattern, true).is_ok(), "{pattern}");
        }
    }

    fn find(pattern: &str, text: &str) -> Option<(usize, usize)> {
        Regex::new(pattern, false)
            .unwrap_or_else(|err| panic!("{pattern}: {err}"))
            .find(text)
    }

    fn group(pattern: &str, text: &str, index: usize) -> Option<String> {
        let regex = Regex::new(pattern, false).unwrap_or_else(|err| panic!("{pattern}: {err}"));
        let groups = regex.captures(text)?;
        groups
            .get(index)
            .copied()
            .flatten()
            .map(|span| slice(text, span).to_string())
    }

    #[test]
    fn the_leftmost_match_is_found() {
        assert_eq!(find("cat", "a cat sat"), Some((2, 5)));
        assert_eq!(find("cat", "a dog sat"), None);
        assert_eq!(find("", "abc"), Some((0, 0)));
        assert_eq!(find("^a+", "baaa"), None);
        assert_eq!(find("a+", "baaa"), Some((1, 4)));
        // Greedy first, then whatever lets the rest of the pattern match.
        assert_eq!(find("a+b", "aaab"), Some((0, 4)));
        assert_eq!(find("a+?b", "aaab"), Some((0, 4)));
        assert_eq!(find("a{2,3}b", "aaaab"), Some((1, 5)));
        // Offsets count characters, not bytes.
        assert_eq!(find("b", "é b"), Some((2, 3)));
        assert_eq!(slice("é b", (2, 3)), "b");
        assert_eq!(slice("abc", (3, 3)), "");
        assert_eq!(slice("abc", (0, 9)), "abc");
    }

    #[test]
    fn groups_are_captured() {
        assert_eq!(
            group("(\\w+)@(\\w+)", "mail ada@example now", 0).as_deref(),
            Some("ada@example")
        );
        assert_eq!(
            group("(\\w+)@(\\w+)", "mail ada@example now", 1).as_deref(),
            Some("ada")
        );
        assert_eq!(
            group("(\\w+)@(\\w+)", "mail ada@example now", 2).as_deref(),
            Some("example")
        );
        assert_eq!(group("(\\w+)@(\\w+)", "mail ada@example now", 3), None);
        assert_eq!(group("(a)|(b)", "b", 1), None);
        assert_eq!(group("(a)|(b)", "b", 2).as_deref(), Some("b"));
        // A group that is given back when what follows it fails keeps the
        // capture of the way that worked.
        assert_eq!(group("(?:(a)b|(a)c)", "ac", 1), None);
        assert_eq!(group("(?:(a)b|(a)c)", "ac", 2).as_deref(), Some("a"));
        // The last turn of a repetition is what is captured.
        assert_eq!(group("(?:(\\w)\\s)+", "a b c ", 1).as_deref(), Some("c"));
        assert_eq!(group("(\\d+)", "x42", 1).as_deref(), Some("42"));
        // A non-capturing group is not numbered.
        assert_eq!(group("(?:a)(b)", "ab", 1).as_deref(), Some("b"));
        assert_eq!(group("x(y)?z", "xz", 1), None);
    }

    #[test]
    fn every_match_is_found() {
        let all = |pattern: &str, text: &str| {
            let regex = Regex::new(pattern, false).unwrap_or_else(|err| panic!("{pattern}: {err}"));
            regex
                .find_all(text)
                .into_iter()
                .map(|span| slice(text, span).to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(all("a+", "baaab aa"), ["aaa", "aa"]);
        assert_eq!(all("\\s+", "a  b\nc"), ["  ", "\n"]);
        assert_eq!(all("x", "abc"), Vec::<String>::new());
        // Matches do not overlap and a lazy quantifier takes the shortest.
        assert_eq!(all("a.*?b", "a1b2b"), ["a1b"]);
        assert_eq!(all("a.*b", "a1b2b"), ["a1b2b"]);
        assert_eq!(all("[0-9]{2}", "12345"), ["12", "34"]);
        // A match after a multi-byte character is still found, and its
        // offsets are characters: `slice` takes them as they are.
        assert_eq!(all("b", "é b"), ["b"]);
        assert_eq!(all("é+", "aéé b"), ["éé"]);
    }

    #[test]
    fn text_is_replaced_and_split() {
        let regex = Regex::new("a+", false).expect("a+");
        assert_eq!(regex.replace_all("baaab aa", "-"), "b-b -");
        assert_eq!(regex.replace_all("bbb", "-"), "bbb");
        assert_eq!(regex.split("baaab aa"), ["b", "b ", ""]);
        assert_eq!(regex.split("aaa"), ["", ""]);
        assert_eq!(regex.split("bbb"), ["bbb"]);
        let spaced = Regex::new("\\s*,\\s*", false).expect("spaced");
        assert_eq!(spaced.split("a, b ,c"), ["a", "b", "c"]);
        assert_eq!(spaced.replace_all("a, b ,c", "; "), "a; b; c");
        // A pattern that matches nothing does not go round for ever.
        let empty = Regex::new("x*", false).expect("x*");
        assert_eq!(empty.replace_all("ab", "-"), "-a-b-");
    }

    #[test]
    fn syntax_errors_are_reported() {
        assert!(Regex::new("(", false).is_err());
        assert!(Regex::new(")", false).is_err());
        assert!(Regex::new("[a", false).is_err());
        assert!(Regex::new("*a", false).is_err());
        assert!(Regex::new("(?=a)", false).is_err());
        assert!(Regex::new("a\\", false).is_err());
    }
}

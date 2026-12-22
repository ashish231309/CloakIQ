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
//! is captured.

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

/// A compiled pattern.
#[derive(Debug, Clone, PartialEq)]
pub struct Regex {
    node: Node,
    ignore_case: bool,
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
        };
        let node = parser.alternation()?;
        if parser.pos != parser.chars.len() {
            return Err(parser.error("a ) without a ("));
        }
        Ok(Regex { node, ignore_case })
    }

    /// Whether the pattern matches anywhere in `text`.
    pub fn is_match(&self, text: &str) -> bool {
        let chars: Vec<char> = text.chars().collect();
        (0..=chars.len()).any(|start| {
            self.node
                .matches(&chars, start, self.ignore_case, &mut |_| true)
        })
    }
}

impl Node {
    /// Whether the node matches at `pos` and the rest of the pattern, given
    /// as the continuation `k`, matches after it.
    fn matches(
        &self,
        text: &[char],
        pos: usize,
        ignore_case: bool,
        k: &mut dyn FnMut(usize) -> bool,
    ) -> bool {
        match self {
            Node::Empty => k(pos),
            Node::Char(expected) => {
                pos < text.len() && same_char(*expected, text[pos], ignore_case) && k(pos + 1)
            }
            Node::Any => pos < text.len() && text[pos] != '\n' && k(pos + 1),
            Node::Class(class) => {
                pos < text.len() && class.contains(text[pos], ignore_case) && k(pos + 1)
            }
            Node::Concat(items) => concat(items, text, pos, ignore_case, k),
            Node::Alt(options) => options
                .iter()
                .any(|option| option.matches(text, pos, ignore_case, k)),
            Node::Repeat { .. } => repeat(self, 0, text, pos, ignore_case, k),
            Node::WordBoundary => is_word_boundary(text, pos) && k(pos),
            Node::Start => pos == 0 && k(pos),
            Node::End => pos == text.len() && k(pos),
        }
    }
}

fn concat(
    items: &[Node],
    text: &[char],
    pos: usize,
    ignore_case: bool,
    k: &mut dyn FnMut(usize) -> bool,
) -> bool {
    match items.split_first() {
        None => k(pos),
        Some((head, rest)) => head.matches(text, pos, ignore_case, &mut |next| {
            concat(rest, text, next, ignore_case, k)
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
    k: &mut dyn FnMut(usize) -> bool,
) -> bool {
    let Node::Repeat {
        node: inner,
        min,
        max,
        greedy,
    } = node
    else {
        return k(pos);
    };
    let can_take = max.is_none_or(|max| count < max);
    let take = |k: &mut dyn FnMut(usize) -> bool| -> bool {
        can_take
            && inner.matches(text, pos, ignore_case, &mut |next| {
                // An iteration that consumed nothing ends the repetition, as
                // it does in JavaScript, so `(?:a*)*` cannot go round forever.
                next != pos && repeat(node, count + 1, text, next, ignore_case, k)
            })
    };
    // The order of the two tries is what makes a quantifier greedy or lazy.
    match (count < *min, *greedy) {
        (true, _) => take(k),
        (false, true) => take(k) || k(pos),
        (false, false) => k(pos) || take(k),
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
                // Both capturing and non-capturing groups read the same way:
                // nothing is captured.
                if self.peek() == Some('?') {
                    if self.chars.get(self.pos + 1) != Some(&':') {
                        return Err(self.error("only (?: ...) groups are supported"));
                    }
                    self.pos += 2;
                }
                let node = self.alternation()?;
                if self.next() != Some(')') {
                    return Err(self.error("a ( without a )"));
                }
                Ok(node)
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

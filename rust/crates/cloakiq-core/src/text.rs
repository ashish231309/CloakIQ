//! What JavaScript's string functions do that Rust's do not.
//!
//! The ports of the Electron app's logic count and cut text the way
//! JavaScript does: lengths are in UTF-16 code units, and "whitespace" is
//! the set JavaScript uses. These helpers keep the ports exact.

/// Whether JavaScript treats `c` as whitespace: what `\s` matches and what
/// `String.prototype.trim` removes.
pub fn is_space(c: char) -> bool {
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

/// `String.prototype.trim`.
pub fn trim(text: &str) -> &str {
    text.trim_matches(is_space)
}

/// `String.prototype.trimEnd`.
pub fn trim_end(text: &str) -> &str {
    text.trim_end_matches(is_space)
}

/// `String.prototype.length`: the number of UTF-16 code units.
pub fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// `text.slice(start, end)` with the offsets in UTF-16 code units. A range
/// that cuts a surrogate pair in half leaves the replacement character
/// where JavaScript would leave half a pair.
pub fn utf16_slice(text: &str, start: usize, end: usize) -> String {
    let units: Vec<u16> = text
        .encode_utf16()
        .skip(start)
        .take(end.saturating_sub(start))
        .collect();
    String::from_utf16_lossy(&units)
}

/// `text.replace(/\s+/g, " ")`.
pub fn collapse_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_space = false;
    for c in text.chars() {
        if is_space(c) {
            in_space = true;
        } else {
            if in_space {
                out.push(' ');
                in_space = false;
            }
            out.push(c);
        }
    }
    if in_space {
        out.push(' ');
    }
    out
}

/// The words of `text`, split on runs of whitespace as JavaScript splits them.
pub fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(is_space).filter(|word| !word.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trimming_follows_javascript() {
        assert_eq!(trim("  a b \n"), "a b");
        assert_eq!(trim("\u{feff}a\u{a0}"), "a");
        assert_eq!(trim_end("a \n"), "a");
        assert_eq!(trim(""), "");
        assert_eq!(trim(" \t\n"), "");
    }

    #[test]
    fn lengths_count_utf16_units() {
        assert_eq!(utf16_len("abc"), 3);
        assert_eq!(utf16_len("é"), 1);
        assert_eq!(utf16_len("😀"), 2);
        assert_eq!(utf16_len("a😀b"), 4);
    }

    #[test]
    fn slices_count_utf16_units() {
        assert_eq!(utf16_slice("a😀b", 1, 3), "😀");
        assert_eq!(utf16_slice("a😀b", 0, 2), "a\u{fffd}");
        assert_eq!(utf16_slice("a😀b", 3, 99), "b");
        assert_eq!(utf16_slice("abc", 2, 1), "");
    }

    #[test]
    fn whitespace_runs_become_one_space() {
        assert_eq!(collapse_whitespace("a  b"), "a b");
        assert_eq!(collapse_whitespace("a\n\tb"), "a b");
        assert_eq!(collapse_whitespace(" a "), " a ");
        assert_eq!(collapse_whitespace("a\u{a0}\u{2003}b"), "a b");
        assert_eq!(collapse_whitespace(""), "");
    }

    #[test]
    fn words_are_split_on_javascript_whitespace() {
        assert_eq!(
            words("  one two\tthree\n").collect::<Vec<_>>(),
            ["one", "two", "three"]
        );
        assert_eq!(words("   ").count(), 0);
        // The byte-order mark counts as whitespace, as it does in JavaScript.
        assert_eq!(words("a\u{feff}b").count(), 2);
    }
}

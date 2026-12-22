//! What JavaScript knows about Unicode that Rust's standard library does
//! not.
//!
//! Two things the Electron app's text handling relies on:
//!
//! - `String.prototype.normalize("NFKC")`, which turns ligatures, full-width
//!   forms, superscripts and the like into the characters they stand for
//!   (`ﬁ` into `fi`, `Ａ` into `A`, `é` into `é`).
//! - the regular-expression class `[\p{L}\p{N}]`: letters and numbers of
//!   every script, which is not the same set as Rust's `is_alphabetic` and
//!   `is_numeric` (those also count the marks that some scripts write
//!   inside a word).
//!
//! Both are answered from the tables in `unicode_data.rs`, written by
//! `scripts/gen-unicode-table.py`. Hangul syllables are not in the tables:
//! they are computed, as the Unicode standard describes them.

use crate::unicode_data::{COMBINING, COMPOSE, LETTER_NUMBER, NFKC_DECOMPOSE};

const HANGUL_S_BASE: u32 = 0xAC00;
const HANGUL_L_BASE: u32 = 0x1100;
const HANGUL_V_BASE: u32 = 0x1161;
const HANGUL_T_BASE: u32 = 0x11A7;
const HANGUL_L_COUNT: u32 = 19;
const HANGUL_V_COUNT: u32 = 21;
const HANGUL_T_COUNT: u32 = 28;
/// How many syllables each leading consonant has.
const HANGUL_N_COUNT: u32 = HANGUL_V_COUNT * HANGUL_T_COUNT;
/// How many syllables there are.
const HANGUL_S_COUNT: u32 = HANGUL_L_COUNT * HANGUL_N_COUNT;

/// The Unicode normalization form NFKC: compatibility characters are
/// replaced by what they stand for, marks are put in canonical order, and
/// what can be composed into one character is composed.
pub fn nfkc(text: &str) -> String {
    if text.is_ascii() {
        return text.to_string();
    }
    let mut chars: Vec<char> = Vec::with_capacity(text.len());
    for c in text.chars() {
        decompose(c, &mut chars);
    }
    canonical_order(&mut chars);

    let mut out: Vec<char> = Vec::with_capacity(chars.len());
    // The last character nothing can be composed onto, and the class of
    // the last character after it.
    let mut starter: Option<usize> = None;
    let mut last_class = 0u8;
    for c in chars {
        let class = combining_class(c);
        if let Some(at) = starter {
            // A character is held back from the starter by a mark of its
            // own class or of a later one.
            let open = last_class == 0 || last_class < class;
            if open {
                if let Some(composed) = compose(out[at], c) {
                    out[at] = composed;
                    continue;
                }
            }
        }
        out.push(c);
        if class == 0 {
            starter = Some(out.len() - 1);
            last_class = 0;
        } else {
            last_class = class;
        }
    }
    out.into_iter().collect()
}

/// Whether the regular-expression class `[\p{L}\p{N}]` matches `c`.
pub fn is_letter_or_number(c: char) -> bool {
    find_range(&LETTER_NUMBER, c as u32).is_some()
}

/// The canonical combining class of a character; 0 is a starter.
fn combining_class(c: char) -> u8 {
    find_range(&COMBINING, c as u32).map_or(0, |index| COMBINING[index].2)
}

/// The index of the range of a sorted table of `(first, last)` rows that
/// holds `cp`, when there is one.
fn find_range<T>(table: &[(u32, u32, T)], cp: u32) -> Option<usize> {
    table
        .binary_search_by(|&(first, last, _)| {
            if cp < first {
                std::cmp::Ordering::Greater
            } else if cp > last {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .ok()
}

/// Appends the full decomposition of `c` to `out`.
fn decompose(c: char, out: &mut Vec<char>) {
    let cp = c as u32;
    if (HANGUL_S_BASE..HANGUL_S_BASE + HANGUL_S_COUNT).contains(&cp) {
        let syllable = cp - HANGUL_S_BASE;
        let (lead, rest) = (syllable / HANGUL_N_COUNT, syllable % HANGUL_N_COUNT);
        out.extend([
            char::from_u32(HANGUL_L_BASE + lead).unwrap_or('\u{fffd}'),
            char::from_u32(HANGUL_V_BASE + rest / HANGUL_T_COUNT).unwrap_or('\u{fffd}'),
        ]);
        let trail = rest % HANGUL_T_COUNT;
        if trail != 0 {
            out.push(char::from_u32(HANGUL_T_BASE + trail).unwrap_or('\u{fffd}'));
        }
        return;
    }
    match NFKC_DECOMPOSE.binary_search_by_key(&cp, |&(key, _)| key) {
        Ok(index) => out.extend(NFKC_DECOMPOSE[index].1.chars()),
        Err(_) => out.push(c),
    }
}

/// Puts every run of marks in canonical order: by combining class, and
/// marks of one class keep the order they came in.
fn canonical_order(chars: &mut [char]) {
    for i in 1..chars.len() {
        let class = combining_class(chars[i]);
        if class == 0 {
            continue;
        }
        let mut at = i;
        while at > 0 {
            let before = combining_class(chars[at - 1]);
            if before == 0 || before <= class {
                break;
            }
            chars.swap(at - 1, at);
            at -= 1;
        }
    }
}

/// The character `first` and `second` compose into, when they do.
fn compose(first: char, second: char) -> Option<char> {
    let (a, b) = (first as u32, second as u32);
    // A leading consonant and a vowel make a syllable without a final
    // consonant.
    if (HANGUL_L_BASE..HANGUL_L_BASE + HANGUL_L_COUNT).contains(&a)
        && (HANGUL_V_BASE..HANGUL_V_BASE + HANGUL_V_COUNT).contains(&b)
    {
        let syllable = (a - HANGUL_L_BASE) * HANGUL_V_COUNT + (b - HANGUL_V_BASE);
        return char::from_u32(HANGUL_S_BASE + syllable * HANGUL_T_COUNT);
    }
    // A final consonant goes onto a syllable that has none.
    if (HANGUL_S_BASE..HANGUL_S_BASE + HANGUL_S_COUNT).contains(&a)
        && (HANGUL_T_BASE + 1..HANGUL_T_BASE + HANGUL_T_COUNT).contains(&b)
    {
        let trail = (a - HANGUL_S_BASE) % HANGUL_T_COUNT;
        if trail == 0 {
            return char::from_u32(a + (b - HANGUL_T_BASE));
        }
    }
    COMPOSE
        .binary_search_by(|&(x, y, _)| (x, y).cmp(&(a, b)))
        .ok()
        .and_then(|index| char::from_u32(COMPOSE[index].2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_is_left_alone() {
        assert_eq!(nfkc("Ada Lovelace 2026"), "Ada Lovelace 2026");
        assert_eq!(nfkc(""), "");
    }

    #[test]
    fn ligatures_and_forms_become_what_they_stand_for() {
        assert_eq!(nfkc("oﬃce"), "office");
        assert_eq!(nfkc("ﬂow"), "flow");
        assert_eq!(nfkc("ＡＢＣ"), "ABC");
        assert_eq!(nfkc("x² + y³"), "x2 + y3");
        assert_eq!(nfkc("½ cup"), "1\u{2044}2 cup");
        assert_eq!(nfkc("™"), "TM");
        assert_eq!(nfkc("Ⅳ"), "IV");
        assert_eq!(nfkc("㎏"), "kg");
    }

    #[test]
    fn accents_are_composed_again() {
        assert_eq!(nfkc("e\u{301}"), "\u{e9}");
        assert_eq!(nfkc("A\u{308}"), "\u{c4}");
        // A mark that nothing composes with stays.
        assert_eq!(nfkc("x\u{301}"), "x\u{301}");
        // A mark written before any letter stays where it is: nothing is
        // reordered across a letter.
        assert_eq!(nfkc("\u{301}e"), "\u{301}e");
    }

    #[test]
    fn marks_are_put_in_canonical_order() {
        // The dot below (220) comes before the acute (230), whatever
        // order they were written in.
        assert_eq!(nfkc("e\u{301}\u{323}"), "\u{1eb9}\u{301}");
        assert_eq!(nfkc("e\u{323}\u{301}"), "\u{1eb9}\u{301}");
        // Marks of one class keep their order, and the first one is
        // composed with the letter before the second is looked at.
        assert_eq!(nfkc("a\u{301}\u{300}"), "\u{e1}\u{300}");
        // A mark is held back by a mark of a later class.
        assert_eq!(nfkc("a\u{301}\u{323}\u{300}"), "\u{1ea1}\u{301}\u{300}");
    }

    #[test]
    fn hangul_is_computed() {
        // U+1100 U+1161 U+11A8 is the syllable U+AC01.
        assert_eq!(nfkc("\u{1100}\u{1161}\u{11a8}"), "\u{ac01}");
        // A syllable written as one character is left as it is.
        assert_eq!(nfkc("\u{ac01}"), "\u{ac01}");
        assert_eq!(nfkc("\u{d7a3}"), "\u{d7a3}");
    }

    #[test]
    fn text_that_is_already_normal_stays() {
        for text in ["Zürich", "東京", "Ελλάδα", "Россия", "नमस्ते", "👋🏽"]
        {
            assert_eq!(nfkc(text), text, "{text}");
        }
    }

    #[test]
    fn letters_and_numbers_are_what_the_class_matches() {
        for c in [
            'a', 'Z', '0', '9', 'é', 'ß', '東', 'я', 'Ω', '٣', 'Ⅷ', '²', '½', '①',
        ] {
            assert!(is_letter_or_number(c), "{c:?}");
        }
        for c in [
            ' ', '.', ',', '-', '_', '\n', '\u{200b}', '©', '€', '\u{301}', '\u{fffd}',
        ] {
            assert!(!is_letter_or_number(c), "{c:?}");
        }
        // Marks that some scripts write inside a word are not letters to
        // the class, though Rust's `is_alphabetic` counts them.
        for c in ['\u{345}', '\u{5b0}', '\u{64b}', '\u{93e}'] {
            assert!(c.is_alphabetic(), "{c:?}");
            assert!(!is_letter_or_number(c), "{c:?}");
        }
    }
}

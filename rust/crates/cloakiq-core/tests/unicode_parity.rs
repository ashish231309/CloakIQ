//! The Rust Unicode tables against JavaScript's.
//!
//! `fixtures/unicode.jsonl` holds what Node gives for the two things
//! `cloakiq_core::unicode` does: the NFKC form of every character that
//! decomposes or combines, alone and next to other characters, and the
//! ranges the regular expression class `[\p{L}\p{N}]` matches.
//! `node scripts/gen-unicode-fixture.mjs` writes it; this test checks that
//! the Rust tables give the same answers.

use cloakiq_core::json::{self, Value};
use cloakiq_core::unicode::{is_letter_or_number, nfkc};
use std::cmp::Ordering;

const FIXTURE: &str = include_str!("fixtures/unicode.jsonl");

/// The `[[first, last], ...]` member of a record.
fn ranges(record: &Value, key: &str) -> Vec<(u32, u32)> {
    record
        .at(key)
        .as_array()
        .unwrap_or_else(|| panic!("no {key}"))
        .iter()
        .map(|range| {
            let bounds = range.as_array().unwrap_or_else(|| panic!("a range"));
            let first = bounds[0]
                .as_f64()
                .unwrap_or_else(|| panic!("a range start"));
            let last = bounds[1].as_f64().unwrap_or_else(|| panic!("a range end"));
            (first as u32, last as u32)
        })
        .collect()
}

/// Whether a character is in one of the sorted, non-touching ranges.
fn holds(ranges: &[(u32, u32)], cp: u32) -> bool {
    ranges
        .binary_search_by(|&(first, last)| {
            if cp < first {
                Ordering::Greater
            } else if cp > last {
                Ordering::Less
            } else {
                Ordering::Equal
            }
        })
        .is_ok()
}

#[test]
fn the_class_matches_the_same_characters() {
    let mut skip = Vec::new();
    let mut letters = Vec::new();
    for (number, line) in FIXTURE.lines().enumerate() {
        let record = json::parse(line).unwrap_or_else(|e| panic!("line {}: {e}", number + 1));
        match record.str_at("k") {
            "skip" => skip = ranges(&record, "r"),
            "ln" => letters = ranges(&record, "r"),
            _ => {}
        }
    }
    assert!(letters.len() > 700, "only {} ranges", letters.len());

    let mut mismatches = Vec::new();
    for cp in 0..=0x10_FFFFu32 {
        let Some(c) = char::from_u32(cp) else {
            continue;
        };
        // The tables are Unicode 14.0.0 and do not know what came after.
        if holds(&skip, cp) {
            continue;
        }
        if is_letter_or_number(c) != holds(&letters, cp) {
            mismatches.push(format!(
                "U+{cp:04X}: Rust says {}, Node says {}",
                is_letter_or_number(c),
                holds(&letters, cp)
            ));
        }
    }
    assert!(
        mismatches.is_empty(),
        "{} characters are not what [\\p{{L}}\\p{{N}}] says:\n{}",
        mismatches.len(),
        mismatches
            .iter()
            .take(20)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn normalization_gives_the_same_text() {
    let mut checked = 0;
    let mut changed = 0;
    let mut mismatches = Vec::new();
    for (number, line) in FIXTURE.lines().enumerate() {
        let record = json::parse(line).unwrap_or_else(|e| panic!("line {}: {e}", number + 1));
        if record.str_at("k") != "nfkc" {
            continue;
        }
        let text = record.str_at("t");
        let expected = record.str_at("n");
        let got = nfkc(text);
        if got != expected {
            mismatches.push(format!(
                "line {}: {:?}\n  expected {:?}\n  got      {:?}",
                number + 1,
                text,
                expected,
                got
            ));
        }
        checked += 1;
        changed += usize::from(got != text);
    }
    assert!(
        mismatches.is_empty(),
        "{} of {checked} texts normalize differently:\n{}",
        mismatches.len(),
        mismatches
            .iter()
            .take(15)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
    // The fixture is only worth something if it is broad and most of it
    // is not already normal.
    assert!(checked > 30_000, "only {checked} texts in the fixture");
    assert!(changed > 10_000, "only {changed} texts are changed");
}

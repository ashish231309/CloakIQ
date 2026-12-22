//! The Rust meeting detector against the TypeScript.
//!
//! `fixtures/meetings-parity.jsonl` holds what `electron/meetingDetect.ts`
//! produced for a fixed set of process listings and rows.
//! `node scripts/gen-meetings-fixture.mjs` writes it; this test checks that
//! the Rust code produces the same.

use std::collections::BTreeMap;

use cloakiq_core::json::{self, Value};
use cloakiq_core::meetings::{
    detect_meetings, parse_tasklist_csv, rules, MeetingApp, TaskRow, RULE_PATTERNS,
};

const FIXTURE: &str = include_str!("fixtures/meetings-parity.jsonl");

fn records() -> Vec<Value> {
    FIXTURE
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            json::parse(line.trim())
                .unwrap_or_else(|error| panic!("a line of the fixture: {error}"))
        })
        .collect()
}

fn of_kind<'a>(records: &'a [Value], kind: &str) -> Vec<&'a Value> {
    records
        .iter()
        .filter(|record| record.str_at("k") == kind)
        .collect()
}

fn rows(value: &Value) -> Vec<TaskRow> {
    value
        .as_array()
        .unwrap_or_default()
        .iter()
        .map(|row| TaskRow {
            image: row.str_at("image").to_string(),
            title: row.str_at("title").to_string(),
        })
        .collect()
}

fn apps(value: &Value) -> Vec<MeetingApp> {
    value
        .as_array()
        .unwrap_or_default()
        .iter()
        .map(|app| MeetingApp {
            id: app.str_at("id").to_string(),
            name: app.str_at("name").to_string(),
            process: app.str_at("process").to_string(),
            title: app.str_at("title").to_string(),
        })
        .collect()
}

#[test]
fn the_rules_are_the_ones_the_electron_app_writes() {
    let records = records();
    let written = of_kind(&records, "rules");
    assert_eq!(written.len(), 1, "one record of rules");
    let expected: Vec<(String, String, String, Option<String>, String)> = written[0]
        .at("rules")
        .as_array()
        .unwrap_or_default()
        .iter()
        .map(|rule| {
            (
                rule.str_at("id").to_string(),
                rule.str_at("name").to_string(),
                rule.str_at("process").to_string(),
                rule.at("title").as_str().map(str::to_string),
                rule.str_at("flags").to_string(),
            )
        })
        .collect();
    let ours: Vec<(String, String, String, Option<String>, String)> = RULE_PATTERNS
        .iter()
        .map(|(id, name, process, title)| {
            (
                id.to_string(),
                name.to_string(),
                process.to_string(),
                title.map(str::to_string),
                String::from("i"),
            )
        })
        .collect();
    assert_eq!(ours, expected);
    // And they are the rules the detector uses.
    let compiled: Vec<(&str, &str)> = rules().iter().map(|rule| (rule.id, rule.name)).collect();
    let written: Vec<(&str, &str)> = expected
        .iter()
        .map(|(id, name, ..)| (id.as_str(), name.as_str()))
        .collect();
    assert_eq!(compiled, written);
}

#[test]
fn a_listing_becomes_the_same_rows() {
    let records = records();
    let listings = of_kind(&records, "csv");
    assert!(listings.len() >= 20, "only {} listings", listings.len());
    for record in listings {
        let input = record.str_at("in");
        assert_eq!(
            parse_tasklist_csv(input),
            rows(record.at("rows")),
            "listing {input:?}"
        );
    }
}

#[test]
fn the_same_apps_are_in_a_call() {
    let records = records();
    let cases = of_kind(&records, "detect");
    assert!(cases.len() >= 80, "only {} sets of rows", cases.len());
    for record in cases {
        let input = rows(record.at("in"));
        assert_eq!(
            detect_meetings(&input),
            apps(record.at("apps")),
            "rows {input:?}"
        );
    }
}

#[test]
fn the_fixture_finds_every_app_and_misses_what_it_should() {
    let records = records();
    let mut found: BTreeMap<String, usize> = BTreeMap::new();
    let mut rows_seen = 0;
    for record in of_kind(&records, "detect") {
        rows_seen += record.at("in").as_array().unwrap_or_default().len();
        for app in apps(record.at("apps")) {
            *found.entry(app.id).or_default() += 1;
        }
    }
    assert!(rows_seen >= 2_000, "only {rows_seen} rows");
    for rule in rules() {
        let count = found.get(rule.id).copied().unwrap_or(0);
        assert!(
            count >= 2,
            "{rule_id} found {count} times",
            rule_id = rule.id
        );
    }
    assert_eq!(found.len(), rules().len(), "{found:?}");
    // What is not a meeting is in the fixture too: rows that find nothing.
    let empty = of_kind(&records, "detect")
        .iter()
        .filter(|record| {
            record
                .at("apps")
                .as_array()
                .is_some_and(<[Value]>::is_empty)
        })
        .count();
    assert!(empty >= 10, "only {empty} sets of rows with no meeting");
}

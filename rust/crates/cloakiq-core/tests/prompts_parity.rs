//! The Rust prompts, notes and transcript export against the TypeScript.
//!
//! `fixtures/prompts-parity.jsonl` holds what `src/lib/prompts.ts`,
//! `src/lib/notes.ts` and `src/lib/export.ts` produced for a fixed set of
//! sessions, texts and times. `node scripts/gen-prompts-fixture.mjs` writes
//! it; this test checks that the Rust code produces the same, byte for byte.

use std::collections::BTreeMap;

use cloakiq_core::export::{self, Clock, LocalTime, TranscriptExport};
use cloakiq_core::json::{self, Value};
use cloakiq_core::notes;
use cloakiq_core::prompts::{self, ContextOptions};
use cloakiq_core::store::{InterviewSession, Mode, QAPair, TranscriptSegment};

const FIXTURE: &str = include_str!("fixtures/prompts-parity.jsonl");

/// A clock that reads UTC, the way the fixture was written.
struct Utc;

impl Clock for Utc {
    fn local_time(&self, ts: f64) -> LocalTime {
        // A JavaScript date holds whole milliseconds, cut off toward zero.
        let ms = ts.trunc() as i64;
        let (year, month, day) = civil_from_days(ms.div_euclid(86_400_000));
        let minute = (ms.rem_euclid(86_400_000) / 60_000) as u32;
        LocalTime {
            year,
            month,
            day,
            hour: minute / 60,
            minute: minute % 60,
        }
    }
}

/// The calendar date that is `days` days after 1 January 1970.
fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }) / 146_097;
    let day_of_era = (z - era * 146_097) as u64;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era as i64 + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { year + 1 } else { year } as i32, month, day)
}

fn read<T>(value: &Value, read: impl Fn(&Value) -> T) -> Vec<T> {
    value
        .as_array()
        .unwrap_or_default()
        .iter()
        .map(read)
        .collect()
}

fn session_of<'a>(
    record: &Value,
    sessions: &'a [Option<InterviewSession>],
) -> Option<&'a InterviewSession> {
    let index = record.get("s").and_then(Value::as_i64).unwrap_or(-1);
    usize::try_from(index)
        .ok()
        .and_then(|index| sessions.get(index))
        .and_then(Option::as_ref)
}

fn export_input(value: &Value) -> TranscriptExport {
    let optional = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string);
    TranscriptExport {
        started_at: value.at("startedAt").as_f64().unwrap_or(0.0),
        duration_seconds: value.get("durationSeconds").and_then(Value::as_f64),
        company_name: optional("companyName"),
        position: optional("position"),
        transcript: read(value.at("transcript"), TranscriptSegment::from_json),
        qa: read(value.at("qa"), QAPair::from_json),
        mode: Mode::from_json(value.at("mode")),
    }
}

/// Whether `got` is what the fixture recorded.
fn matches(expected: &Value, got: &str) -> bool {
    match expected {
        Value::String(text) => text == got,
        Value::Bool(flag) => got == if *flag { "true" } else { "false" },
        Value::Number(number) => got.parse::<f64>().is_ok_and(|value| value == *number),
        other => other.to_json() == got,
    }
}

fn shown(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_json(),
    }
}

/// Where two texts start to differ, with the text around it.
fn difference(expected: &str, got: &str) -> String {
    let expected_chars: Vec<char> = expected.chars().collect();
    let got_chars: Vec<char> = got.chars().collect();
    let at = expected_chars
        .iter()
        .zip(&got_chars)
        .position(|(a, b)| a != b)
        .unwrap_or(expected_chars.len().min(got_chars.len()));
    let window = |chars: &[char]| {
        let from = at.saturating_sub(50);
        let mut text: String = chars.iter().skip(from).take(150).collect();
        if from > 0 {
            text.insert(0, '…');
        }
        if from + 150 < chars.len() {
            text.push('…');
        }
        text
    };
    format!(
        "first difference at character {at} (expected {} characters, got {})\n  expected: {}\n  got:      {}",
        expected_chars.len(),
        got_chars.len(),
        window(&expected_chars),
        window(&got_chars)
    )
}

#[test]
fn the_two_apps_write_the_same_prompts() {
    let mut sessions: Vec<Option<InterviewSession>> = Vec::new();
    let mut segment_sets: Vec<Vec<TranscriptSegment>> = Vec::new();
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    let mut mismatches: Vec<String> = Vec::new();

    for (number, line) in FIXTURE.lines().enumerate() {
        if line.is_empty() {
            continue;
        }
        let line_number = number + 1;
        let record = json::parse(line).unwrap_or_else(|err| panic!("line {line_number}: {err}"));
        let kind = record.str_at("k").to_string();
        let session = session_of(&record, &sessions);
        let text = record.str_at("in");
        let got = match kind.as_str() {
            "sessions" => {
                sessions = read(record.at("sessions"), |value| {
                    (!value.is_null()).then(|| InterviewSession::from_json(value))
                });
                continue;
            }
            "segments" => {
                segment_sets = read(record.at("sets"), |set| {
                    read(set, TranscriptSegment::from_json)
                });
                continue;
            }
            "hasResumeFacts" => {
                prompts::has_resume_facts(session.and_then(|s| s.profile.as_ref())).to_string()
            }
            "resumeFacts" | "sessionContext" => {
                let options = record.at("o").as_array().unwrap_or_default();
                let opts = ContextOptions {
                    compact: options.first().and_then(Value::as_bool).unwrap_or(false),
                    personal: options.get(1).and_then(Value::as_bool).unwrap_or(false),
                };
                if kind == "resumeFacts" {
                    prompts::build_resume_facts(session, opts)
                } else {
                    prompts::build_session_context(session, opts)
                }
            }
            "live" => prompts::build_live_prompt(text, session),
            "liveCall" => prompts::build_live_call_prompt(text, session),
            "screen" => prompts::build_screen_prompt(session),
            "chat" => prompts::build_chat_prompt(text, session),
            "followUp" => prompts::build_follow_up_prompt(text, session),
            "personal" => prompts::is_personal_question(text).to_string(),
            "estimateTokens" => prompts::estimate_tokens(text).to_string(),
            "countWords" => notes::count_words(text).to_string(),
            "transcriptWords" => {
                let index = record.get("g").and_then(Value::as_i64).unwrap_or(-1) as usize;
                notes::transcript_word_count(segment_sets.get(index).unwrap_or(&Vec::new()))
                    .to_string()
            }
            "wantsNotes" => {
                let index = record.get("g").and_then(Value::as_i64).unwrap_or(-1) as usize;
                notes::wants_notes(segment_sets.get(index).unwrap_or(&Vec::new())).to_string()
            }
            "transcriptText" => {
                let index = record.get("g").and_then(Value::as_i64).unwrap_or(-1) as usize;
                let max = record.at("max").as_f64().unwrap_or(6000.0) as usize;
                notes::transcript_text(segment_sets.get(index).unwrap_or(&Vec::new()), max)
            }
            "notesSections" => {
                let mode = Mode::from_json(record.at("mode"));
                json::array(
                    notes::notes_sections(mode)
                        .iter()
                        .map(|(title, hint)| {
                            json::array(vec![Value::from(*title), Value::from(*hint)])
                        })
                        .collect(),
                )
                .to_json()
            }
            "notesPrompt" => notes::build_notes_prompt(text, Mode::from_json(record.at("mode"))),
            "cleanNotes" => notes::clean_notes(text),
            "clockTime" => export::clock_time(record.at("at").as_f64().unwrap_or(0.0), &Utc),
            "formatDuration" => export::format_duration(record.get("in").and_then(Value::as_f64)),
            "transcriptExport" => {
                export::build_transcript_text(&export_input(record.at("input")), &Utc)
            }
            "transcriptFileName" => export::transcript_file_name(
                record.at("at").as_f64().unwrap_or(0.0),
                record.get("company").and_then(Value::as_str),
                &Utc,
            ),
            other => panic!("line {line_number}: unknown kind {other:?}"),
        };

        *kinds.entry(kind.clone()).or_default() += 1;
        let expected = record.at("out");
        if !matches(expected, &got) {
            let input: String = text.chars().take(80).collect();
            mismatches.push(format!(
                "line {line_number}: {kind} (session {:?}, input {input:?})\n  {}",
                record.get("s").and_then(Value::as_i64),
                difference(&shown(expected), &got)
            ));
        }
    }

    assert!(
        mismatches.is_empty(),
        "{} of {} records differ from the TypeScript:\n{}",
        mismatches.len(),
        kinds.values().sum::<usize>(),
        mismatches
            .iter()
            .take(12)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );

    // The fixture is only worth something if it covers every path.
    for (kind, least) in [
        ("hasResumeFacts", 15),
        ("resumeFacts", 60),
        ("sessionContext", 60),
        ("screen", 15),
        ("live", 75),
        ("liveCall", 20),
        ("chat", 45),
        ("followUp", 30),
        ("personal", 1000),
        ("estimateTokens", 8),
        ("countWords", 6),
        ("transcriptWords", 12),
        ("wantsNotes", 12),
        ("transcriptText", 60),
        ("notesSections", 2),
        ("notesPrompt", 6),
        ("cleanNotes", 20),
        ("clockTime", 11),
        ("formatDuration", 14),
        ("transcriptExport", 8),
        ("transcriptFileName", 64),
    ] {
        let count = kinds.get(kind).copied().unwrap_or(0);
        assert!(count >= least, "only {count} {kind} records in the fixture");
    }
}

#[test]
fn the_utc_clock_reads_the_dates_it_should() {
    let at = |ts: f64| Utc.local_time(ts);
    assert_eq!(at(0.0).year, 1970);
    assert_eq!((at(0.0).month, at(0.0).day), (1, 1));
    assert_eq!((at(0.0).hour, at(0.0).minute), (0, 0));
    assert_eq!(at(-1.0).day, 31);
    assert_eq!(at(-86_400_000.0).year, 1969);
    let start = 1_796_293_800_000.0; // 2026-12-03T10:30:00Z
    assert_eq!(at(start).year, 2026);
    assert_eq!((at(start).month, at(start).day), (12, 3));
    assert_eq!((at(start).hour, at(start).minute), (10, 30));
    assert_eq!(
        (at(1_835_395_200_000.0).month, at(1_835_395_200_000.0).day),
        (2, 29)
    );
    assert_eq!(at(253_402_300_799_999.0).year, 9999);
    // A fraction of a millisecond is cut off toward zero, as a JavaScript
    // date does: -0.5 ms is the epoch itself.
    assert_eq!(at(59_999.9).minute, 0);
    assert_eq!(
        at(-0.5),
        LocalTime {
            year: 1970,
            month: 1,
            day: 1,
            hour: 0,
            minute: 0
        }
    );
    assert_eq!(at(-1.9).year, 1969);
}

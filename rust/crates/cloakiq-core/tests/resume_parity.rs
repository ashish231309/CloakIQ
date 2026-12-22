//! The Rust resume reader and chat attachments against the TypeScript.
//!
//! `fixtures/resume-parity.jsonl` holds what `src/lib/resume/*.ts` and
//! `src/lib/attachments.ts` answered for a fixed set of texts, files and
//! model answers. `node scripts/gen-resume-fixture.mjs` writes it; this
//! test checks that the Rust code gives the same answers.

use cloakiq_core::attachments::{self, Attachment, AttachmentSource};
use cloakiq_core::crypto::hex_decode;
use cloakiq_core::json::{self, Value};
use cloakiq_core::resume::docx;
use cloakiq_core::resume::parse::{self, Loose, UrlKind};
use cloakiq_core::resume::{entry, prompt, text, Extracted, PROFILE_KEYS};
use cloakiq_core::store::CandidateProfile;

const FIXTURE: &str = include_str!("fixtures/resume-parity.jsonl");

fn records() -> Vec<Value> {
    FIXTURE
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| json::parse(line).unwrap_or_else(|err| panic!("a fixture line is JSON: {err}")))
        .collect()
}

/// The records of one kind, with a short form of each for the messages.
fn of_kind<'a>(records: &'a [Value], kind: &str) -> Vec<(&'a Value, String)> {
    records
        .iter()
        .filter(|record| record.str_at("k") == kind)
        .map(|record| {
            let shown: String = record.to_json().chars().take(300).collect();
            let shown = if shown.len() < record.to_json().len() {
                format!("{shown}…")
            } else {
                shown
            };
            (record, shown)
        })
        .collect()
}

fn bytes_of(record: &Value, key: &str) -> Vec<u8> {
    hex_decode(record.str_at(key)).unwrap_or_else(|err| panic!("{key} is hexadecimal: {err}"))
}

fn number_of(record: &Value, key: &str) -> usize {
    record.num_at(key, -1.0) as usize
}

/// A JSON value as the tolerant reader would have read it.
fn loose_of(value: &Value) -> Loose {
    match value {
        Value::Null => Loose::Null,
        Value::Bool(b) => Loose::Bool(*b),
        Value::Number(n) => Loose::Number(*n),
        Value::String(s) => Loose::Str(s.clone()),
        Value::Array(items) => Loose::Array(items.iter().map(loose_of).collect()),
        Value::Object(members) => Loose::Object(
            members
                .iter()
                .map(|(key, value)| (key.clone(), loose_of(value)))
                .collect(),
        ),
    }
}

/// Whether a value the reader produced is the typed value the fixture holds.
fn typed_matches(loose: &Loose, typed: &Value) -> bool {
    let parts = typed.as_array().unwrap_or(&[]);
    let tag = parts.first().and_then(Value::as_str).unwrap_or("");
    match (loose, tag) {
        (Loose::Null, "z") => true,
        (Loose::Bool(b), "b") => parts.get(1).and_then(Value::as_bool) == Some(*b),
        (Loose::Number(n), "n") => parts.get(1).and_then(Value::as_f64) == Some(*n),
        (Loose::Str(s), "s") => parts.get(1).and_then(Value::as_str) == Some(s.as_str()),
        (Loose::Array(items), "a") => {
            let list = parts.get(1).and_then(Value::as_array).unwrap_or(&[]);
            items.len() == list.len()
                && items
                    .iter()
                    .zip(list)
                    .all(|(item, typed)| typed_matches(item, typed))
        }
        (Loose::Object(members), "o") => {
            let list = parts.get(1).and_then(Value::as_array).unwrap_or(&[]);
            members.len() == list.len()
                && members.iter().zip(list).all(|((key, loose), pair)| {
                    let pair = pair.as_array().unwrap_or(&[]);
                    pair.first().and_then(Value::as_str) == Some(key.as_str())
                        && pair.get(1).is_some_and(|typed| typed_matches(loose, typed))
                })
        }
        _ => false,
    }
}

fn profile_of(value: &Value) -> CandidateProfile {
    CandidateProfile::from_json(value)
}

fn assert_profile(got: &CandidateProfile, expected: &Value, shown: &str) {
    for key in PROFILE_KEYS {
        assert_eq!(got.field(key), expected.str_at(key), "{key} in {shown}");
    }
}

fn names(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .unwrap_or_else(|| panic!("a list of keys"))
        .iter()
        .map(|key| key.as_str().unwrap_or_else(|| panic!("a key")))
        .collect()
}

fn attachment_of(value: &Value) -> Attachment {
    Attachment {
        id: value.str_at("id").to_string(),
        name: value.str_at("name").to_string(),
        size: value.num_at("size", 0.0) as u64,
        source: AttachmentSource::from_name(value.str_at("source"))
            .unwrap_or_else(|| panic!("an attachment source")),
        text: value.str_at("text").to_string(),
        image: value
            .get("image")
            .and_then(Value::as_str)
            .map(str::to_string),
        truncated: value.bool_at("truncated", false),
        pages: value
            .get("pages")
            .and_then(Value::as_f64)
            .map(|n| n as usize),
    }
}

fn attachments_of(record: &Value) -> Vec<Attachment> {
    record
        .at("list")
        .as_array()
        .unwrap_or_else(|| panic!("a list of attachments"))
        .iter()
        .map(attachment_of)
        .collect()
}

#[test]
fn extracted_text_is_cleaned_the_same() {
    let records = records();
    let cases = of_kind(&records, "clean");
    assert!(cases.len() >= 40);
    for (record, shown) in cases {
        assert_eq!(
            text::clean_extracted_text(record.str_at("t")),
            record.str_at("o"),
            "{shown}"
        );
    }
}

#[test]
fn readability_and_caps_agree() {
    let records = records();
    let cases = of_kind(&records, "readable");
    assert!(cases.len() >= 30);
    for (record, shown) in cases {
        assert_eq!(
            text::is_readable_text(record.str_at("t"), number_of(record, "min")),
            record.bool_at("o", false),
            "{shown}"
        );
    }
    let cases = of_kind(&records, "cap");
    assert!(cases.len() >= 8);
    for (record, shown) in cases {
        assert_eq!(
            text::cap_text(record.str_at("t")),
            (record.str_at("o").to_string(), record.bool_at("tr", false)),
            "{shown}"
        );
    }
}

#[test]
fn files_are_sniffed_and_decoded_the_same() {
    let records = records();
    let cases = of_kind(&records, "sniff");
    assert!(cases.len() >= 40);
    for (record, shown) in cases {
        let head = bytes_of(record, "head");
        assert_eq!(
            text::sniff_file_type(&head, record.str_at("name"), record.str_at("mime")).as_str(),
            record.str_at("o"),
            "{shown}"
        );
    }
    let cases = of_kind(&records, "decode");
    assert!(cases.len() >= 30);
    for (record, shown) in cases {
        let bytes = bytes_of(record, "b");
        assert_eq!(text::decode_text(&bytes), record.str_at("o"), "{shown}");
    }
}

#[test]
fn word_files_read_the_same() {
    let records = records();
    let cases = of_kind(&records, "docx");
    assert!(cases.len() >= 50);
    for (record, shown) in cases {
        let bytes = bytes_of(record, "b");
        let expected = record.at("o");
        match expected.get("r") {
            Some(want) => {
                let got = match docx::extract(&bytes) {
                    Ok(extracted) => extracted,
                    Err(error) => panic!("{shown}: unexpected {error:?}"),
                };
                let (text, source, truncated) = match got {
                    Extracted::Text {
                        text,
                        source,
                        truncated,
                    } => (text, source.as_str().to_string(), truncated),
                    other => panic!("{shown}: not text: {other:?}"),
                };
                let loose = Loose::Object(vec![
                    ("kind".to_string(), Loose::Str("text".to_string())),
                    ("text".to_string(), Loose::Str(text)),
                    ("source".to_string(), Loose::Str(source)),
                    ("truncated".to_string(), Loose::Bool(truncated)),
                ]);
                assert!(
                    typed_matches(&loose, want),
                    "{shown}\n  got:  {loose:?}\n  want: {want:?}"
                );
            }
            None => {
                let error = match docx::extract(&bytes) {
                    Ok(extracted) => panic!("{shown}: expected an error, got {extracted:?}"),
                    Err(error) => error,
                };
                let want = expected.at("e");
                assert_eq!(error.code.as_str(), want.str_at("code"), "{shown}");
                assert_eq!(error.message, want.str_at("message"), "{shown}");
                assert_eq!(error.retryable, want.bool_at("retryable", false), "{shown}");
            }
        }
    }
}

#[test]
fn whole_files_read_the_same() {
    let records = records();
    let cases = of_kind(&records, "file");
    assert!(cases.len() >= 20);
    for (record, shown) in cases {
        let bytes = bytes_of(record, "b");
        let name = record.str_at("name");
        let mime = record.str_at("mime");
        let min = record
            .get("min")
            .map(|value| value.as_f64().unwrap_or(0.0) as usize);
        let expected = record.at("o");
        match expected.get("r") {
            Some(want) => {
                let got = match entry::extract_resume(&bytes, name, mime, min) {
                    Ok(extracted) => extracted,
                    Err(error) => panic!("{shown}: unexpected {error:?}"),
                };
                let (text, source, truncated) = match got {
                    Extracted::Text {
                        text,
                        source,
                        truncated,
                    } => (text, source.as_str().to_string(), truncated),
                    other => panic!("{shown}: not text: {other:?}"),
                };
                let loose = Loose::Object(vec![
                    ("kind".to_string(), Loose::Str("text".to_string())),
                    ("text".to_string(), Loose::Str(text)),
                    ("source".to_string(), Loose::Str(source)),
                    ("truncated".to_string(), Loose::Bool(truncated)),
                ]);
                assert!(
                    typed_matches(&loose, want),
                    "{shown}\n  got:  {loose:?}\n  want: {want:?}"
                );
            }
            None => {
                let error = match entry::extract_resume(&bytes, name, mime, min) {
                    Ok(extracted) => panic!("{shown}: expected an error, got {extracted:?}"),
                    Err(error) => error,
                };
                let want = expected.at("e");
                assert_eq!(error.code.as_str(), want.str_at("code"), "{shown}");
                assert_eq!(error.message, want.str_at("message"), "{shown}");
                assert_eq!(error.retryable, want.bool_at("retryable", false), "{shown}");
            }
        }
    }
}

#[test]
fn size_limits_and_empty_edges() {
    // JavaScript's `(n / (1024 * 1024)).toFixed(1)` in the size message;
    // the values are what Node answers for those sizes.
    for (size, shown_mb) in [
        (10_485_761usize, "10.0"),
        (11_010_048, "10.5"),
        (12_345_678, "11.8"),
        (10_747_904, "10.3"), // a tenth that lands exactly halfway
    ] {
        let bytes = vec![0u8; size];
        let error = entry::extract_resume(&bytes, "resume.pdf", "", None).unwrap_err();
        assert_eq!(error.code.as_str(), "too_large", "{size}");
        assert!(
            error
                .message
                .starts_with(&format!("That file is {shown_mb} MB")),
            "{size}: {}",
            error.message
        );
        assert!(
            error.message.ends_with(
                "the limit is 10 MB. Export a smaller copy (for example \"Save as PDF\") and try again."
            ),
            "{size}: {}",
            error.message
        );
    }

    // Whitespace is no text at all, whatever the minimum would allow.
    let error = entry::extract_resume(b"  \n\t ", "note.txt", "", Some(0)).unwrap_err();
    assert_eq!(error.code.as_str(), "empty");
    assert_eq!(
        error.message,
        "That file has no text in it. Pick your resume file again."
    );
}

#[test]
fn placeholders_and_clamps_agree() {
    let records = records();
    let cases = of_kind(&records, "placeholder");
    assert!(cases.len() >= 70);
    for (record, shown) in cases {
        assert_eq!(
            parse::is_placeholder(record.str_at("t")),
            record.bool_at("o", false),
            "{shown}"
        );
    }
    let cases = of_kind(&records, "clamp");
    assert!(cases.len() >= 500);
    for (record, shown) in cases {
        assert_eq!(
            parse::clamp_field(record.str_at("key"), record.str_at("t")),
            record.str_at("o"),
            "{shown}"
        );
    }
}

#[test]
fn profile_urls_agree() {
    let records = records();
    let cases = of_kind(&records, "url");
    assert!(cases.len() >= 100);
    for (record, shown) in cases {
        let kind = UrlKind::from_name(record.str_at("kind")).unwrap_or_else(|| panic!("{shown}"));
        assert_eq!(
            parse::normalize_profile_url(record.str_at("t"), kind),
            record.str_at("o"),
            "{shown}"
        );
    }
}

#[test]
fn profiles_are_normalised_the_same() {
    let records = records();
    let cases = of_kind(&records, "normalize");
    assert!(cases.len() >= 100);
    for (record, shown) in cases {
        let input = record.at("in");
        let got = match input.as_object() {
            Some(members) => {
                let members: Vec<(String, Loose)> = members
                    .iter()
                    .map(|(key, value)| (key.clone(), loose_of(value)))
                    .collect();
                parse::normalize_profile(&members)
            }
            // Anything that is not an object is an empty profile.
            None => CandidateProfile::default(),
        };
        assert_profile(&got, record.at("o"), &shown);
    }
}

#[test]
fn model_answers_are_read_the_same() {
    let records = records();
    let cases = of_kind(&records, "extract");
    assert!(cases.len() >= 100);
    for (record, shown) in cases {
        let found = parse::extract_json_object(record.str_at("t"));
        let expected = record.at("o");
        assert_eq!(
            found.truncated,
            expected.bool_at("truncated", false),
            "truncated in {shown}"
        );
        assert_eq!(
            found.empty_object,
            expected.bool_at("emptyObject", false),
            "emptyObject in {shown}"
        );
        match (found.obj, expected.at("obj")) {
            (None, Value::Null) => {}
            (Some(members), typed) => {
                let parts = typed.as_array().unwrap_or_else(|| panic!("{shown}"));
                let pairs = parts
                    .get(1)
                    .and_then(Value::as_array)
                    .unwrap_or_else(|| panic!("{shown}"));
                assert_eq!(members.len(), pairs.len(), "members in {shown}");
                let mut matched = true;
                for ((key, loose), pair) in members.iter().zip(pairs) {
                    let pair = pair.as_array().unwrap_or_else(|| panic!("{shown}"));
                    matched &= pair.first().and_then(Value::as_str) == Some(key.as_str())
                        && pair.get(1).is_some_and(|typed| typed_matches(loose, typed));
                }
                assert!(matched, "obj in {shown}");
            }
            (None, _) => panic!("an object was expected in {shown}"),
        }
    }

    let cases = of_kind(&records, "parse");
    assert!(cases.len() >= 100);
    for (record, shown) in cases {
        let result = parse::parse_resume_response(record.str_at("t"));
        let expected = record.at("o");
        match expected.get("p") {
            Some(profile) => {
                let got = result.unwrap_or_else(|err| panic!("{shown}: {err}"));
                assert_profile(&got, profile, &shown);
            }
            None => {
                let error = result.unwrap_err();
                let expected = expected.at("e");
                assert_eq!(error.code.as_str(), expected.str_at("code"), "{shown}");
                assert_eq!(error.message, expected.str_at("message"), "{shown}");
                assert_eq!(
                    error.retryable,
                    expected.bool_at("retryable", false),
                    "{shown}"
                );
            }
        }
    }
}

#[test]
fn merging_and_redaction_agree() {
    let records = records();
    let cases = of_kind(&records, "count");
    assert!(cases.len() >= 5);
    for (record, shown) in cases {
        assert_eq!(
            parse::count_filled(&profile_of(record.at("p"))),
            number_of(record, "o"),
            "{shown}"
        );
    }

    let cases = of_kind(&records, "merge");
    assert!(cases.len() >= 15);
    for (record, shown) in cases {
        let auto = names(record.at("auto"));
        let merged = parse::merge_imported_profile(
            &profile_of(record.at("cur")),
            &profile_of(record.at("imp")),
            &auto,
        );
        let expected = record.at("o");
        assert_profile(&merged.next, expected.at("next"), &shown);
        assert_eq!(merged.changed, names(expected.at("changed")), "{shown}");
        assert_eq!(merged.filled, names(expected.at("filled")), "{shown}");
    }

    let cases = of_kind(&records, "remove");
    assert!(cases.len() >= 5);
    for (record, shown) in cases {
        let auto = names(record.at("auto"));
        let got = parse::remove_auto_filled(&profile_of(record.at("cur")), &auto);
        assert_profile(&got, record.at("o"), &shown);
    }

    let cases = of_kind(&records, "redact");
    assert!(cases.len() >= 25);
    for (record, shown) in cases {
        assert_eq!(
            parse::redact_for_display(record.str_at("t"), number_of(record, "max")),
            record.str_at("o"),
            "{shown}"
        );
    }
}

#[test]
fn the_model_is_asked_the_same_thing() {
    let records = records();
    let cases = of_kind(&records, "promptText");
    assert!(cases.len() >= 8);
    for (record, shown) in cases {
        assert_eq!(
            prompt::build_text_resume_prompt(record.str_at("text"), record.bool_at("retry", false)),
            record.str_at("o"),
            "{shown}"
        );
    }
    let cases = of_kind(&records, "promptImage");
    assert_eq!(cases.len(), 2);
    for (record, shown) in cases {
        assert_eq!(
            prompt::build_image_resume_prompt(record.bool_at("retry", false)),
            record.str_at("o"),
            "{shown}"
        );
    }
    let cases = of_kind(&records, "promptTranscribe");
    assert!(cases.len() >= 4);
    for (record, shown) in cases {
        assert_eq!(
            prompt::build_transcribe_prompt(number_of(record, "page"), number_of(record, "total")),
            record.str_at("o"),
            "{shown}"
        );
    }
}

#[test]
fn attachments_agree() {
    let records = records();
    let cases = of_kind(&records, "formatBytes");
    assert!(cases.len() >= 20);
    for (record, shown) in cases {
        assert_eq!(
            attachments::format_bytes(record.num_at("n", 0.0) as u64),
            record.str_at("o"),
            "{shown}"
        );
    }

    let cases = of_kind(&records, "capAttachment");
    assert!(cases.len() >= 20);
    for (record, shown) in cases {
        let expected = record.at("o");
        assert_eq!(
            attachments::cap_attachment_text(record.str_at("t"), number_of(record, "max")),
            (
                expected.str_at("text").to_string(),
                expected.bool_at("truncated", false)
            ),
            "{shown}"
        );
    }

    let cases = of_kind(&records, "attachmentBlock");
    assert!(cases.len() >= 10);
    for (record, shown) in cases {
        assert_eq!(
            attachments::attachment_block(&attachment_of(record.at("a"))),
            record.str_at("o"),
            "{shown}"
        );
    }

    let cases = of_kind(&records, "attachmentPrompt");
    assert!(cases.len() >= 60);
    for (record, shown) in cases {
        assert_eq!(
            attachments::build_attachment_prompt(record.str_at("q"), &attachments_of(record)),
            record.str_at("o"),
            "{shown}"
        );
    }

    let cases = of_kind(&records, "firstImage");
    assert!(cases.len() >= 8);
    for (record, shown) in cases {
        let list = attachments_of(record);
        let got = attachments::first_attachment_image(&list);
        assert_eq!(got, record.at("o").as_str(), "{shown}");
    }
}

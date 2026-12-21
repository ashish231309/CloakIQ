//! Reading the Electron app's store file.
//!
//! `fixtures/electron-store.jsonl` holds files written the way `conf` 10.2.0
//! writes them (through `electron-store` 8.2.0), with initialisation vectors
//! that cover every way sixteen random bytes can be read as text.
//! `node scripts/gen-store-fixture.mjs` writes it; this test checks that the
//! Rust store reads each file back to exactly what was written.

use cloakiq_core::catalog::Provider;
use cloakiq_core::crypto::{hex_decode, hex_encode, pbkdf2_sha512};
use cloakiq_core::json;
use cloakiq_core::shortcuts::Action;
use cloakiq_core::store::{self, Data, Mode, StoreError, WindowSize, ELECTRON_STORE_KEY};

const FIXTURE: &str = include_str!("fixtures/electron-store.jsonl");

/// One file as `conf` wrote it.
struct Sealed {
    kind: String,
    iv: Vec<u8>,
    salt: String,
    key: String,
    file: Vec<u8>,
    plain: String,
}

fn records() -> Vec<Sealed> {
    FIXTURE
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let record = json::parse(line).expect("a fixture line is JSON");
            let hex = |name: &str| {
                hex_decode(record.str_at(name))
                    .unwrap_or_else(|err| panic!("{name} is hexadecimal: {err}"))
            };
            Sealed {
                kind: record.str_at("k").to_string(),
                iv: hex("iv"),
                salt: record.str_at("salt").to_string(),
                key: record.str_at("key").to_string(),
                file: hex("file"),
                plain: record.str_at("plain").to_string(),
            }
        })
        .collect()
}

#[test]
fn every_file_is_read_back_to_what_was_written() {
    let mut vectors = 0;
    let mut full = 0;
    for record in records() {
        let label = hex_encode(&record.iv);
        // The salt is the vector read as text, the way Node reads a Buffer.
        assert_eq!(
            String::from_utf8_lossy(&record.iv).as_ref(),
            record.salt.as_str(),
            "vector {label}"
        );
        let derived = pbkdf2_sha512(
            ELECTRON_STORE_KEY.as_bytes(),
            record.salt.as_bytes(),
            10_000,
            32,
        );
        assert_eq!(hex_encode(&derived), record.key, "vector {label}");
        assert_eq!(
            store::decode_electron_store(&record.file, ELECTRON_STORE_KEY).expect("decoded"),
            record.plain,
            "vector {label}"
        );
        let data =
            store::import_electron_store(&record.file, ELECTRON_STORE_KEY).expect("imported");
        let expected = Data::from_json(&json::parse(&record.plain).expect("valid JSON"));
        assert_eq!(data, expected, "vector {label}");
        if record.kind == "full" {
            full += 1;
        } else {
            vectors += 1;
        }
    }
    assert_eq!(vectors, 53, "vectors in the fixture");
    assert_eq!(full, 1, "whole stores in the fixture");
}

#[test]
fn a_whole_store_arrives_with_its_settings_history_and_profile() {
    let record = records()
        .into_iter()
        .find(|record| record.kind == "full")
        .expect("the whole store");
    let data = store::import_electron_store(&record.file, ELECTRON_STORE_KEY).expect("imported");

    let settings = &data.settings;
    assert_eq!(settings.active_provider, "gemini");
    // The model the Electron app used to default to is not one Gemini has.
    assert_eq!(settings.active_model, "gemini-3.6-flash");
    assert_eq!(settings.api_key(Provider::Gemini), "AIza-test");
    assert_eq!(settings.api_key(Provider::OpenAi), "");
    assert_eq!(settings.api_key(Provider::Anthropic), "sk-ant-test");
    assert_eq!(settings.disabled_providers, ["grok"]);
    assert_eq!(settings.deepgram_api_key, "dg-test");
    assert_eq!(settings.deepgram_language, "multi");
    assert_eq!(settings.custom_instructions, "Be concise.");
    assert!(!settings.auto_switch_provider);
    assert!(!settings.auto_scroll);
    assert!(!settings.hedge_answers);
    assert!(settings.auto_ai);
    assert!(settings.auto_jump_answers);
    assert!(settings.auto_start_meetings);
    assert!(settings.detector_log);
    assert!((settings.opacity - 0.8).abs() < 1e-9);
    assert_eq!(settings.answer_font_size, 20);
    assert_eq!(
        settings.model_speed.get("gemini:gemini-3.6-flash"),
        Some(&412.5)
    );
    assert_eq!(
        settings.model_speed_at.get("gemini:gemini-3.6-flash"),
        Some(&1_796_293_800_000.0)
    );
    assert_eq!(settings.model_chosen.get("gemini"), Some(&true));

    assert_eq!(data.history.len(), 1);
    let session = &data.history[0];
    assert_eq!(session.id, "session-1");
    assert_eq!(session.mode, Some(Mode::Call));
    assert_eq!(session.interview_type, "live-interview");
    assert_eq!(session.features_used, ["ai-answer", "chat"]);
    assert_eq!(session.duration_seconds, Some(95.0));
    assert_eq!(session.transcript.len(), 2);
    assert_eq!(session.transcript[1].text, "and why not");
    assert_eq!(session.notes.as_deref(), Some("## Summary\nA short call."));
    assert_eq!(session.qa_history.len(), 1);
    let pair = &session.qa_history[0];
    assert_eq!(pair.question, "Why Rust?");
    assert_eq!(pair.vote.as_deref(), Some("up"));
    assert_eq!(pair.marked, Some(true));
    let latency = pair.latency.as_ref().expect("the timing of the answer");
    assert!(latency.fallback);
    assert!(!latency.hedged);
    assert_eq!(latency.reason, "quota");
    assert_eq!(latency.first_token_ms, Some(410.0));
    assert_eq!(latency.done_at, None);
    assert_eq!(latency.detect_to_request_ms, 12.0);

    let profile = data.saved_profile.as_ref().expect("the saved profile");
    assert_eq!(profile.full_name, "Ada Lovelace");
    assert_eq!(profile.github, "github.com/adalovelace");

    assert_eq!(
        data.shortcuts.get(Action::Solve),
        "CommandOrControl+Shift+A"
    );
    assert_eq!(
        data.shortcuts.get(Action::CaptureAndSolve),
        "CommandOrControl+E"
    );
    assert_eq!(
        data.window_size,
        Some(WindowSize {
            width: 820,
            height: 640
        })
    );
}

#[test]
fn a_file_that_is_not_an_electron_store_is_refused() {
    let record = records()
        .into_iter()
        .find(|record| record.kind == "full")
        .expect("the whole store");
    // Another key does not open it.
    assert!(store::import_electron_store(&record.file, "not-the-key").is_err());
    // Neither does a file cut short, or one whose ciphertext is gone.
    assert!(matches!(
        store::import_electron_store(&record.file[..10], ELECTRON_STORE_KEY),
        Err(StoreError::Electron(_)) | Err(StoreError::Json(_))
    ));
    assert!(matches!(
        store::import_electron_store(&record.file[..17], ELECTRON_STORE_KEY),
        Err(StoreError::Electron(_))
    ));
}

//! The Rust key tests against the TypeScript.
//!
//! `fixtures/keys-parity.jsonl` holds what `testApiKey` in
//! `src/pages/ApiSetupPage.tsx` produced for a fixed set of answers.
//! `node scripts/gen-keys-fixture.mjs` writes it; this test checks that the
//! Rust code makes the same request and gives the same answer for every
//! record in it.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::time::Duration;

use cloakiq_core::catalog::Provider;
use cloakiq_core::json::{self, Value};
use cloakiq_core::keys::{self, KeyStatus, KeyTarget};
use cloakiq_core::provider::{display, Http, HttpRequest, Response, TransportError};

const FIXTURE: &str = include_str!("fixtures/keys-parity.jsonl");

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

/// An answer that comes all at once, as the two proxied providers' does.
struct Answer {
    status: u16,
    body: Vec<u8>,
}

impl Response for Answer {
    fn status(&self) -> u16 {
        self.status
    }

    fn status_text(&self) -> &str {
        ""
    }

    fn read(&mut self, on_chunk: &mut dyn FnMut(&[u8]) -> bool) -> Result<(), TransportError> {
        if on_chunk(&self.body) {
            Ok(())
        } else {
            Err(TransportError::Aborted(String::from(
                "The operation was aborted",
            )))
        }
    }
}

/// The network of one record: what a provider answers, or nothing at all.
struct Network {
    status: u16,
    body: String,
    down: bool,
    requests: RefCell<Vec<HttpRequest>>,
}

impl Http for Network {
    fn send(&self, request: &HttpRequest) -> Result<Box<dyn Response>, TransportError> {
        self.requests.borrow_mut().push(request.clone());
        if self.down {
            return Err(TransportError::Failed(String::from("Failed to fetch")));
        }
        Ok(Box::new(Answer {
            status: self.status,
            body: self.body.clone().into_bytes(),
        }))
    }
}

fn headers_of(request: &HttpRequest) -> Vec<(String, String)> {
    let mut headers: Vec<(String, String)> = request
        .headers
        .iter()
        .map(|(name, value)| (name.to_ascii_lowercase(), value.clone()))
        .collect();
    headers.sort();
    headers
}

fn wanted_headers(value: &Value) -> Vec<(String, String)> {
    let mut headers: Vec<(String, String)> = value
        .as_object()
        .unwrap_or_default()
        .iter()
        .map(|(name, value)| {
            (
                name.to_ascii_lowercase(),
                value.as_str().unwrap_or_default().to_string(),
            )
        })
        .collect();
    headers.sort();
    headers
}

fn target_of(record: &Value) -> Option<KeyTarget> {
    KeyTarget::from_id(record.str_at("p"))
}

#[test]
fn every_test_makes_the_same_request_and_gives_the_same_answer() {
    let records = records();
    assert!(records.len() >= 300, "only {} records", records.len());
    for record in &records {
        let shown = record.to_json();
        let provider = record.str_at("p");
        let network = Network {
            status: record.num_at("status", 0.0) as u16,
            body: record.str_at("body").to_string(),
            down: record.bool_at("network", false),
            requests: RefCell::new(Vec::new()),
        };
        let verdict = keys::test_api_key(
            &network,
            provider,
            record.str_at("key"),
            record.at("model").as_str(),
        );

        // What the user is told.
        let out = record.at("out");
        let status = match out.str_at("status") {
            "valid" => KeyStatus::Valid,
            "invalid" => KeyStatus::Invalid,
            other => panic!("a status of {other:?} in {shown}"),
        };
        assert_eq!(verdict.status, status, "{shown}");
        if network.down {
            // What a network that fails says is the app's own wording: the
            // TypeScript shows what the browser or Node said, which is
            // "Failed to fetch" or a DNS error. The status is the same.
            assert!(
                verdict.message.contains("could not be reached"),
                "{}: {shown}",
                verdict.message
            );
        } else {
            // The page's message is not always text (a provider that
            // answers with a number gets a number); it is shown as text.
            assert_eq!(verdict.message, display(out.at("message")), "{shown}");
        }

        // What was sent.
        let requests = network.requests.borrow();
        let request = record.at("req");
        if request.is_null() {
            assert!(requests.is_empty(), "no request was to be made: {shown}");
            continue;
        }
        assert_eq!(requests.len(), 1, "{shown}");
        let sent = &requests[0];
        let target = target_of(record).unwrap_or_else(|| panic!("a known provider in {shown}"));
        match request.str_at("via") {
            "fetch" => {
                assert_eq!(sent.method, request.str_at("method"), "{shown}");
                assert_eq!(sent.url, request.str_at("url"), "{shown}");
                assert_eq!(
                    headers_of(sent),
                    wanted_headers(request.at("headers")),
                    "{shown}"
                );
                if let Some(bytes) = request.at("bodyBytes").as_array() {
                    let wanted: Vec<u8> = bytes
                        .iter()
                        .map(|byte| byte.as_f64().unwrap_or(-1.0) as u8)
                        .collect();
                    assert_eq!(sent.body, wanted, "{shown}");
                } else {
                    assert_eq!(sent.body, request.str_at("body").as_bytes(), "{shown}");
                }
                // The time the page gives a test it makes itself.
                assert_eq!(
                    target.timeout(),
                    Duration::from_millis(record.num_at("timeout", 0.0) as u64),
                    "{shown}"
                );
            }
            // The two the page reaches through the Electron main process:
            // what the proxy is given, and what the proxy then sends.
            "nvidia" => {
                assert_eq!(sent.method, "GET", "{shown}");
                assert_eq!(sent.url, keys::NVIDIA_MODELS_URL, "{shown}");
                assert_eq!(
                    headers_of(sent),
                    vec![(
                        "authorization".to_string(),
                        format!("Bearer {}", request.str_at("key"))
                    )],
                    "{shown}"
                );
                assert!(sent.body.is_empty(), "{shown}");
                assert_eq!(target.timeout(), keys::NVIDIA_TIMEOUT, "{shown}");
            }
            "huggingface" => {
                assert_eq!(sent.method, "GET", "{shown}");
                assert_eq!(sent.url, keys::HUGGINGFACE_MODELS_URL, "{shown}");
                assert_eq!(
                    headers_of(sent),
                    vec![(
                        "authorization".to_string(),
                        format!("Bearer {}", request.str_at("key"))
                    )],
                    "{shown}"
                );
                assert!(sent.body.is_empty(), "{shown}");
                assert_eq!(target.timeout(), keys::HUGGINGFACE_TIMEOUT, "{shown}");
            }
            "anthropic" => {
                assert_eq!(sent.method, "POST", "{shown}");
                assert_eq!(sent.url, keys::ANTHROPIC_URL, "{shown}");
                assert_eq!(
                    headers_of(sent),
                    vec![
                        ("anthropic-version".to_string(), "2023-06-01".to_string()),
                        ("content-type".to_string(), "application/json".to_string()),
                        ("x-api-key".to_string(), request.str_at("key").to_string()),
                    ],
                    "{shown}"
                );
                assert_eq!(sent.body, request.str_at("body").as_bytes(), "{shown}");
                assert_eq!(target.timeout(), keys::ANTHROPIC_TIMEOUT, "{shown}");
            }
            "requesty" | "cohere" => {
                let (url, timeout) = match request.str_at("via") {
                    "requesty" => (keys::REQUESTY_URL, keys::REQUESTY_TIMEOUT),
                    _ => (keys::COHERE_URL, keys::COHERE_TIMEOUT),
                };
                assert_eq!(sent.method, "POST", "{shown}");
                assert_eq!(sent.url, url, "{shown}");
                assert_eq!(
                    headers_of(sent),
                    vec![
                        (
                            "authorization".to_string(),
                            format!("Bearer {}", request.str_at("key"))
                        ),
                        ("content-type".to_string(), "application/json".to_string()),
                    ],
                    "{shown}"
                );
                assert_eq!(sent.body, request.str_at("body").as_bytes(), "{shown}");
                assert_eq!(target.timeout(), timeout, "{shown}");
            }
            other => panic!("a request through {other:?} in {shown}"),
        }
    }
}

#[test]
fn the_fixture_tries_every_key_in_every_way() {
    let records = records();
    let mut seen: BTreeMap<&str, (usize, usize, usize, usize)> = BTreeMap::new();
    for record in &records {
        let counts = seen.entry(record.str_at("p")).or_default();
        counts.0 += 1;
        if record.at("out").str_at("status") == "valid" {
            counts.1 += 1;
        }
        if record.at("req").is_null() {
            counts.2 += 1;
        }
        if record.bool_at("network", false) {
            counts.3 += 1;
        }
    }
    for target in KeyTarget::ALL {
        let (tests, valid, without, down) = seen.get(target.id()).copied().unwrap_or_default();
        assert!(tests >= 20, "{}: {tests} tests", target.id());
        assert!(valid >= 4, "{}: {valid} valid", target.id());
        assert!(down >= 1, "{}: no test without a network", target.id());
        // A key that is not entered is not sent: the fixture tries that
        // with the speech key and with a Gemini key.
        if matches!(
            target,
            KeyTarget::Deepgram | KeyTarget::Ai(Provider::Gemini)
        ) {
            assert!(
                without >= 5,
                "{}: {without} tests with no request",
                target.id()
            );
        } else {
            assert_eq!(without, 0, "{}: a test made no request", target.id());
        }
    }
    // The keys that are not entered and the providers that are not known.
    let nothing: Vec<&str> = records
        .iter()
        .filter(|record| record.at("req").is_null())
        .map(|record| record.at("out").str_at("message"))
        .collect();
    assert_eq!(
        nothing
            .iter()
            .filter(|out| **out == "Enter an API key first")
            .count(),
        12
    );
    assert_eq!(
        nothing
            .iter()
            .filter(|out| **out == "Unknown provider")
            .count(),
        8
    );
    assert_eq!(nothing.len(), 20);
    // The proxies are reached too.
    assert!(records
        .iter()
        .any(|record| record.at("req").str_at("via") == "nvidia"));
    assert!(records
        .iter()
        .any(|record| record.at("req").str_at("via") == "anthropic"));
}

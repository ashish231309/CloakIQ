//! The Rust provider clients and fallback chain against the TypeScript.
//!
//! `fixtures/ai-stream-parity.jsonl` holds what `src/lib/ai/` sent, read and
//! reported for a fixed set of answers, refusals, screenshots and failures.
//! `node scripts/gen-ai-stream-fixture.mjs` writes it; this test replays
//! every scenario through the Rust code with the network replaced by the
//! recorded responses and checks that the same requests are sent and the
//! same text, switches and error come back.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};

use cloakiq_core::ai::{self, ApiKeys, Attempt, FallbackEvent, Health, ModelSpeed, ModelSpeedAt};
use cloakiq_core::catalog::Provider;
use cloakiq_core::chain::{stream_with_fallback, ChainError, ChainRequest};
use cloakiq_core::json::{self, Value};
use cloakiq_core::keys::{GEMINI_MODELS_URL, NVIDIA_MODELS_URL};
use cloakiq_core::provider::{
    self, AnswerRequest, Cancel, Http, HttpRequest, Message, ReasoningEffort, Response, Role,
    TransportError,
};

const FIXTURE: &str = include_str!("fixtures/ai-stream-parity.jsonl");

/// The instant the fixture was written at: 3 December 2026, 10:30 UTC.
const NOW: f64 = 1_796_293_800_000.0;

/// The models listings both apps are handed when a 404/410 answer asks for
/// another model — answered out of band in the generator's stubs and in
/// `Replay` below, so the recorded queue is untouched. Byte-identical on
/// both sides.
const NVIDIA_LISTING: &str = "{\"object\":\"list\",\"data\":[{\"id\":\"google/gemma-4-31b-it\"},{\"id\":\"z-ai/glm-5.3-flash\"},{\"id\":\"nvidia/nemotron-3.5-lightning-30b-a3b\"},{\"id\":\"nvidia/nv-embed-v1\"}]}";
const GEMINI_LISTING: &str = "{\"models\":[{\"name\":\"models/gemini-3.6-flash\"},{\"name\":\"models/gemini-3.8-flash\"},{\"name\":\"models/embedding-001\"},{\"name\":\"models/gemini-3.1-flash-lite\"}]}";

/// The least number of scenarios the fixture must hold, and the least
/// number for each provider, so a truncated file cannot pass.
const LEAST: usize = 440;
const LEAST_PER_PROVIDER: usize = 40;

// --- The network, replaced by the recording ----------------------------------

/// An error the stubbed network threw.
struct Thrown {
    name: Option<String>,
    message: String,
}

impl Thrown {
    fn error(&self) -> TransportError {
        match self.name.as_deref() {
            Some("AbortError") | Some("TimeoutError") => {
                TransportError::Aborted(self.message.clone())
            }
            _ => TransportError::Failed(self.message.clone()),
        }
    }
}

/// One recorded answer.
struct Spec {
    status: u16,
    status_text: String,
    body: Vec<u8>,
    cuts: Option<Vec<usize>>,
    fail_after: Option<usize>,
    thrown: Option<Thrown>,
}

impl Spec {
    fn from_json(value: &Value) -> Spec {
        let thrown = value
            .get("throw")
            .filter(|value| !value.is_null())
            .map(|value| Thrown {
                name: value
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                message: value.str_at("message").to_string(),
            });
        Spec {
            status: value.num_at("status", 0.0) as u16,
            status_text: value.str_at("statusText").to_string(),
            body: value.str_at("body").as_bytes().to_vec(),
            cuts: value.get("cuts").and_then(Value::as_array).map(|cuts| {
                cuts.iter()
                    .filter_map(Value::as_f64)
                    .map(|cut| cut as usize)
                    .collect()
            }),
            fail_after: value
                .get("failAfter")
                .and_then(Value::as_f64)
                .map(|after| after as usize),
            thrown,
        }
    }

    /// The body in the pieces it was handed over in.
    fn pieces(&self) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        let mut at = 0;
        for &cut in self.cuts.as_deref().unwrap_or(&[]) {
            if cut > at && cut < self.body.len() {
                out.push(self.body[at..cut].to_vec());
                at = cut;
            }
        }
        if at < self.body.len() || out.is_empty() {
            out.push(self.body[at..].to_vec());
        }
        out
    }
}

/// An answer that hands its body over piece by piece and, when the
/// recording says so, fails part of the way through.
struct Recorded {
    status: u16,
    status_text: String,
    pieces: Vec<Vec<u8>>,
    fail_after: Option<usize>,
    thrown: Option<Thrown>,
}

impl Response for Recorded {
    fn status(&self) -> u16 {
        self.status
    }

    fn status_text(&self) -> &str {
        &self.status_text
    }

    fn read(&mut self, on_chunk: &mut dyn FnMut(&[u8]) -> bool) -> Result<(), TransportError> {
        let mut index = 0;
        loop {
            if let (Some(after), Some(thrown)) = (self.fail_after, &self.thrown) {
                if index >= after {
                    return Err(thrown.error());
                }
            }
            if index >= self.pieces.len() {
                return Ok(());
            }
            if !on_chunk(&self.pieces[index]) {
                return Ok(());
            }
            index += 1;
        }
    }
}

/// The recorded answers, handed out in the order they were received.
struct Replay {
    responses: RefCell<VecDeque<Spec>>,
    requests: RefCell<Vec<HttpRequest>>,
}

impl Http for Replay {
    fn send(&self, request: &HttpRequest) -> Result<Box<dyn Response>, TransportError> {
        self.requests.borrow_mut().push(request.clone());
        // The models listings a 404/410 answer asks for come from the fixed
        // listings above, not from the recorded queue.
        if request.url == NVIDIA_MODELS_URL {
            return Ok(Box::new(Recorded {
                status: 200,
                status_text: "OK".to_string(),
                pieces: vec![NVIDIA_LISTING.as_bytes().to_vec()],
                fail_after: None,
                thrown: None,
            }));
        }
        if request.url == GEMINI_MODELS_URL {
            return Ok(Box::new(Recorded {
                status: 200,
                status_text: "OK".to_string(),
                pieces: vec![GEMINI_LISTING.as_bytes().to_vec()],
                fail_after: None,
                thrown: None,
            }));
        }
        let spec = self
            .responses
            .borrow_mut()
            .pop_front()
            .unwrap_or_else(|| panic!("the fixture has no response left for {}", request.url));
        // The two providers the Electron app calls through its main process
        // answer with the whole body at once, and a failure is a failure of
        // the call itself.
        let proxied = request.url == provider::NVIDIA_URL
            || request.url == provider::ANTHROPIC_URL
            || request.url == provider::REQUESTY_URL
            || request.url == provider::COHERE_URL
            || request.url == provider::HUGGINGFACE_URL;
        if proxied {
            if let Some(thrown) = spec.thrown {
                return Err(thrown.error());
            }
            return Ok(Box::new(Recorded {
                status: spec.status,
                status_text: spec.status_text,
                pieces: vec![spec.body],
                fail_after: None,
                thrown: None,
            }));
        }
        if spec.fail_after.is_none() {
            if let Some(thrown) = spec.thrown {
                return Err(thrown.error());
            }
        }
        let pieces = spec.pieces();
        Ok(Box::new(Recorded {
            status: spec.status,
            status_text: spec.status_text,
            pieces,
            fail_after: spec.fail_after,
            thrown: spec.thrown,
        }))
    }
}

// --- What the fixture recorded, and what the Rust code does ------------------

/// The failure the caller saw: the message, the status and whether it was
/// an abort.
type SeenError = (String, Option<u16>, bool);

/// A switch to another provider, as the fixture and the Rust code show it:
/// from, to, why, the failure that caused it and its status.
type ShownFallback<'a> = (&'a str, &'a str, &'a str, Option<&'a str>, Option<u16>);

struct Outcome {
    requests: Vec<HttpRequest>,
    attempts: Vec<Attempt>,
    fallbacks: Vec<FallbackEvent>,
    chunks: Vec<String>,
    error: Option<SeenError>,
}

fn provider(name: &str) -> Provider {
    Provider::from_name(name).unwrap_or_else(|| panic!("{name} is not a provider"))
}

fn keys(value: &Value) -> ApiKeys {
    let mut map = ApiKeys::new();
    for (name, key) in value.as_object().unwrap_or_default() {
        if let (Some(provider), Some(key)) = (Provider::from_name(name), key.as_str()) {
            map.insert(provider, key.to_string());
        }
    }
    map
}

fn numbers(value: Option<&Value>) -> Option<BTreeMap<String, f64>> {
    let value = value.filter(|value| !value.is_null())?;
    let mut map = BTreeMap::new();
    for (key, entry) in value.as_object()? {
        if let Some(number) = entry.as_f64() {
            map.insert(key.clone(), number);
        }
    }
    Some(map)
}

fn header<'a>(request: &'a HttpRequest, name: &str) -> &'a str {
    request
        .headers
        .iter()
        .find(|(key, _)| key == name)
        .map_or("", |(_, value)| value.as_str())
}

/// A request in one line: where it went, what was sent with it and the
/// body. The two proxied providers are shown with the key the proxy is
/// given, the way the fixture records them.
fn shown_request(request: &HttpRequest) -> String {
    if request.url == NVIDIA_MODELS_URL {
        return format!(
            "nvidia-list {} {}",
            request.method,
            header(request, "Authorization")
        );
    }
    let via = if request.url == provider::NVIDIA_URL
        || request.url == provider::REQUESTY_URL
        || request.url == provider::COHERE_URL
        || request.url == provider::HUGGINGFACE_URL
    {
        return format!(
            "{} {} {} {}",
            if request.url == provider::NVIDIA_URL {
                "nvidia"
            } else if request.url == provider::REQUESTY_URL {
                "requesty"
            } else if request.url == provider::COHERE_URL {
                "cohere"
            } else {
                "huggingface"
            },
            header(request, "Authorization"),
            header(request, "Content-Type"),
            String::from_utf8_lossy(&request.body)
        );
    } else if request.url == provider::ANTHROPIC_URL {
        return format!(
            "anthropic {} {} {}",
            header(request, "x-api-key"),
            header(request, "anthropic-version"),
            String::from_utf8_lossy(&request.body)
        );
    } else {
        "fetch"
    };
    let headers = Value::Object(
        request
            .headers
            .iter()
            .map(|(name, value)| (name.clone(), Value::from(value.as_str())))
            .collect(),
    );
    format!(
        "{via} {} {} {} {}",
        request.method,
        request.url,
        headers.to_json(),
        String::from_utf8_lossy(&request.body)
    )
}

fn expected_request(record: &Value) -> String {
    match record.str_at("via") {
        "nvidia" | "requesty" | "cohere" | "huggingface" => {
            let via = record.str_at("via");
            let key = record
                .get("key")
                .and_then(Value::as_str)
                .unwrap_or("undefined");
            format!(
                "{via} Bearer {key} application/json {}",
                record.str_at("body")
            )
        }
        "nvidia-list" => {
            let key = record
                .get("key")
                .and_then(Value::as_str)
                .unwrap_or("undefined");
            format!("nvidia-list {} Bearer {}", record.str_at("method"), key)
        }
        "anthropic" => {
            let key = record
                .get("key")
                .and_then(Value::as_str)
                .unwrap_or("undefined");
            format!("anthropic {key} 2023-06-01 {}", record.str_at("body"))
        }
        _ => format!(
            "fetch {} {} {} {}",
            record.str_at("method"),
            record.str_at("url"),
            record.at("headers").to_json(),
            record.str_at("body")
        ),
    }
}

fn expected_error(value: &Value) -> Option<SeenError> {
    (!value.is_null()).then(|| {
        (
            value.str_at("message").to_string(),
            value
                .get("status")
                .and_then(Value::as_f64)
                .map(|status| status as u16),
            value.bool_at("aborted", false),
        )
    })
}

fn run_with_health(record: &Value, health: &mut Health) -> Outcome {
    let primary = provider(record.str_at("primary"));
    let messages = record
        .get("messages")
        .and_then(Value::as_array)
        .unwrap_or_default()
        .iter()
        .map(|message| Message {
            role: Role::from_name(message.str_at("role")).unwrap_or(Role::User),
            content: message.str_at("content").to_string(),
        })
        .collect();
    let answer = AnswerRequest {
        prompt: record.str_at("prompt").to_string(),
        messages,
        model: record.str_at("model").to_string(),
        api_key: None,
        max_tokens: record
            .get("maxTokens")
            .and_then(Value::as_f64)
            .map(|tokens| tokens as u32),
        base64_image: record
            .get("image")
            .and_then(Value::as_str)
            .map(str::to_string),
        mime_type: record
            .get("mimeType")
            .and_then(Value::as_str)
            .map(str::to_string),
        reasoning_effort: record
            .get("reasoningEffort")
            .and_then(Value::as_str)
            .and_then(ReasoningEffort::from_name),
    };
    let keys = keys(record.at("keys"));
    let speed: Option<ModelSpeed> = numbers(record.get("speed"));
    let speed_at: Option<ModelSpeedAt> = numbers(record.get("at"));
    let replay = Replay {
        responses: RefCell::new(
            record
                .at("responses")
                .as_array()
                .unwrap_or_default()
                .iter()
                .map(Spec::from_json)
                .collect(),
        ),
        requests: RefCell::new(Vec::new()),
    };
    let request = ChainRequest {
        primary,
        answer: &answer,
        keys: &keys,
        enabled: record.bool_at("enabled", true),
        speed: speed.as_ref(),
        speed_at: speed_at.as_ref(),
        now: NOW,
        cancel: if record.bool_at("cancel", false) {
            Cancel::cancelled()
        } else {
            Cancel::new()
        },
    };

    let mut attempts = Vec::new();
    let mut fallbacks = Vec::new();
    let mut chunks = Vec::new();
    let result = stream_with_fallback(
        &replay,
        &request,
        health,
        &mut |attempt| attempts.push(attempt.clone()),
        &mut |event| fallbacks.push(event.clone()),
        &mut |text| {
            chunks.push(text.to_string());
            true
        },
    );
    let error = match result {
        Ok(()) => None,
        Err(ChainError::AllFailed(message)) => Some((message, None, false)),
        Err(ChainError::Stopped(error)) => Some((error.message, error.status, error.aborted)),
    };
    Outcome {
        requests: replay.requests.into_inner(),
        attempts,
        fallbacks,
        chunks,
        error,
    }
}

/// The memory of failures the scenario starts with.
fn prepared_health(record: &Value) -> Health {
    let mut health = Health::new();
    for mark in record.at("sick").as_array().unwrap_or_default() {
        health.mark_unhealthy(
            provider(mark.str_at("p")),
            &ai::failure_fingerprint(mark.str_at("key"), mark.str_at("model")),
            mark.num_at("at", 0.0),
        );
    }
    health
}

fn run(record: &Value) -> Outcome {
    run_with_health(record, &mut prepared_health(record))
}

/// One difference between the recording and the Rust code.
struct Check {
    line: usize,
    name: String,
    part: &'static str,
    expected: String,
    got: String,
}

fn same<T: PartialEq + std::fmt::Debug>(
    line: usize,
    name: &str,
    part: &'static str,
    expected: T,
    got: T,
) -> Option<Check> {
    (expected != got).then(|| Check {
        line,
        name: name.to_string(),
        part,
        expected: format!("{expected:?}"),
        got: format!("{got:?}"),
    })
}

fn check_record(line: usize, record: &Value) -> Option<Check> {
    let name = record.str_at("name");
    let outcome = run(record);

    let expected: Vec<String> = record
        .at("requests")
        .as_array()
        .unwrap_or_default()
        .iter()
        .map(expected_request)
        .collect();
    let got: Vec<String> = outcome.requests.iter().map(shown_request).collect();
    if let Some(check) = same(line, name, "requests", expected, got) {
        return Some(check);
    }

    let expected: Vec<(&str, &str, f64)> = record
        .at("attempts")
        .as_array()
        .unwrap_or_default()
        .iter()
        .map(|attempt| {
            (
                attempt.str_at("provider"),
                attempt.str_at("model"),
                attempt.num_at("attempt", -1.0),
            )
        })
        .collect();
    let got: Vec<(&str, &str, f64)> = outcome
        .attempts
        .iter()
        .map(|attempt| {
            (
                attempt.provider.name(),
                attempt.model.as_str(),
                attempt.attempt as f64,
            )
        })
        .collect();
    if let Some(check) = same(line, name, "attempts", expected, got) {
        return Some(check);
    }

    let expected: Vec<ShownFallback<'_>> = record
        .at("fallbacks")
        .as_array()
        .unwrap_or_default()
        .iter()
        .map(|event| {
            (
                event.str_at("from"),
                event.str_at("to"),
                event.str_at("reason"),
                event.get("message").and_then(Value::as_str),
                event
                    .get("status")
                    .and_then(Value::as_f64)
                    .map(|status| status as u16),
            )
        })
        .collect();
    let got: Vec<ShownFallback<'_>> = outcome
        .fallbacks
        .iter()
        .map(|event| {
            (
                event.from.name(),
                event.to.name(),
                event.reason.name(),
                event.message.as_deref(),
                event.status,
            )
        })
        .collect();
    if let Some(check) = same(line, name, "fallbacks", expected, got) {
        return Some(check);
    }

    let expected: Vec<&str> = record
        .at("chunks")
        .as_array()
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let got: Vec<&str> = outcome.chunks.iter().map(String::as_str).collect();
    if let Some(check) = same(line, name, "chunks", expected, got) {
        return Some(check);
    }

    same(
        line,
        name,
        "error",
        expected_error(record.at("error")),
        outcome.error,
    )
}

fn records() -> Vec<(usize, Value)> {
    FIXTURE
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(index, line)| {
            let record =
                json::parse(line).unwrap_or_else(|error| panic!("line {}: {error}", index + 1));
            assert_eq!(
                record.str_at("k"),
                "stream",
                "line {} is not a stream record",
                index + 1
            );
            (index + 1, record)
        })
        .collect()
}

#[test]
fn the_rust_providers_send_and_read_what_the_typescript_did() {
    let records = records();
    let mut per_provider: BTreeMap<String, usize> = BTreeMap::new();
    let mut checks = Vec::new();
    for (line, record) in &records {
        *per_provider
            .entry(record.str_at("primary").to_string())
            .or_default() += 1;
        if let Some(check) = check_record(*line, record) {
            checks.push(check);
        }
    }

    assert!(
        records.len() >= LEAST,
        "the fixture holds {} scenarios, at least {LEAST} were expected",
        records.len()
    );
    for provider in Provider::ALL {
        let count = per_provider.get(provider.name()).copied().unwrap_or(0);
        assert!(
            count >= LEAST_PER_PROVIDER,
            "the fixture holds {count} scenarios for {}, at least {LEAST_PER_PROVIDER} were expected",
            provider.name()
        );
    }

    if !checks.is_empty() {
        let shown: Vec<String> = checks
            .iter()
            .take(20)
            .map(|check| {
                format!(
                    "line {}: {} — {}\n  expected {}\n  got      {}",
                    check.line, check.name, check.part, check.expected, check.got
                )
            })
            .collect();
        panic!(
            "{} of {} records differ:\n{}",
            checks.len(),
            records.len(),
            shown.join("\n")
        );
    }
}

/// A failure that will still be wrong in ten minutes (a bad key, no access,
/// a model that is gone) is remembered for the next answer; nothing else
/// changes what was remembered before.
#[test]
fn only_a_sticky_failure_is_remembered() {
    let mut seen = 0;
    for (line, record) in records() {
        let keys = keys(record.at("keys"));
        let before = prepared_health(&record);
        let mut health = before.clone();
        let outcome = run_with_health(&record, &mut health);
        for (index, event) in outcome.fallbacks.iter().enumerate() {
            let Some(status) = event.status else { continue };
            let key = keys.get(&event.from).map_or("", String::as_str);
            let model = &outcome.attempts[index].model;
            let fingerprint = ai::failure_fingerprint(key, model);
            let was = before.clone().is_unhealthy(event.from, &fingerprint, NOW);
            let now = health.is_unhealthy(event.from, &fingerprint, NOW);
            assert_eq!(
                now,
                was || ai::is_sticky_status(Some(status)),
                "line {line}: {} after a {status}",
                event.from.name()
            );
            seen += 1;
        }
    }
    assert!(seen >= 5, "only {seen} failures were checked");
}

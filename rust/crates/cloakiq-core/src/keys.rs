//! Testing an API key.
//!
//! Ported from `testApiKey` in `src/pages/ApiSetupPage.tsx`, with the five
//! tests that the Electron app sends through its main process (NVIDIA, Requesty, Cohere, Hugging Face and
//! Anthropic, which a browser may not call directly) made directly, as the
//! proxies in `electron/ipc.ts` make them.
//!
//! Every test is a request that costs nothing or next to nothing: a
//! one-token answer, or a listing of what the key may use. The key is only
//! ever sent to the provider it belongs to.

use std::sync::mpsc::{channel, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use crate::catalog::Provider;
use crate::json::{self, Value};
use crate::provider::{
    display, header, is_ok, read_all, transport_error, truthy, Cancel, Http, HttpRequest,
    ProviderError,
};
use crate::text;

/// How long a test that the Electron page makes itself may take.
pub const TIMEOUT: Duration = Duration::from_secs(10);
/// How long the NVIDIA test may take.
pub const NVIDIA_TIMEOUT: Duration = Duration::from_secs(15);
/// How long the Anthropic test may take.
pub const ANTHROPIC_TIMEOUT: Duration = Duration::from_secs(30);
/// How long the Requesty test may take: its Electron proxy's limit.
pub const REQUESTY_TIMEOUT: Duration = Duration::from_secs(30);
/// How long the Cohere test may take: its Electron proxy's limit.
pub const COHERE_TIMEOUT: Duration = Duration::from_secs(30);
/// How long the Hugging Face listing test may take (its proxy's limit).
pub const HUGGINGFACE_TIMEOUT: Duration = Duration::from_secs(15);

/// Where the speech key is tried.
pub const DEEPGRAM_URL: &str = "https://api.deepgram.com/v1/listen?model=nova-2";
/// Where a Gemini key is tried: the models listing itself, which needs
/// no particular model to exist.
pub const GEMINI_MODELS_URL: &str = "https://generativelanguage.googleapis.com/v1beta/models";
pub const GROQ_URL: &str = "https://api.groq.com/openai/v1/chat/completions";
pub const OPENROUTER_KEY_URL: &str = "https://openrouter.ai/api/v1/auth/key";
pub const NVIDIA_MODELS_URL: &str = "https://integrate.api.nvidia.com/v1/models";
pub const OPENAI_URL: &str = "https://api.openai.com/v1/chat/completions";
pub const ANTHROPIC_URL: &str = "https://api.anthropic.com/v1/messages";
pub const GROK_URL: &str = "https://api.x.ai/v1/chat/completions";
pub const REQUESTY_URL: &str = "https://router.requesty.ai/v1/chat/completions";
pub const COHERE_URL: &str = "https://api.cohere.ai/compatibility/v1/chat/completions";
/// Where a Hugging Face token is tried: the router's model listing,
/// which needs no inference credits (a free account has none).
pub const HUGGINGFACE_MODELS_URL: &str = "https://router.huggingface.co/v1/models";

/// The model each provider is asked when the user has not chosen one.
/// Gemini is not in it: its key is tried with a models listing, which
/// needs no model at all.
const DEFAULT_MODELS: [(&str, &str); 6] = [
    ("groq", "openai/gpt-oss-120b"),
    ("openai", "gpt-4o"),
    ("anthropic", "claude-haiku-4-5-20251001"),
    ("grok", "grok-4.6"),
    ("requesty", "nvidia/nemotron-3-ultra-550b-a55b"),
    ("cohere", "command-a-plus-05-2026"),
];

/// A second of silence, as a WAV file: what the speech key is tried with.
const SILENT_WAV: [u8; 44] = [
    0x52, 0x49, 0x46, 0x46, 0x24, 0x00, 0x00, 0x00, 0x57, 0x41, 0x56, 0x45, 0x66, 0x6d, 0x74, 0x20,
    0x10, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x44, 0xac, 0x00, 0x00, 0x88, 0x58, 0x01, 0x00,
    0x02, 0x00, 0x10, 0x00, 0x64, 0x61, 0x74, 0x61, 0x00, 0x00, 0x00, 0x00,
];

/// Whether the provider accepted the key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyStatus {
    Valid,
    Invalid,
}

/// What a key test found, as the settings screen shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyTest {
    pub status: KeyStatus,
    pub message: String,
}

impl KeyTest {
    fn valid(message: &str) -> KeyTest {
        KeyTest {
            status: KeyStatus::Valid,
            message: message.to_string(),
        }
    }

    fn invalid(message: &str) -> KeyTest {
        KeyTest {
            status: KeyStatus::Invalid,
            message: message.to_string(),
        }
    }
}

/// A key that can be tested.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyTarget {
    /// The speech engine's key.
    Deepgram,
    /// An AI provider's key.
    Ai(Provider),
}

impl KeyTarget {
    /// Every key, in the order the setup screen lists them.
    pub const ALL: [KeyTarget; 11] = [
        KeyTarget::Deepgram,
        KeyTarget::Ai(Provider::Groq),
        KeyTarget::Ai(Provider::Gemini),
        KeyTarget::Ai(Provider::OpenRouter),
        KeyTarget::Ai(Provider::Nvidia),
        KeyTarget::Ai(Provider::Requesty),
        KeyTarget::Ai(Provider::Cohere),
        KeyTarget::Ai(Provider::HuggingFace),
        KeyTarget::Ai(Provider::OpenAi),
        KeyTarget::Ai(Provider::Anthropic),
        KeyTarget::Ai(Provider::Grok),
    ];

    /// The key with this stored name, if there is one.
    pub fn from_id(id: &str) -> Option<KeyTarget> {
        if id == "deepgram" {
            Some(KeyTarget::Deepgram)
        } else {
            Provider::from_name(id).map(KeyTarget::Ai)
        }
    }

    /// The name the key is stored under.
    pub fn id(self) -> &'static str {
        match self {
            KeyTarget::Deepgram => "deepgram",
            KeyTarget::Ai(provider) => provider.name(),
        }
    }

    /// The name to show to the user.
    pub fn label(self) -> &'static str {
        match self {
            KeyTarget::Deepgram => "Deepgram",
            KeyTarget::Ai(provider) => provider.label(),
        }
    }

    /// How long the test of this key may take.
    pub fn timeout(self) -> Duration {
        match self {
            KeyTarget::Ai(Provider::Nvidia) => NVIDIA_TIMEOUT,
            KeyTarget::Ai(Provider::Anthropic) => ANTHROPIC_TIMEOUT,
            KeyTarget::Ai(Provider::Requesty) => REQUESTY_TIMEOUT,
            KeyTarget::Ai(Provider::Cohere) => COHERE_TIMEOUT,
            KeyTarget::Ai(Provider::HuggingFace) => HUGGINGFACE_TIMEOUT,
            KeyTarget::Deepgram
            | KeyTarget::Ai(Provider::Groq)
            | KeyTarget::Ai(Provider::Gemini)
            | KeyTarget::Ai(Provider::OpenRouter)
            | KeyTarget::Ai(Provider::OpenAi)
            | KeyTarget::Ai(Provider::Grok) => TIMEOUT,
        }
    }

    /// What the user is told when the test takes too long. The tests
    /// that go through the Electron main process say what their proxy
    /// says; the others have no message of their own in the Electron app
    /// (it shows whatever the browser says), so they say this.
    pub fn timed_out(self) -> String {
        let what = match self {
            KeyTarget::Ai(Provider::Anthropic)
            | KeyTarget::Ai(Provider::Requesty)
            | KeyTarget::Ai(Provider::Cohere) => "request",
            KeyTarget::Deepgram
            | KeyTarget::Ai(Provider::Groq)
            | KeyTarget::Ai(Provider::Gemini)
            | KeyTarget::Ai(Provider::OpenRouter)
            | KeyTarget::Ai(Provider::Nvidia)
            | KeyTarget::Ai(Provider::OpenAi)
            | KeyTarget::Ai(Provider::HuggingFace)
            | KeyTarget::Ai(Provider::Grok) => "key test",
        };
        format!(
            "{} {what} timed out after {}s",
            self.label(),
            self.timeout().as_secs()
        )
    }
}

/// Tests the key of a provider, as the setup screen's *Test Key* does.
/// `model` is the model chosen in the settings, if any: the providers that
/// answer a question are asked for a one-token answer from it.
///
/// This waits for the provider. It is meant for a thread of its own.
pub fn test_api_key(
    http: &dyn Http,
    provider_id: &str,
    api_key: &str,
    model: Option<&str>,
) -> KeyTest {
    let key = text::trim(api_key);
    if key.is_empty() {
        return KeyTest::invalid("Enter an API key first");
    }
    let Some(target) = KeyTarget::from_id(provider_id) else {
        return KeyTest::invalid("Unknown provider");
    };
    test_key(http, target, key, model, target.timeout())
}

/// One test, with the time it is given. The time is a parameter so that
/// the tests do not have to wait for it.
fn test_key(
    http: &dyn Http,
    target: KeyTarget,
    key: &str,
    model: Option<&str>,
    timeout: Duration,
) -> KeyTest {
    let cancel = Cancel::new();
    // The flag is raised when the time is up, as `AbortSignal.timeout` and
    // the proxies' `setTimeout` end a test that takes too long. The timer
    // is a thread that waits for the test to be over, so a test that
    // answers at once leaves nothing behind.
    let (finished, done) = channel::<()>();
    let timer = {
        let cancel = cancel.clone();
        thread::Builder::new()
            .name(String::from("cloakiq-key-test"))
            .spawn(move || {
                if let Err(RecvTimeoutError::Timeout) = done.recv_timeout(timeout) {
                    cancel.cancel();
                }
            })
    };
    let Ok(timer) = timer else {
        return KeyTest::invalid("The key test could not be started");
    };
    let result = ask(http, target, key, model, &cancel);
    drop(finished);
    let _ = timer.join();
    match result {
        Ok(verdict) => verdict,
        // The flag is this function's own: raised, the time is up.
        Err(_) if cancel.is_cancelled() => KeyTest::invalid(&target.timed_out()),
        Err(error) => KeyTest::invalid(&error.message),
    }
}

/// Sends the test and reads what the provider answers.
fn ask(
    http: &dyn Http,
    target: KeyTarget,
    key: &str,
    model: Option<&str>,
    cancel: &Cancel,
) -> Result<KeyTest, ProviderError> {
    let label = target.label();
    let mut response = http
        .send(&request(target, key, model, cancel))
        .map_err(|error| transport_error(error, label))?;
    let status = response.status();
    let body = read_all(response.as_mut()).map_err(|error| transport_error(error, label))?;
    Ok(judge(target, status, &body))
}

/// The request a key is tried with.
fn request(target: KeyTarget, key: &str, model: Option<&str>, cancel: &Cancel) -> HttpRequest {
    // `selectedModel || default`: no model chosen is the default.
    let chosen = |provider: &str| {
        let default = DEFAULT_MODELS
            .iter()
            .find(|(name, _)| *name == provider)
            .map_or("", |(_, model)| *model);
        model.filter(|model| !model.is_empty()).unwrap_or(default)
    };
    let bearer = || header("Authorization", &format!("Bearer {key}"));
    let json_type = || header("Content-Type", "application/json");
    let hi = || {
        json::object(vec![
            ("role", Value::from("user")),
            ("content", Value::from("hi")),
        ])
    };
    // The three providers that answer in the OpenAI format.
    let chat = |url: &str, provider: &str| HttpRequest {
        method: "POST",
        url: url.to_string(),
        headers: vec![bearer(), json_type()],
        body: json::object(vec![
            ("model", Value::from(chosen(provider))),
            ("messages", json::array(vec![hi()])),
            ("max_tokens", Value::from(1)),
        ])
        .to_json()
        .into_bytes(),
        cancel: cancel.clone(),
    };
    match target {
        KeyTarget::Deepgram => HttpRequest {
            method: "POST",
            url: DEEPGRAM_URL.to_string(),
            headers: vec![
                header("Authorization", &format!("Token {key}")),
                header("Content-Type", "audio/wav"),
            ],
            body: SILENT_WAV.to_vec(),
            cancel: cancel.clone(),
        },
        // A listing, not a one-word answer: whether the key is accepted
        // must not hinge on any one model existing. This used to ask a
        // fallback model, "gemini-3.5-flash", which never existed, so
        // every key came back invalid (404) however new it was.
        KeyTarget::Ai(Provider::Gemini) => HttpRequest {
            method: "GET",
            url: GEMINI_MODELS_URL.to_string(),
            headers: vec![header("x-goog-api-key", key)],
            body: Vec::new(),
            cancel: cancel.clone(),
        },
        KeyTarget::Ai(Provider::Groq) => chat(GROQ_URL, "groq"),
        KeyTarget::Ai(Provider::OpenRouter) => HttpRequest {
            method: "GET",
            url: OPENROUTER_KEY_URL.to_string(),
            headers: vec![bearer()],
            body: Vec::new(),
            cancel: cancel.clone(),
        },
        KeyTarget::Ai(Provider::Nvidia) => HttpRequest {
            method: "GET",
            url: NVIDIA_MODELS_URL.to_string(),
            headers: vec![bearer()],
            body: Vec::new(),
            cancel: cancel.clone(),
        },
        KeyTarget::Ai(Provider::HuggingFace) => HttpRequest {
            method: "GET",
            url: HUGGINGFACE_MODELS_URL.to_string(),
            headers: vec![bearer()],
            body: Vec::new(),
            cancel: cancel.clone(),
        },
        KeyTarget::Ai(Provider::OpenAi) => chat(OPENAI_URL, "openai"),
        KeyTarget::Ai(Provider::Anthropic) => HttpRequest {
            method: "POST",
            url: ANTHROPIC_URL.to_string(),
            headers: vec![
                json_type(),
                header("x-api-key", key),
                header("anthropic-version", "2023-06-01"),
            ],
            body: json::object(vec![
                ("model", Value::from(chosen("anthropic"))),
                ("max_tokens", Value::from(1)),
                ("messages", json::array(vec![hi()])),
            ])
            .to_json()
            .into_bytes(),
            cancel: cancel.clone(),
        },
        KeyTarget::Ai(Provider::Grok) => chat(GROK_URL, "grok"),
        KeyTarget::Ai(Provider::Requesty) => chat(REQUESTY_URL, "requesty"),
        KeyTarget::Ai(Provider::Cohere) => chat(COHERE_URL, "cohere"),
    }
}

/// What the provider's answer means.
fn judge(target: KeyTarget, status: u16, body: &str) -> KeyTest {
    let ok = is_ok(status);
    let refused = || KeyTest::invalid(&format!("Invalid Key (HTTP {status})"));
    // A body that is not JSON reads as `{}`, which has nothing in it.
    let parsed = || json::parse(body).unwrap_or_else(|_| json::object(Vec::new()));
    match target {
        KeyTarget::Deepgram => {
            if ok {
                KeyTest::valid("Deepgram Key Valid! ⚡")
            } else {
                refused()
            }
        }
        KeyTarget::Ai(Provider::Gemini) => {
            if ok {
                return KeyTest::valid("Gemini Key Valid! 🔵");
            }
            let data = parsed();
            if data.is_null() {
                // Reading `error` off null throws, and the test fails with
                // what that says.
                return KeyTest::invalid("Cannot read properties of null (reading 'error')");
            }
            let message = match data.get("error").and_then(|error| error.get("message")) {
                Some(message) if truthy(message) => display(message),
                _ => format!("Invalid Key (HTTP {status})"),
            };
            // Google's own words, however long: a free-tier refusal looks
            // nothing like a bad key, and replacing it with "Invalid
            // Gemini Key" sends the user to mint keys that fail the same way.
            KeyTest::invalid(&message)
        }
        KeyTarget::Ai(Provider::Groq) => {
            if ok {
                KeyTest::valid("Groq Key Valid! ⚡")
            } else {
                refused()
            }
        }
        KeyTarget::Ai(Provider::OpenRouter) => {
            // The key is good when the answer says what the key may do.
            if ok && parsed().get("data").is_some_and(truthy) {
                KeyTest::valid("OpenRouter Key Valid! 🔀")
            } else {
                refused()
            }
        }
        KeyTarget::Ai(Provider::Nvidia) => {
            if ok {
                KeyTest::valid("NVIDIA Key Valid! 🟢")
            } else {
                refused()
            }
        }
        KeyTarget::Ai(Provider::OpenAi) => {
            if ok {
                KeyTest::valid("OpenAI Key Valid! 🟣")
            } else {
                refused()
            }
        }
        KeyTarget::Ai(Provider::Anthropic) => {
            if ok {
                KeyTest::valid("Anthropic Key Valid! 🟠")
            } else {
                refused()
            }
        }
        KeyTarget::Ai(Provider::Grok) => {
            if ok {
                KeyTest::valid("Grok Key Valid! ⬛")
            } else {
                refused()
            }
        }
        KeyTarget::Ai(Provider::Requesty) => {
            if ok {
                KeyTest::valid("Requesty Key Valid! 🔶")
            } else {
                refused()
            }
        }
        KeyTarget::Ai(Provider::Cohere) => {
            if ok {
                KeyTest::valid("Cohere Key Valid! 🔷")
            } else {
                refused()
            }
        }
        KeyTarget::Ai(Provider::HuggingFace) => {
            if ok {
                KeyTest::valid("Hugging Face Key Valid! 🤗")
            } else {
                refused()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{Response, TransportError};
    use std::cell::RefCell;
    use std::time::Instant;

    /// An answer that comes in two pieces, as a network's would.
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
            let middle = self.body.len() / 2;
            if on_chunk(&self.body[..middle]) && on_chunk(&self.body[middle..]) {
                Ok(())
            } else {
                Err(TransportError::Aborted(String::from(
                    "The operation was aborted",
                )))
            }
        }
    }

    /// The network of a test: an answer, a failure, or silence until the
    /// request is stopped.
    struct Fake {
        status: u16,
        body: String,
        failure: Option<TransportError>,
        silent: bool,
        requests: RefCell<Vec<HttpRequest>>,
    }

    impl Fake {
        fn answering(status: u16, body: &str) -> Fake {
            Fake {
                status,
                body: body.to_string(),
                failure: None,
                silent: false,
                requests: RefCell::new(Vec::new()),
            }
        }

        fn failing(error: TransportError) -> Fake {
            Fake {
                failure: Some(error),
                ..Fake::answering(0, "")
            }
        }

        fn silent() -> Fake {
            Fake {
                silent: true,
                ..Fake::answering(0, "")
            }
        }

        fn only_request(&self) -> HttpRequest {
            let requests = self.requests.borrow();
            assert_eq!(requests.len(), 1, "one request");
            requests[0].clone()
        }
    }

    impl Http for Fake {
        fn send(&self, request: &HttpRequest) -> Result<Box<dyn Response>, TransportError> {
            self.requests.borrow_mut().push(request.clone());
            if self.silent {
                while !request.cancel.is_cancelled() {
                    thread::sleep(Duration::from_millis(5));
                }
                return Err(TransportError::Aborted(String::from(
                    "The operation was aborted",
                )));
            }
            if let Some(failure) = &self.failure {
                return Err(failure.clone());
            }
            Ok(Box::new(Answer {
                status: self.status,
                body: self.body.clone().into_bytes(),
            }))
        }
    }

    fn headers_of(request: &HttpRequest) -> Vec<(&str, &str)> {
        request
            .headers
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect()
    }

    fn body_of(request: &HttpRequest) -> &str {
        std::str::from_utf8(&request.body).expect("text")
    }

    #[test]
    fn a_key_that_is_not_entered_is_not_sent_anywhere() {
        for key in ["", " ", "\t\n", "\u{a0}"] {
            let fake = Fake::answering(200, "{}");
            assert_eq!(
                test_api_key(&fake, "gemini", key, None),
                KeyTest::invalid("Enter an API key first"),
                "{key:?}"
            );
            assert!(fake.requests.borrow().is_empty(), "{key:?}");
        }
    }

    #[test]
    fn a_provider_that_is_not_known_is_not_sent_anything() {
        for id in ["", "mistral", "Deepgram", "openai ", "nvidia2"] {
            let fake = Fake::answering(200, "{}");
            assert_eq!(
                test_api_key(&fake, id, "k", None),
                KeyTest::invalid("Unknown provider"),
                "{id:?}"
            );
            assert!(fake.requests.borrow().is_empty(), "{id:?}");
        }
        assert_eq!(KeyTarget::from_id("deepgram"), Some(KeyTarget::Deepgram));
        assert_eq!(
            KeyTarget::from_id("nvidia"),
            Some(KeyTarget::Ai(Provider::Nvidia))
        );
        assert_eq!(KeyTarget::from_id("NVIDIA"), None);
    }

    #[test]
    fn every_key_is_tested_with_a_request_of_its_own() {
        let chat = |model: &str| {
            format!(
                r#"{{"model":"{model}","messages":[{{"role":"user","content":"hi"}}],"max_tokens":1}}"#
            )
        };
        // A key and the request it is tried with: the target, the method,
        // the address, the headers and the body.
        type Case = (
            KeyTarget,
            &'static str,
            &'static str,
            Vec<(&'static str, &'static str)>,
            Vec<u8>,
        );
        let cases: [Case; 8] = [
            (
                KeyTarget::Deepgram,
                "POST",
                "https://api.deepgram.com/v1/listen?model=nova-2",
                vec![
                    ("Authorization", "Token k-1"),
                    ("Content-Type", "audio/wav"),
                ],
                SILENT_WAV.to_vec(),
            ),
            (
                KeyTarget::Ai(Provider::Groq),
                "POST",
                "https://api.groq.com/openai/v1/chat/completions",
                vec![
                    ("Authorization", "Bearer k-1"),
                    ("Content-Type", "application/json"),
                ],
                chat("openai/gpt-oss-120b").into_bytes(),
            ),
            (
                KeyTarget::Ai(Provider::Gemini),
                "GET",
                "https://generativelanguage.googleapis.com/v1beta/models",
                vec![("x-goog-api-key", "k-1")],
                Vec::new(),
            ),
            (
                KeyTarget::Ai(Provider::OpenRouter),
                "GET",
                "https://openrouter.ai/api/v1/auth/key",
                vec![("Authorization", "Bearer k-1")],
                Vec::new(),
            ),
            (
                KeyTarget::Ai(Provider::Nvidia),
                "GET",
                "https://integrate.api.nvidia.com/v1/models",
                vec![("Authorization", "Bearer k-1")],
                Vec::new(),
            ),
            (
                KeyTarget::Ai(Provider::OpenAi),
                "POST",
                "https://api.openai.com/v1/chat/completions",
                vec![
                    ("Authorization", "Bearer k-1"),
                    ("Content-Type", "application/json"),
                ],
                chat("gpt-4o").into_bytes(),
            ),
            (
                KeyTarget::Ai(Provider::Anthropic),
                "POST",
                "https://api.anthropic.com/v1/messages",
                vec![
                    ("Content-Type", "application/json"),
                    ("x-api-key", "k-1"),
                    ("anthropic-version", "2023-06-01"),
                ],
                br#"{"model":"claude-haiku-4-5-20251001","max_tokens":1,"messages":[{"role":"user","content":"hi"}]}"#.to_vec(),
            ),
            (
                KeyTarget::Ai(Provider::Grok),
                "POST",
                "https://api.x.ai/v1/chat/completions",
                vec![
                    ("Authorization", "Bearer k-1"),
                    ("Content-Type", "application/json"),
                ],
                chat("grok-4.6").into_bytes(),
            ),
        ];
        // What each provider says when the key is good.
        let accepted = [
            "Deepgram Key Valid! ⚡",
            "Groq Key Valid! ⚡",
            "Gemini Key Valid! 🔵",
            "OpenRouter Key Valid! 🔀",
            "NVIDIA Key Valid! 🟢",
            "OpenAI Key Valid! 🟣",
            "Anthropic Key Valid! 🟠",
            "Grok Key Valid! ⬛",
        ];
        for (index, (target, method, url, headers, body)) in cases.iter().enumerate() {
            // OpenRouter is the one that reads its answer; the rest look
            // at the status alone.
            let answer = if *target == KeyTarget::Ai(Provider::OpenRouter) {
                r#"{"data":{"label":"ok"}}"#
            } else {
                "{}"
            };
            let fake = Fake::answering(200, answer);
            // The key is sent as it is typed, without the space around it.
            let verdict = test_api_key(&fake, target.id(), "  k-1\n", None);
            assert_eq!(verdict, KeyTest::valid(accepted[index]), "{}", target.id());
            let request = fake.only_request();
            assert_eq!(request.method, *method, "{}", target.id());
            assert_eq!(request.url, *url, "{}", target.id());
            assert_eq!(&headers_of(&request), headers, "{}", target.id());
            assert_eq!(request.body, *body, "{}", target.id());
            if *target == KeyTarget::Deepgram {
                // The sound file is what a WAV file of a second of silence is.
                assert_eq!(&request.body[..4], b"RIFF");
                assert_eq!(&request.body[8..12], b"WAVE");
                assert_eq!(request.body.len(), 44);
            } else {
                assert_eq!(
                    body_of(&request).as_bytes(),
                    body.as_slice(),
                    "{}",
                    target.id()
                );
            }
        }
    }

    #[test]
    fn the_model_that_was_chosen_is_the_one_asked() {
        let asked = |id: &str, model: Option<&str>| {
            let fake = Fake::answering(200, "{}");
            test_api_key(&fake, id, "k", model);
            body_of(&fake.only_request()).to_string()
        };
        for model in [
            Some("my-model"),
            Some("a model with spaces"),
            Some("x/y:free"),
        ] {
            assert!(
                asked("groq", model).contains(&format!(r#""model":"{}""#, model.expect("a model")))
            );
            assert!(asked("openai", model)
                .contains(&format!(r#""model":"{}""#, model.expect("a model"))));
            assert!(asked("anthropic", model)
                .contains(&format!(r#""model":"{}""#, model.expect("a model"))));
            assert!(
                asked("grok", model).contains(&format!(r#""model":"{}""#, model.expect("a model")))
            );
        }
        let fake = Fake::answering(200, "{}");
        test_api_key(&fake, "gemini", "k", Some("gemini-9-pro"));
        assert_eq!(
            fake.only_request().url,
            "https://generativelanguage.googleapis.com/v1beta/models"
        );
        // No model chosen is the default, and so is an empty one.
        assert_eq!(asked("groq", None), asked("groq", Some("")));
        assert_eq!(asked("gemini", None), asked("gemini", Some("")));
        // The ones that do not answer a question have no model in what they
        // are sent — gemini included: its models listing needs none.
        for id in ["openrouter", "nvidia", "gemini"] {
            assert_eq!(asked(id, Some("my-model")), asked(id, None), "{id}");
        }
    }

    #[test]
    fn a_key_the_provider_refuses_is_invalid_and_says_which_status() {
        for target in KeyTarget::ALL {
            for status in [400, 401, 403, 404, 429, 500, 503] {
                let fake = Fake::answering(status, "");
                assert_eq!(
                    test_api_key(&fake, target.id(), "k", None),
                    KeyTest::invalid(&format!("Invalid Key (HTTP {status})")),
                    "{} {status}",
                    target.id()
                );
            }
            // A success is any 2xx, and 3xx is not one.
            for status in [200, 201, 204, 299] {
                let fake = Fake::answering(status, r#"{"data":1}"#);
                assert_eq!(
                    test_api_key(&fake, target.id(), "k", None).status,
                    KeyStatus::Valid,
                    "{} {status}",
                    target.id()
                );
            }
            let fake = Fake::answering(302, r#"{"data":1}"#);
            assert_eq!(
                test_api_key(&fake, target.id(), "k", None),
                KeyTest::invalid("Invalid Key (HTTP 302)"),
                "{}",
                target.id()
            );
        }
    }

    #[test]
    fn gemini_says_what_its_error_says_however_long_it_is() {
        let gemini = |body: &str| {
            let fake = Fake::answering(400, body);
            test_api_key(&fake, "gemini", "k", None)
        };
        assert_eq!(
            gemini(r#"{"error":{"message":"API key not valid"}}"#),
            KeyTest::invalid("API key not valid")
        );
        // Shown in full, however long: Google's own wording of a refusal
        // (a free-tier refusal, say) is exactly what the user needs.
        assert_eq!(
            gemini(&format!(
                r#"{{"error":{{"message":"{}"}}}}"#,
                "a".repeat(26)
            )),
            KeyTest::invalid(&"a".repeat(26))
        );
        let emoji: String = "😀".repeat(13);
        assert_eq!(
            gemini(&format!(r#"{{"error":{{"message":"{emoji}"}}}}"#)),
            KeyTest::invalid(&emoji)
        );
        // Nothing to say: the status.
        for body in [
            "{}",
            r#"{"error":{}}"#,
            r#"{"error":{"message":""}}"#,
            r#"{"error":{"message":null}}"#,
            r#"{"error":{"message":0}}"#,
            r#"{"error":"API key not valid"}"#,
            r#"{"error":null}"#,
            "not JSON at all",
            "",
        ] {
            assert_eq!(
                gemini(body),
                KeyTest::invalid("Invalid Key (HTTP 400)"),
                "{body:?}"
            );
        }
        // Something that is not text is shown as text.
        assert_eq!(gemini(r#"{"error":{"message":7}}"#), KeyTest::invalid("7"));
        // A body of null has no error to read.
        assert_eq!(
            gemini("null"),
            KeyTest::invalid("Cannot read properties of null (reading 'error')")
        );
        // A good key is good whatever the body says.
        let fake = Fake::answering(200, "null");
        assert_eq!(
            test_api_key(&fake, "gemini", "k", None),
            KeyTest::valid("Gemini Key Valid! 🔵")
        );
    }

    #[test]
    fn openrouter_needs_the_key_to_say_what_it_may_do() {
        let openrouter = |status: u16, body: &str| {
            let fake = Fake::answering(status, body);
            test_api_key(&fake, "openrouter", "k", None)
        };
        let valid = KeyTest::valid("OpenRouter Key Valid! 🔀");
        for body in [
            r#"{"data":{"label":"sk-or-v1","usage":0}}"#,
            r#"{"data":"anything"}"#,
            r#"{"data":1}"#,
            r#"{"data":true}"#,
            r#"{"data":[]}"#,
            r#"{"data":{}}"#,
        ] {
            assert_eq!(openrouter(200, body), valid, "{body}");
        }
        for body in [
            "{}",
            r#"{"data":null}"#,
            r#"{"data":""}"#,
            r#"{"data":0}"#,
            r#"{"data":false}"#,
            "null",
            "not JSON",
            "",
        ] {
            assert_eq!(
                openrouter(200, body),
                KeyTest::invalid("Invalid Key (HTTP 200)"),
                "{body:?}"
            );
        }
        // A refusal is a refusal whatever the body says.
        assert_eq!(
            openrouter(401, r#"{"data":{"label":"sk-or-v1"}}"#),
            KeyTest::invalid("Invalid Key (HTTP 401)")
        );
    }

    #[test]
    fn a_network_that_fails_is_an_invalid_key_with_a_reason() {
        for target in KeyTarget::ALL {
            for (error, reason) in [
                (
                    TransportError::Failed(String::from("Failed to fetch")),
                    None,
                ),
                (TransportError::Failed(String::new()), None),
                (
                    TransportError::Failed(String::from("the host could not be found")),
                    Some("the host could not be found"),
                ),
            ] {
                let fake = Fake::failing(error);
                let verdict = test_api_key(&fake, target.id(), "k", None);
                assert_eq!(verdict.status, KeyStatus::Invalid, "{}", target.id());
                let expected = match reason {
                    Some(reason) => format!("{} could not be reached: {reason}", target.label()),
                    None => format!(
                        "{} could not be reached — check your internet connection.",
                        target.label()
                    ),
                };
                assert_eq!(verdict.message, expected, "{}", target.id());
            }
        }
    }

    #[test]
    fn a_test_that_takes_too_long_is_stopped_and_says_so() {
        for target in KeyTarget::ALL {
            let fake = Fake::silent();
            let started = Instant::now();
            let verdict = test_key(&fake, target, "k", None, Duration::from_millis(120));
            assert_eq!(
                verdict,
                KeyTest::invalid(&target.timed_out()),
                "{}",
                target.id()
            );
            assert!(started.elapsed() < Duration::from_secs(5), "it waited");
            assert_eq!(fake.requests.borrow().len(), 1);
        }
    }

    #[test]
    fn every_test_has_the_time_it_is_given_and_the_words_for_running_out() {
        assert_eq!(KeyTarget::Deepgram.timeout(), Duration::from_secs(10));
        assert_eq!(
            KeyTarget::Ai(Provider::Groq).timeout(),
            Duration::from_secs(10)
        );
        assert_eq!(
            KeyTarget::Ai(Provider::Gemini).timeout(),
            Duration::from_secs(10)
        );
        assert_eq!(
            KeyTarget::Ai(Provider::OpenRouter).timeout(),
            Duration::from_secs(10)
        );
        assert_eq!(
            KeyTarget::Ai(Provider::OpenAi).timeout(),
            Duration::from_secs(10)
        );
        assert_eq!(
            KeyTarget::Ai(Provider::Grok).timeout(),
            Duration::from_secs(10)
        );
        assert_eq!(
            KeyTarget::Ai(Provider::Nvidia).timeout(),
            Duration::from_secs(15)
        );
        assert_eq!(
            KeyTarget::Ai(Provider::Anthropic).timeout(),
            Duration::from_secs(30)
        );

        assert_eq!(
            KeyTarget::Deepgram.timed_out(),
            "Deepgram key test timed out after 10s"
        );
        assert_eq!(
            KeyTarget::Ai(Provider::Groq).timed_out(),
            "Groq key test timed out after 10s"
        );
        assert_eq!(
            KeyTarget::Ai(Provider::Gemini).timed_out(),
            "Gemini key test timed out after 10s"
        );
        assert_eq!(
            KeyTarget::Ai(Provider::OpenRouter).timed_out(),
            "OpenRouter key test timed out after 10s"
        );
        assert_eq!(
            KeyTarget::Ai(Provider::OpenAi).timed_out(),
            "OpenAI key test timed out after 10s"
        );
        assert_eq!(
            KeyTarget::Ai(Provider::Grok).timed_out(),
            "Grok key test timed out after 10s"
        );
        assert_eq!(
            KeyTarget::Ai(Provider::Nvidia).timed_out(),
            "NVIDIA key test timed out after 15s"
        );
        assert_eq!(
            KeyTarget::Ai(Provider::Anthropic).timed_out(),
            "Anthropic request timed out after 30s"
        );
    }

    #[test]
    fn a_test_that_answers_does_not_wait_for_its_timer() {
        let fake = Fake::answering(200, "{}");
        let started = Instant::now();
        let verdict = test_key(
            &fake,
            KeyTarget::Ai(Provider::Gemini),
            "k",
            None,
            Duration::from_secs(30),
        );
        assert_eq!(verdict, KeyTest::valid("Gemini Key Valid! 🔵"));
        assert!(started.elapsed() < Duration::from_secs(5), "it waited");
    }

    #[test]
    fn the_two_proxied_providers_are_tried_where_the_proxies_send_them() {
        assert_eq!(ANTHROPIC_URL, crate::provider::ANTHROPIC_URL);
        assert_eq!(
            NVIDIA_MODELS_URL,
            crate::provider::NVIDIA_URL.replace("/chat/completions", "/models")
        );
        assert_eq!(GROQ_URL, "https://api.groq.com/openai/v1/chat/completions");
        assert_eq!(OPENAI_URL, "https://api.openai.com/v1/chat/completions");
        assert_eq!(GROK_URL, "https://api.x.ai/v1/chat/completions");
        assert_eq!(
            GEMINI_MODELS_URL,
            "https://generativelanguage.googleapis.com/v1beta/models"
        );
        assert_eq!(
            DEFAULT_MODELS,
            [
                ("groq", "openai/gpt-oss-120b"),
                ("openai", "gpt-4o"),
                ("anthropic", "claude-haiku-4-5-20251001"),
                ("grok", "grok-4.6"),
                ("requesty", "nvidia/nemotron-3-ultra-550b-a55b"),
                ("cohere", "command-a-plus-05-2026"),
            ]
        );
    }
}

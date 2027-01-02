//! The requests the AI providers are sent and the answers read back.
//!
//! Ported from the seven provider classes of `src/lib/ai/`. What a provider
//! does is described here; the network itself is behind [`Http`], so the
//! requests and the reading of the answers can be checked without one
//! (`tests/ai_stream_parity.rs`).
//!
//! The two providers the Electron app calls through its main process (NVIDIA
//! and Anthropic, which a browser may not call directly) are called here
//! like the others, with the address and headers that proxy uses.

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::catalog::Provider;
use crate::json::{self, Value};
use crate::text;

/// A flag that stops an answer. Clones share one flag, and a token made
/// from other tokens is raised as soon as any of them is, so the caller
/// can hand the same "the user stopped this" flag to every request of one
/// answer while a hedge adds its own "this request lost" flag on top.
#[derive(Clone, Default)]
pub struct Cancel {
    flag: Arc<AtomicBool>,
    parents: Vec<Cancel>,
}

impl Cancel {
    /// A flag that is not raised.
    pub fn new() -> Cancel {
        Cancel::default()
    }

    /// A flag that is already raised.
    pub fn cancelled() -> Cancel {
        let cancel = Cancel::new();
        cancel.cancel();
        cancel
    }

    /// A flag that is raised when this one is, or when any of `others` is.
    pub fn or(&self, others: &[&Cancel]) -> Cancel {
        Cancel {
            flag: Arc::new(AtomicBool::new(false)),
            parents: std::iter::once(self)
                .chain(others.iter().copied())
                .cloned()
                .collect(),
        }
    }

    /// Raises the flag.
    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }

    /// Whether the flag, or any it was made from, is raised.
    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst) || self.parents.iter().any(Cancel::is_cancelled)
    }
}

impl fmt::Debug for Cancel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cancel")
            .field("raised", &self.is_cancelled())
            .field("parents", &self.parents.len())
            .finish()
    }
}

/// Who said a message of the conversation before the question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
}

impl Role {
    /// The name the role is sent under.
    pub fn name(self) -> &'static str {
        match self {
            Role::User => "user",
            Role::Assistant => "assistant",
        }
    }

    /// The role with this name, if there is one.
    pub fn from_name(name: &str) -> Option<Role> {
        match name {
            "user" => Some(Role::User),
            "assistant" => Some(Role::Assistant),
            _ => None,
        }
    }
}

/// One message of the conversation before the question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub role: Role,
    pub content: String,
}

/// How hard a model that thinks before it answers should think.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReasoningEffort {
    Low,
    Medium,
    High,
}

impl ReasoningEffort {
    /// The name the effort is sent under.
    pub fn name(self) -> &'static str {
        match self {
            ReasoningEffort::Low => "low",
            ReasoningEffort::Medium => "medium",
            ReasoningEffort::High => "high",
        }
    }

    /// The effort with this name, if there is one.
    pub fn from_name(name: &str) -> Option<ReasoningEffort> {
        match name {
            "low" => Some(ReasoningEffort::Low),
            "medium" => Some(ReasoningEffort::Medium),
            "high" => Some(ReasoningEffort::High),
            _ => None,
        }
    }
}

/// What one provider is asked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnswerRequest {
    /// The question.
    pub prompt: String,
    /// The conversation before it.
    pub messages: Vec<Message>,
    /// The model to answer with.
    pub model: String,
    /// The key to send; nothing when the user has not entered one.
    pub api_key: Option<String>,
    /// The most tokens to answer with; each provider has its own default.
    pub max_tokens: Option<u32>,
    /// A screenshot, with or without its `data:` prefix.
    pub base64_image: Option<String>,
    /// The type of the screenshot; PNG when it is not given.
    pub mime_type: Option<String>,
    /// How hard a thinking model should think; models that do not think
    /// ignore it.
    pub reasoning_effort: Option<ReasoningEffort>,
}

impl AnswerRequest {
    /// Whether a screenshot goes with the request.
    pub fn has_image(&self) -> bool {
        self.base64_image
            .as_deref()
            .is_some_and(|image| !image.is_empty())
    }

    /// The key as it is sent: a missing key goes out as the word the
    /// TypeScript template writes for it.
    fn key(&self) -> &str {
        self.api_key.as_deref().unwrap_or("undefined")
    }

    fn mime(&self) -> &str {
        self.mime_type.as_deref().unwrap_or("image/png")
    }
}

/// One request to a provider.
#[derive(Debug, Clone)]
pub struct HttpRequest {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(String, String)>,
    /// What is sent, as bytes: JSON for every provider, and a sound file
    /// for the test of a speech key. Empty for a request that has none.
    pub body: Vec<u8>,
    /// Raised when the request must stop. A transport that cannot stop a
    /// request in the middle checks this before it sends and between the
    /// pieces it reads.
    pub cancel: Cancel,
}

/// Why a request or the reading of its answer did not finish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportError {
    /// Nothing answered, or the answer was cut off.
    Failed(String),
    /// The caller stopped the request, or it ran out of time.
    Aborted(String),
}

/// The answer to one request.
pub trait Response {
    /// The HTTP status.
    fn status(&self) -> u16;
    /// The reason phrase that came with the status.
    fn status_text(&self) -> &str;
    /// A response header's value, matched case-insensitively — the
    /// `Location` a redirect answers with, for the callers that
    /// follow one themselves. `None` when the transport did not
    /// capture it (or has no such header).
    fn header(&self, _name: &str) -> Option<String> {
        None
    }
    /// Reads the body, handing each piece to `on_chunk` as it arrives.
    /// Returning `false` from `on_chunk` ends the transfer.
    fn read(&mut self, on_chunk: &mut dyn FnMut(&[u8]) -> bool) -> Result<(), TransportError>;
}

/// The network the providers talk over.
pub trait Http {
    /// Sends a request and waits for the status and headers of the answer.
    fn send(&self, request: &HttpRequest) -> Result<Box<dyn Response>, TransportError>;
}

/// Why a provider did not answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderError {
    /// What the user is told. It never holds a key or a raw response body.
    pub message: String,
    /// The HTTP status, 0 when nothing answered at all, nothing for a
    /// failure that is not the provider's answer.
    pub status: Option<u16>,
    /// Whether the request was stopped rather than failed.
    pub aborted: bool,
}

impl ProviderError {
    /// A failure that is not an answer from the provider.
    pub fn plain(message: &str) -> ProviderError {
        ProviderError {
            message: message.to_string(),
            status: None,
            aborted: false,
        }
    }

    /// The request was stopped before anything came back.
    pub fn aborted() -> ProviderError {
        ProviderError {
            message: "The operation was aborted".to_string(),
            status: None,
            aborted: true,
        }
    }
}

/// Asks one provider for an answer and hands each piece of it to `on_text`
/// as it arrives. Returning `false` from `on_text` stops the answer; so
/// does raising `cancel`.
pub fn stream_answer(
    provider: Provider,
    http: &dyn Http,
    request: &AnswerRequest,
    cancel: &Cancel,
    on_text: &mut dyn FnMut(&str) -> bool,
) -> Result<(), ProviderError> {
    match provider {
        Provider::Gemini => gemini(http, request, cancel, on_text),
        Provider::Groq => groq(http, request, cancel, on_text),
        Provider::OpenAi => openai(http, request, cancel, on_text),
        Provider::OpenRouter => openrouter(http, request, cancel, on_text),
        Provider::Grok => grok(http, request, cancel, on_text),
        Provider::Nvidia => nvidia(http, request, cancel, on_text),
        Provider::Requesty => requesty(http, request, cancel, on_text),
        Provider::Cohere => cohere(http, request, cancel, on_text),
        Provider::HuggingFace => hugging_face(http, request, cancel, on_text),
        Provider::Anthropic => anthropic(http, request, cancel, on_text),
    }
}

// --- Shared pieces -----------------------------------------------------------

/// A request that never got an answer is an ordinary failure another
/// provider may still answer.
pub(crate) fn transport_error(error: TransportError, label: &str) -> ProviderError {
    match error {
        TransportError::Aborted(message) => ProviderError {
            message,
            status: None,
            aborted: true,
        },
        TransportError::Failed(detail) => ProviderError {
            message: if detail.is_empty() || detail == "Failed to fetch" {
                format!("{label} could not be reached — check your internet connection.")
            } else {
                format!("{label} could not be reached: {detail}")
            },
            status: Some(0),
            aborted: false,
        },
    }
}

/// A failure while an answer is being read is passed on as it is.
fn read_error(error: TransportError) -> ProviderError {
    match error {
        TransportError::Aborted(message) => ProviderError {
            message,
            status: None,
            aborted: true,
        },
        TransportError::Failed(detail) => ProviderError {
            message: detail,
            status: None,
            aborted: false,
        },
    }
}

/// Whether a value is one JavaScript treats as true.
pub(crate) fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => *number != 0.0 && !number.is_nan(),
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// A number the way JavaScript writes it in a string. Whole numbers are
/// written without a fraction; a number too large or too small for that
/// would be written in full where JavaScript uses an exponent.
fn number_to_string(number: f64) -> String {
    if number.fract() == 0.0 && number.abs() < 1.0e15 {
        format!("{}", number as i64)
    } else {
        format!("{number}")
    }
}

/// A value the way `String(value)` writes it.
pub fn display(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number_to_string(*number),
        Value::String(text) => text.clone(),
        Value::Array(items) => items
            .iter()
            .map(|item| {
                if item.is_null() {
                    String::new()
                } else {
                    display(item)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".to_string(),
    }
}

/// Whether `haystack` contains `needle`, letters of either case.
fn contains_ignore_case(haystack: &str, needle: &str) -> bool {
    let haystack: Vec<char> = haystack.chars().collect();
    let needle: Vec<char> = needle.chars().collect();
    if needle.is_empty() || needle.len() > haystack.len() {
        return needle.is_empty();
    }
    haystack.windows(needle.len()).any(|window| {
        window
            .iter()
            .zip(&needle)
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
    })
}

/// `model.trim().replace(/\s+/g, "")`: every space taken out.
fn clean_model(model: &str) -> String {
    model.chars().filter(|c| !text::is_space(*c)).collect()
}

/// Reasoning models served through OpenAI-shaped gateways often put their
/// chain-of-thought in the answer text itself (`<think>…</think>`), which
/// is the model's working, never the reply. Every provider passes its text
/// through this filter first. Stateful across chunks (a tag can be split
/// anywhere); a possible tag at the buffer's tail is held back until more
/// text or `flush()` decides it. Mirrors src/lib/ai/thinkFilter.ts.
struct ThinkFilter {
    buf: String,
    in_think: bool,
}

const THINK_TAGS: [&str; 5] = [
    "think",
    "thinking",
    "reasoning",
    "thought",
    "antml:thinking",
];

fn is_name_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b':' || b == b'-' || b == b'_'
}

fn is_space_byte(b: u8) -> bool {
    b == b' ' || b == b'\t' || b == b'\n' || b == b'\r'
}

impl ThinkFilter {
    fn new() -> ThinkFilter {
        ThinkFilter {
            buf: String::new(),
            in_think: false,
        }
    }

    fn push(&mut self, text: &str) -> String {
        let mut buf = std::mem::take(&mut self.buf);
        buf.push_str(text);
        let mut out = String::new();
        loop {
            let bytes = buf.as_bytes();
            let Some(lt) = bytes.iter().position(|b| *b == b'<') else {
                if !self.in_think {
                    out.push_str(&buf);
                }
                buf.clear();
                break;
            };
            let mut j = lt + 1;
            let mut closing = false;
            if j < bytes.len() && bytes[j] == b'/' {
                closing = true;
                j += 1;
            }
            let mut k = j;
            while k < bytes.len() && is_name_byte(bytes[k]) {
                k += 1;
            }
            if k >= bytes.len() {
                // The buffer ends inside a possible tag: emit or discard
                // the prefix and hold the rest for the next piece.
                if !self.in_think {
                    out.push_str(&buf[..lt]);
                }
                buf.drain(..lt);
                break;
            }
            let name = buf[j..k].to_ascii_lowercase();
            let after = bytes[k];
            if THINK_TAGS.contains(&name.as_str())
                && (after == b'>' || after == b'/' || is_space_byte(after))
            {
                let Some(gt) = bytes[k..].iter().position(|b| *b == b'>') else {
                    if !self.in_think {
                        out.push_str(&buf[..lt]);
                    }
                    buf.drain(..lt);
                    break;
                };
                let gt = k + gt;
                if !self.in_think {
                    out.push_str(&buf[..lt]);
                }
                buf.drain(..=gt);
                self.in_think = !closing;
                continue;
            }
            // Not a think tag: ordinary text.
            if !self.in_think {
                out.push_str(&buf[..=lt]);
            }
            buf.drain(..=lt);
        }
        self.buf = buf;
        out
    }

    fn flush(&mut self) -> String {
        if self.in_think {
            self.buf.clear();
            self.in_think = false;
            return String::new();
        }
        std::mem::take(&mut self.buf)
    }
}

/// A whole answer through the filter at once (whole-body providers).
fn strip_think(text: &str) -> String {
    let mut filter = ThinkFilter::new();
    let mut out = filter.push(text);
    out.push_str(&filter.flush());
    out
}

/// The image data of a screenshot sent the way Gemini and Anthropic take
/// it: the piece between the first and the second comma, or the whole
/// string when there is no comma. A piece with nothing in it is no image.
fn inline_image(request: &AnswerRequest) -> Option<&str> {
    let image = request
        .base64_image
        .as_deref()
        .filter(|image| !image.is_empty())?;
    let data = match image.find(',') {
        Some(first) => {
            let rest = &image[first + 1..];
            match rest.find(',') {
                Some(second) => &rest[..second],
                None => rest,
            }
        }
        None => image,
    };
    (!data.is_empty()).then_some(data)
}

/// The address of a screenshot sent the way OpenAI, Grok and OpenRouter
/// take it: always a data URL.
fn image_url(request: &AnswerRequest) -> Option<String> {
    let image = request
        .base64_image
        .as_deref()
        .filter(|image| !image.is_empty())?;
    Some(if image.starts_with("data:") {
        image.to_string()
    } else {
        format!("data:image/png;base64,{image}")
    })
}

fn image_part(url: &str) -> Value {
    json::object(vec![
        ("type", Value::from("image_url")),
        ("image_url", json::object(vec![("url", Value::from(url))])),
    ])
}

fn text_part(text: &str) -> Value {
    json::object(vec![
        ("type", Value::from("text")),
        ("text", Value::from(text)),
    ])
}

/// The conversation before the question, as OpenAI-style messages.
fn history(request: &AnswerRequest) -> Vec<Value> {
    request
        .messages
        .iter()
        .map(|message| {
            json::object(vec![
                ("role", Value::from(message.role.name())),
                ("content", Value::from(message.content.as_str())),
            ])
        })
        .collect()
}

fn user_message(content: Value) -> Value {
    json::object(vec![("role", Value::from("user")), ("content", content)])
}

pub(crate) fn header(name: &str, value: &str) -> (String, String) {
    (name.to_string(), value.to_string())
}

fn send(
    http: &dyn Http,
    url: &str,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    cancel: &Cancel,
    label: &str,
) -> Result<Box<dyn Response>, ProviderError> {
    http.send(&HttpRequest {
        method: "POST",
        url: url.to_string(),
        headers,
        body,
        cancel: cancel.clone(),
    })
    .map_err(|error| transport_error(error, label))
}

pub(crate) fn is_ok(status: u16) -> bool {
    (200..300).contains(&status)
}

/// The whole body of an answer.
pub(crate) fn read_all(response: &mut dyn Response) -> Result<String, TransportError> {
    let mut bytes = Vec::new();
    response.read(&mut |chunk| {
        bytes.extend_from_slice(chunk);
        true
    })?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// What a provider that answers with an error status says: the message in
/// the body, or the status text when there is none.
fn error_message(body: &str, status_text: &str) -> Result<String, ProviderError> {
    let Ok(value) = json::parse(body) else {
        return Ok(status_text.to_string());
    };
    if value.is_null() {
        // JavaScript throws when it reads `error` off null.
        return Err(ProviderError::plain(
            "Cannot read properties of null (reading 'error')",
        ));
    }
    let message = value.get("error").and_then(|error| error.get("message"));
    Ok(match message {
        Some(message) if truthy(message) => display(message),
        _ => status_text.to_string(),
    })
}

/// The message for a provider that answers with an error status, built
/// from its body the way the Electron proxy's callers do: the first of
/// `error.message`, `error.type`, `message` and `detail` that holds
/// something, when that is text.
pub fn extract_api_error_message(raw_body: &str, label: &str, status: u16) -> String {
    let generic = format!("{label} API error (status {status})");
    let Ok(parsed) = json::parse(raw_body) else {
        return generic;
    };
    let chosen = [
        parsed.get("error").and_then(|error| error.get("message")),
        parsed.get("error").and_then(|error| error.get("type")),
        parsed.get("message"),
        parsed.get("detail"),
    ]
    .into_iter()
    .flatten()
    .find(|value| truthy(value));
    match chosen {
        Some(Value::String(message)) if !text::trim(message).is_empty() => {
            format!("{label} API error: {message}")
        }
        _ => generic,
    }
}

/// What `JSON.parse` says about a body that is not JSON. Only the message
/// for an empty body is reproduced; any other is engine-specific.
fn json_syntax_message(body: &str) -> &'static str {
    if text::trim(body).is_empty() {
        "Unexpected end of JSON input"
    } else {
        "Unexpected token in JSON"
    }
}

/// The text of a body that arrives line by line: bytes are turned into
/// text as they come, so a character cut in two is put together again, and
/// only whole lines are handed over.
struct Lines {
    /// Bytes of a character that has not all arrived yet.
    partial: Vec<u8>,
    /// Text since the last line break.
    rest: String,
}

impl Lines {
    fn new() -> Lines {
        Lines {
            partial: Vec::new(),
            rest: String::new(),
        }
    }

    /// Adds a piece of the body and hands over every line it completes.
    /// Returns `false` when `on_line` asks to stop.
    fn push(&mut self, bytes: &[u8], on_line: &mut dyn FnMut(&str) -> bool) -> bool {
        self.partial.extend_from_slice(bytes);
        let mut start = 0;
        loop {
            match std::str::from_utf8(&self.partial[start..]) {
                Ok(text) => {
                    self.rest.push_str(text);
                    start = self.partial.len();
                    break;
                }
                Err(error) => {
                    let valid = error.valid_up_to();
                    if let Ok(text) = std::str::from_utf8(&self.partial[start..start + valid]) {
                        self.rest.push_str(text);
                    }
                    match error.error_len() {
                        // The character is not all here yet.
                        None => {
                            start += valid;
                            break;
                        }
                        // Bytes that are not a character: the replacement
                        // character takes their place.
                        Some(length) => {
                            self.rest.push('\u{FFFD}');
                            start += valid + length;
                        }
                    }
                }
            }
        }
        self.partial.drain(..start);

        let mut rest = self.rest.as_str();
        while let Some(end) = rest.find('\n') {
            let (line, tail) = rest.split_at(end);
            if !on_line(line) {
                self.rest = rest.to_string();
                return false;
            }
            rest = &tail[1..];
        }
        self.rest = rest.to_string();
        true
    }

    /// The text after the last line break.
    fn rest(&self) -> &str {
        &self.rest
    }
}

/// Reads a streamed answer into `lines`, handing every whole line to
/// `on_line`. Returns whether the caller asked to stop.
fn stream_lines(
    response: &mut dyn Response,
    lines: &mut Lines,
    on_line: &mut dyn FnMut(&str) -> bool,
) -> Result<bool, TransportError> {
    let mut stopped = false;
    response.read(&mut |chunk| {
        if !lines.push(chunk, on_line) {
            stopped = true;
            return false;
        }
        true
    })?;
    Ok(stopped)
}

/// One `data:` line of an OpenAI-style stream: the new text of the answer.
fn openai_line(line: &str, on_text: &mut dyn FnMut(&str) -> bool) -> bool {
    let Some(payload) = line.strip_prefix("data: ") else {
        return true;
    };
    if payload == "[DONE]" {
        return true;
    }
    let Ok(data) = json::parse(payload) else {
        return true;
    };
    let text = data
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|choices| choices.first())
        .and_then(|choice| choice.get("delta"))
        .and_then(|delta| delta.get("content"));
    match text {
        Some(text) if truthy(text) => on_text(&display(text)),
        _ => true,
    }
}

/// One `data:` line of a Gemini stream: the text of the first part of the
/// first candidate.
/// How thinking is turned down, per model family. Gemini 2.x takes a token
/// budget (0 = off). Gemini 3.x dropped the budget for a level: "minimal"
/// is the floor on 3.6 Flash and 3.1 Flash-Lite (both confirmed live), but
/// 3.8 Flash rejects "minimal" outright ("Thinking level MINIMAL is not
/// supported for this model") and takes "low". Pro models keep their
/// default. Mirrors `thinkingConfigFor` in src/lib/ai/gemini.ts.
fn gemini_thinking(model: &str) -> Option<Value> {
    if contains_ignore_case(model, "pro") {
        return None;
    }
    let lower = model.to_ascii_lowercase();
    let generation_three_plus = lower
        .strip_prefix("gemini-")
        .and_then(|rest| rest.chars().next())
        .is_some_and(|digit| ('3'..='9').contains(&digit));
    if generation_three_plus {
        let level = if lower == "gemini-3.8-flash" {
            "low"
        } else {
            "minimal"
        };
        return Some(json::object(vec![("thinkingLevel", Value::from(level))]));
    }
    Some(json::object(vec![("thinkingBudget", Value::from(0))]))
}

fn gemini_line(line: &str, on_text: &mut dyn FnMut(&str) -> bool) -> bool {
    match line.strip_prefix("data: ") {
        Some(payload) => gemini_payload(payload, on_text),
        None => true,
    }
}

/// The JSON of one `data:` line of a Gemini stream. A chunk can carry
/// several parts; thought parts are the model's reasoning, never the
/// answer, and are skipped — taking only the first part (as this used to)
/// could yield a thought as if it were the reply. Mirrors `textsOf` in
/// src/lib/ai/gemini.ts.
fn gemini_payload(payload: &str, on_text: &mut dyn FnMut(&str) -> bool) -> bool {
    let Ok(data) = json::parse(payload) else {
        return true;
    };
    let parts = data
        .get("candidates")
        .and_then(Value::as_array)
        .and_then(|candidates| candidates.first())
        .and_then(|candidate| candidate.get("content"))
        .and_then(|content| content.get("parts"))
        .and_then(Value::as_array);
    let Some(parts) = parts else {
        return true;
    };
    let mut keep_going = true;
    for part in parts {
        if part.get("thought").is_some_and(truthy) {
            continue;
        }
        if let Some(Value::String(text)) = part.get("text") {
            if !text.is_empty() {
                keep_going = on_text(text);
                if !keep_going {
                    break;
                }
            }
        }
    }
    keep_going
}

/// The rest of an OpenAI-style stream: an error status, or the lines.
fn finish_openai(
    mut response: Box<dyn Response>,
    label: &str,
    on_text: &mut dyn FnMut(&str) -> bool,
) -> Result<(), ProviderError> {
    let status = response.status();
    let status_text = response.status_text().to_string();
    if !is_ok(status) {
        let body = read_all(response.as_mut()).unwrap_or_default();
        let raw = error_message(&body, &status_text)?;
        return Err(ProviderError {
            message: format!("{label} API error: {raw}"),
            status: Some(status),
            aborted: false,
        });
    }
    let mut filter = ThinkFilter::new();
    let stopped = {
        let mut filtered = |text: &str| {
            let clean = filter.push(text);
            clean.is_empty() || on_text(&clean)
        };
        match stream_lines(response.as_mut(), &mut Lines::new(), &mut |line| {
            openai_line(line, &mut filtered)
        }) {
            Ok(stopped) => stopped,
            Err(error) => return Err(read_error(error)),
        }
    };
    if stopped {
        return Err(ProviderError::aborted());
    }
    let tail = filter.flush();
    if !tail.is_empty() && !on_text(&tail) {
        return Err(ProviderError::aborted());
    }
    Ok(())
}

// --- Gemini ------------------------------------------------------------------

/// Whether a rate-limit message speaks of a quota per day.
fn is_daily(message: &str) -> bool {
    let chars: Vec<char> = message.chars().collect();
    let is = |at: usize, word: &str| {
        chars.get(at..at + word.len()).is_some_and(|window| {
            window
                .iter()
                .zip(word.chars())
                .all(|(a, b)| a.eq_ignore_ascii_case(&b))
        })
    };
    (0..chars.len()).any(|start| {
        is(start, "daily")
            || (is(start, "per") && {
                let mut day = start + 3;
                if chars
                    .get(day)
                    .is_some_and(|c| text::is_space(*c) || *c == '-')
                {
                    day += 1;
                }
                is(day, "day")
            })
    })
}

fn gemini(
    http: &dyn Http,
    request: &AnswerRequest,
    cancel: &Cancel,
    on_text: &mut dyn FnMut(&str) -> bool,
) -> Result<(), ProviderError> {
    let model = clean_model(&request.model);
    let mut contents: Vec<Value> = request
        .messages
        .iter()
        .map(|message| {
            json::object(vec![
                (
                    "role",
                    Value::from(if message.role == Role::Assistant {
                        "model"
                    } else {
                        "user"
                    }),
                ),
                (
                    "parts",
                    Value::Array(vec![json::object(vec![(
                        "text",
                        Value::from(message.content.as_str()),
                    )])]),
                ),
            ])
        })
        .collect();
    let mut parts = Vec::new();
    if let Some(data) = inline_image(request) {
        parts.push(json::object(vec![(
            "inline_data",
            json::object(vec![
                ("mime_type", Value::from(request.mime())),
                ("data", Value::from(data)),
            ]),
        )]));
    }
    parts.push(json::object(vec![(
        "text",
        Value::from(request.prompt.as_str()),
    )]));
    contents.push(json::object(vec![
        ("role", Value::from("user")),
        ("parts", Value::Array(parts)),
    ]));

    // A 404/410 names the model id itself as wrong or retired: ask the
    // listing this key can see for a stand-in and try once more. A 403
    // (the project is refused) is cured by no model choice and keeps its
    // message. Mirrors src/lib/ai/gemini.ts.
    match gemini_attempt(http, request, cancel, on_text, &model, &contents) {
        Err(error) if matches!(error.status, Some(404) | Some(410)) && !error.aborted => {
            match pick_gemini_model(&gemini_listed(http, request, cancel), &model) {
                Some(other) => gemini_attempt(http, request, cancel, on_text, &other, &contents),
                None => Err(error),
            }
        }
        other => other,
    }
}

fn gemini_attempt(
    http: &dyn Http,
    request: &AnswerRequest,
    cancel: &Cancel,
    on_text: &mut dyn FnMut(&str) -> bool,
    model: &str,
    contents: &[Value],
) -> Result<(), ProviderError> {
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{model}:streamGenerateContent?alt=sse"
    );
    // Gemini 3 Flash models think by default, which costs seconds before
    // the first word; thinking is turned down as far as the model allows.
    // Pro models cannot turn it down and keep their default.
    let thinking = gemini_thinking(model);
    let body = |with_thinking: bool, with_sampling: bool| {
        let mut config = vec![(
            "maxOutputTokens",
            Value::from(request.max_tokens.unwrap_or(4096)),
        )];
        if with_sampling {
            config.push(("temperature", Value::from(0.4)));
            config.push(("topP", Value::from(0.95)));
            config.push(("topK", Value::from(40)));
        }
        if with_thinking {
            if let Some(thinking) = &thinking {
                config.push(("thinkingConfig", thinking.clone()));
            }
        }
        json::object(vec![
            ("contents", Value::Array(contents.to_vec())),
            ("generationConfig", json::object(config)),
        ])
        .to_json()
        .into_bytes()
    };
    let send_once = |with_thinking: bool, with_sampling: bool| {
        send(
            http,
            &url,
            vec![
                header("Content-Type", "application/json"),
                header("x-goog-api-key", request.key()),
            ],
            body(with_thinking, with_sampling),
            cancel,
            "Gemini",
        )
    };

    let mut response = send_once(true, true)?;
    // A model variant that rejects the thinking config — or, on the newest
    // models, the deprecated sampling parameters — must not break the
    // answer: step down and ask again. Google's 400 for a refused
    // thinkingBudget does not name the field ("Request contains an invalid
    // argument"), so this keys on the status alone; a 400 from something
    // else simply fails again below after one extra round-trip.
    // Mirrors the ladder in src/lib/ai/gemini.ts.
    if response.status() == 400 && thinking.is_some() {
        response = send_once(false, true)?;
    }
    if response.status() == 400 {
        response = send_once(false, false)?;
    }

    let status = response.status();
    let status_text = response.status_text().to_string();
    if !is_ok(status) {
        let text = read_all(response.as_mut()).unwrap_or_default();
        let raw = error_message(&text, &status_text)?;
        if status == 429 {
            // A 429 is either the daily quota or the far more common
            // per-minute limit; the message says which one it looks like.
            let message = if is_daily(&raw) {
                format!("Gemini free-tier DAILY quota reached for this key. It resets at midnight Pacific Time — another provider answers in the meantime. ({raw})")
            } else {
                format!("Gemini rate limit hit (too many requests in a short time — this is usually per-MINUTE, not per-day). Wait ~30-60s and try again. ({raw})")
            };
            return Err(ProviderError {
                message,
                status: Some(429),
                aborted: false,
            });
        }
        return Err(ProviderError {
            message: format!("Gemini API error: {raw}"),
            status: Some(status),
            aborted: false,
        });
    }

    let mut lines = Lines::new();
    let mut filter = ThinkFilter::new();
    let stopped = {
        let mut filtered = |text: &str| {
            let clean = filter.push(text);
            clean.is_empty() || on_text(&clean)
        };
        match stream_lines(response.as_mut(), &mut lines, &mut |line| {
            gemini_line(line, &mut filtered)
        }) {
            Ok(stopped) => stopped,
            Err(error) => return Err(read_error(error)),
        }
    };
    if stopped {
        return Err(ProviderError::aborted());
    }
    // The last line may have no line break after it.
    if let Some(payload) = lines.rest().strip_prefix("data: ") {
        let mut filtered = |text: &str| {
            let clean = filter.push(text);
            clean.is_empty() || on_text(&clean)
        };
        if !gemini_payload(payload, &mut filtered) {
            return Err(ProviderError::aborted());
        }
    }
    let tail = filter.flush();
    if !tail.is_empty() && !on_text(&tail) {
        return Err(ProviderError::aborted());
    }
    Ok(())
}

/// A whole-body GET (a models listing) read to a string; None when the
/// listing cannot be had — discovery is a retry, never a new failure.
fn get_listing(
    http: &dyn Http,
    url: &str,
    headers: Vec<(String, String)>,
    cancel: &Cancel,
) -> Option<String> {
    let mut response = http
        .send(&HttpRequest {
            method: "GET",
            url: url.to_string(),
            headers,
            body: Vec::new(),
            cancel: cancel.clone(),
        })
        .ok()?;
    if !is_ok(response.status()) {
        return None;
    }
    read_all(response.as_mut()).ok()
}

/// The model ids Google's listing shows this key (minus the `models/`
/// prefix the listing puts on every name).
fn gemini_listed(http: &dyn Http, request: &AnswerRequest, cancel: &Cancel) -> Vec<String> {
    let body = match get_listing(
        http,
        crate::keys::GEMINI_MODELS_URL,
        vec![header("x-goog-api-key", request.key())],
        cancel,
    ) {
        Some(body) => body,
        None => return Vec::new(),
    };
    match json::parse(&body) {
        Ok(value) => value
            .get("models")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.get("name").and_then(Value::as_str))
                    .map(|name| name.strip_prefix("models/").unwrap_or(name).to_string())
                    .collect()
            })
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

/// A stand-in when chat answers 404/410 for the chosen model: a catalog
/// model this key lists first, then the first listed Flash model.
fn pick_gemini_model(listed: &[String], failed: &str) -> Option<String> {
    let pool: Vec<&String> = listed
        .iter()
        .filter(|id| id.as_str() != failed && id.starts_with("gemini-"))
        .collect();
    for model in Provider::Gemini.models() {
        if pool.iter().any(|id| id.as_str() == model.id) {
            return Some(model.id.to_string());
        }
    }
    pool.iter()
        .find(|id| id.to_lowercase().contains("flash"))
        .or_else(|| pool.first())
        .map(|id| id.to_string())
}

// --- Groq --------------------------------------------------------------------

const GROQ_NOTE: &str = "[Note: a screenshot was attached, but Groq models don't support image input yet — please ask the user to describe what's on screen, or switch to Gemini/OpenRouter for screen analysis.]";

fn groq(
    http: &dyn Http,
    request: &AnswerRequest,
    cancel: &Cancel,
    on_text: &mut dyn FnMut(&str) -> bool,
) -> Result<(), ProviderError> {
    // Groq has no model that can look at an image. Sending one is an error
    // the API would raise, so the model is told instead that it cannot see.
    let prompt = if request.has_image() {
        format!("{GROQ_NOTE}\n\n{}", request.prompt)
    } else {
        request.prompt.clone()
    };
    let mut messages = history(request);
    messages.push(user_message(Value::from(prompt)));
    let mut body = vec![
        ("model", Value::from(request.model.as_str())),
        (
            "max_tokens",
            Value::from(request.max_tokens.unwrap_or(4096)),
        ),
        ("temperature", Value::from(0.5)),
        ("stream", Value::from(true)),
        ("messages", Value::Array(messages)),
    ];
    // gpt-oss models think before they answer, and that hidden reasoning
    // delays the first word; they reject any effort but these three.
    if let Some(effort) = request.reasoning_effort {
        if request.model.contains("gpt-oss") {
            body.push(("reasoning_effort", Value::from(effort.name())));
        }
    }
    let response = send(
        http,
        "https://api.groq.com/openai/v1/chat/completions",
        vec![
            header("Authorization", &format!("Bearer {}", request.key())),
            header("Content-Type", "application/json"),
        ],
        json::object(body).to_json().into_bytes(),
        cancel,
        "Groq",
    )?;
    finish_openai(response, "Groq", on_text)
}

// --- OpenAI ------------------------------------------------------------------

fn openai(
    http: &dyn Http,
    request: &AnswerRequest,
    cancel: &Cancel,
    on_text: &mut dyn FnMut(&str) -> bool,
) -> Result<(), ProviderError> {
    let mut content = Vec::new();
    if let Some(url) = image_url(request) {
        content.push(image_part(&url));
    }
    content.push(text_part(&request.prompt));
    let mut messages = history(request);
    messages.push(user_message(Value::Array(content)));
    let body = json::object(vec![
        ("model", Value::from(request.model.as_str())),
        (
            "max_tokens",
            Value::from(request.max_tokens.unwrap_or(4096)),
        ),
        ("temperature", Value::from(0.5)),
        ("stream", Value::from(true)),
        ("messages", Value::Array(messages)),
    ]);
    let response = send(
        http,
        "https://api.openai.com/v1/chat/completions",
        vec![
            header("Authorization", &format!("Bearer {}", request.key())),
            header("Content-Type", "application/json"),
        ],
        body.to_json().into_bytes(),
        cancel,
        "OpenAI",
    )?;
    finish_openai(response, "OpenAI", on_text)
}

// --- OpenRouter --------------------------------------------------------------

fn openrouter(
    http: &dyn Http,
    request: &AnswerRequest,
    cancel: &Cancel,
    on_text: &mut dyn FnMut(&str) -> bool,
) -> Result<(), ProviderError> {
    let key = request.api_key.as_deref().unwrap_or("");
    if text::trim(key).is_empty() {
        return Err(ProviderError::plain(
            "OpenRouter API key missing. Get a free API key at openrouter.ai/keys",
        ));
    }
    // A model that is no longer in the free list is answered by the router.
    let requested = if request.model.is_empty() {
        "openrouter/auto"
    } else {
        request.model.as_str()
    };
    let model = if Provider::OpenRouter.has_model(requested) {
        requested
    } else {
        "openrouter/auto"
    };
    let mut messages = history(request);
    let content = match image_url(request) {
        Some(url) => Value::Array(vec![text_part(&request.prompt), image_part(&url)]),
        None => Value::from(request.prompt.as_str()),
    };
    messages.push(user_message(content));
    let body = json::object(vec![
        ("model", Value::from(model)),
        ("messages", Value::Array(messages)),
        ("stream", Value::from(true)),
        (
            "max_tokens",
            Value::from(request.max_tokens.unwrap_or(8192)),
        ),
        ("temperature", Value::from(0.7)),
    ]);
    let response = send(
        http,
        "https://openrouter.ai/api/v1/chat/completions",
        vec![
            header("Authorization", &format!("Bearer {}", text::trim(key))),
            header("Content-Type", "application/json"),
            header("HTTP-Referer", "https://github.com/ashish231309/CloakIQ"),
            header("X-Title", "CloakIQ"),
        ],
        body.to_json().into_bytes(),
        cancel,
        "OpenRouter",
    )?;
    let status = response.status();
    if status == 401 {
        return Err(ProviderError {
            message: "Invalid OpenRouter API key. Get a free API key at openrouter.ai/keys"
                .to_string(),
            status: Some(401),
            aborted: false,
        });
    }
    finish_openai(response, "OpenRouter", on_text)
}

// --- Grok --------------------------------------------------------------------

fn grok(
    http: &dyn Http,
    request: &AnswerRequest,
    cancel: &Cancel,
    on_text: &mut dyn FnMut(&str) -> bool,
) -> Result<(), ProviderError> {
    // Every current Grok chat model can look at an image.
    let content = match image_url(request) {
        Some(url) => Value::Array(vec![image_part(&url), text_part(&request.prompt)]),
        None => Value::from(request.prompt.as_str()),
    };
    let mut messages = history(request);
    messages.push(user_message(content));
    let body = json::object(vec![
        ("model", Value::from(request.model.as_str())),
        (
            "max_tokens",
            Value::from(request.max_tokens.unwrap_or(4096)),
        ),
        ("temperature", Value::from(0.6)),
        ("stream", Value::from(true)),
        ("messages", Value::Array(messages)),
    ]);
    let response = send(
        http,
        "https://api.x.ai/v1/chat/completions",
        vec![
            header("Authorization", &format!("Bearer {}", request.key())),
            header("Content-Type", "application/json"),
        ],
        body.to_json().into_bytes(),
        cancel,
        "Grok",
    )?;
    finish_openai(response, "Grok", on_text)
}

// --- NVIDIA ------------------------------------------------------------------

const NVIDIA_NOTE: &str = "[Note: User shared a screenshot but this model doesn't support images. Please ask them to describe what they see.]";

/// The address the Electron app's NVIDIA proxy posts to.
pub const NVIDIA_URL: &str = "https://integrate.api.nvidia.com/v1/chat/completions";

fn nvidia(
    http: &dyn Http,
    request: &AnswerRequest,
    cancel: &Cancel,
    on_text: &mut dyn FnMut(&str) -> bool,
) -> Result<(), ProviderError> {
    // A 404/410 says the model is not there (any more) on this account:
    // NVIDIA retires free-endpoint models without notice and the catalog
    // is a snapshot. Ask the account's own listing for a stand-in and ask
    // that instead; anything else is the chain's business, as before.
    // Mirrors src/lib/ai/nvidia.ts.
    match proxied_openai(http, request, cancel, on_text, NVIDIA_URL, "NVIDIA") {
        Err(error) if matches!(error.status, Some(404) | Some(410)) && !error.aborted => {
            match pick_nvidia_model(
                &nvidia_listed(http, request, cancel),
                &clean_model(&request.model),
            ) {
                Some(model) => {
                    let mut retry = request.clone();
                    retry.model = model;
                    proxied_openai(http, &retry, cancel, on_text, NVIDIA_URL, "NVIDIA")
                }
                None => Err(error),
            }
        }
        other => other,
    }
}

/// The model ids NVIDIA's listing shows this account (the read its key
/// test makes).
fn nvidia_listed(http: &dyn Http, request: &AnswerRequest, cancel: &Cancel) -> Vec<String> {
    let body = match get_listing(
        http,
        crate::keys::NVIDIA_MODELS_URL,
        vec![header(
            "Authorization",
            &format!("Bearer {}", request.key()),
        )],
        cancel,
    ) {
        Some(body) => body,
        None => return Vec::new(),
    };
    match json::parse(&body) {
        Ok(value) => value
            .get("data")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.get("id").and_then(Value::as_str))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

/// A stand-in when the chosen model answers 404/410: a catalog model this
/// account lists (the confirmed-callable ones) first, then the first
/// listed chat model that is not an embedding/rerank model.
fn pick_nvidia_model(listed: &[String], failed: &str) -> Option<String> {
    for model in Provider::Nvidia.models() {
        if model.id != failed && listed.iter().any(|id| id.as_str() == model.id) {
            return Some(model.id.to_string());
        }
    }
    listed
        .iter()
        .find(|id| {
            let lower = id.to_lowercase();
            id.as_str() != failed && !lower.contains("embed") && !lower.contains("rerank")
        })
        .cloned()
}

/// The address the Electron app's Requesty proxy posts to.
pub const REQUESTY_URL: &str = "https://router.requesty.ai/v1/chat/completions";

fn requesty(
    http: &dyn Http,
    request: &AnswerRequest,
    cancel: &Cancel,
    on_text: &mut dyn FnMut(&str) -> bool,
) -> Result<(), ProviderError> {
    proxied_openai(http, request, cancel, on_text, REQUESTY_URL, "Requesty")
}

/// The address the Electron app's Cohere proxy posts to.
pub const COHERE_URL: &str = "https://api.cohere.ai/compatibility/v1/chat/completions";

fn cohere(
    http: &dyn Http,
    request: &AnswerRequest,
    cancel: &Cancel,
    on_text: &mut dyn FnMut(&str) -> bool,
) -> Result<(), ProviderError> {
    proxied_openai(http, request, cancel, on_text, COHERE_URL, "Cohere")
}

/// The address the Electron app's Hugging Face proxy posts to.
pub const HUGGINGFACE_URL: &str = "https://router.huggingface.co/v1/chat/completions";

fn hugging_face(
    http: &dyn Http,
    request: &AnswerRequest,
    cancel: &Cancel,
    on_text: &mut dyn FnMut(&str) -> bool,
) -> Result<(), ProviderError> {
    proxied_openai(
        http,
        request,
        cancel,
        on_text,
        HUGGINGFACE_URL,
        "Hugging Face",
    )
}

/// An OpenAI-shaped provider reached through the Electron main-process
/// proxy: one whole-body answer, never streamed.
fn proxied_openai(
    http: &dyn Http,
    request: &AnswerRequest,
    cancel: &Cancel,
    on_text: &mut dyn FnMut(&str) -> bool,
    url: &str,
    label: &str,
) -> Result<(), ProviderError> {
    let prompt = if request.has_image() {
        format!("{NVIDIA_NOTE}\n\n{}", request.prompt)
    } else {
        request.prompt.clone()
    };
    let mut messages = history(request);
    messages.push(user_message(Value::from(prompt)));
    let body = json::object(vec![
        ("model", Value::from(clean_model(&request.model))),
        ("messages", Value::Array(messages)),
        ("temperature", Value::from(0.7)),
        ("top_p", Value::from(0.9)),
        (
            "max_tokens",
            Value::from(request.max_tokens.unwrap_or(4096)),
        ),
        ("stream", Value::from(false)),
    ]);
    let mut response = send(
        http,
        url,
        vec![
            header("Content-Type", "application/json"),
            header("Authorization", &format!("Bearer {}", request.key())),
        ],
        body.to_json().into_bytes(),
        cancel,
        label,
    )?;
    let status = response.status();
    // The proxy hands the whole body over at once: a failure while it is
    // read is a failure of the request.
    let data = read_all(response.as_mut()).map_err(|error| transport_error(error, label))?;
    if !is_ok(status) {
        return Err(ProviderError {
            message: extract_api_error_message(&data, label, status),
            status: Some(status),
            aborted: false,
        });
    }
    let value = json::parse(&data).map_err(|_| ProviderError::plain(json_syntax_message(&data)))?;
    if value.is_null() {
        return Err(ProviderError::plain(
            "Cannot read properties of null (reading 'choices')",
        ));
    }
    let content = value
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|choices| choices.first())
        .and_then(|choice| choice.get("message"))
        .and_then(|message| message.get("content"));
    match content {
        Some(content) if truthy(content) => {
            let clean = strip_think(&display(content));
            if clean.is_empty() {
                Err(ProviderError::plain(&format!(
                    "No content in {label} response"
                )))
            } else if on_text(&clean) {
                Ok(())
            } else {
                Err(ProviderError::aborted())
            }
        }
        _ => Err(ProviderError::plain(&format!(
            "No content in {label} response"
        ))),
    }
}

// --- Anthropic ---------------------------------------------------------------

/// The address the Electron app's Anthropic proxy posts to.
pub const ANTHROPIC_URL: &str = "https://api.anthropic.com/v1/messages";

fn anthropic(
    http: &dyn Http,
    request: &AnswerRequest,
    cancel: &Cancel,
    on_text: &mut dyn FnMut(&str) -> bool,
) -> Result<(), ProviderError> {
    let mut content = Vec::new();
    if let Some(data) = inline_image(request) {
        content.push(json::object(vec![
            ("type", Value::from("image")),
            (
                "source",
                json::object(vec![
                    ("type", Value::from("base64")),
                    ("media_type", Value::from(request.mime())),
                    ("data", Value::from(data)),
                ]),
            ),
        ]));
    }
    content.push(text_part(&request.prompt));
    let mut messages = history(request);
    messages.push(user_message(Value::Array(content)));
    let body = json::object(vec![
        ("model", Value::from(clean_model(&request.model))),
        (
            "max_tokens",
            Value::from(request.max_tokens.unwrap_or(4096)),
        ),
        ("stream", Value::from(false)),
        ("messages", Value::Array(messages)),
        ("temperature", Value::from(0.7)),
    ]);
    let mut response = send(
        http,
        ANTHROPIC_URL,
        vec![
            header("Content-Type", "application/json"),
            header("x-api-key", request.key()),
            header("anthropic-version", "2023-06-01"),
        ],
        body.to_json().into_bytes(),
        cancel,
        "Anthropic",
    )?;
    let status = response.status();
    let data = read_all(response.as_mut()).map_err(|error| transport_error(error, "Anthropic"))?;
    if !is_ok(status) {
        return Err(ProviderError {
            message: extract_api_error_message(&data, "Anthropic", status),
            status: Some(status),
            aborted: false,
        });
    }
    let value = json::parse(&data).map_err(|_| ProviderError::plain(json_syntax_message(&data)))?;
    if value.is_null() {
        return Err(ProviderError::plain(
            "Cannot read properties of null (reading 'content')",
        ));
    }
    // Every text block, in order: a thinking block may come first, and
    // reading only block [0] would take the model's working for the reply
    // (or nothing at all). Thinking blocks are skipped here.
    let joined: String = value
        .get("content")
        .and_then(Value::as_array)
        .map(|blocks| {
            blocks
                .iter()
                .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|block| block.get("text").and_then(Value::as_str))
                .collect()
        })
        .unwrap_or_default();
    let clean = strip_think(&joined);
    if clean.is_empty() {
        Err(ProviderError::plain("No content in Anthropic response"))
    } else if on_text(&clean) {
        Ok(())
    } else {
        Err(ProviderError::aborted())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flag_made_from_other_flags_follows_all_of_them() {
        let user = Cancel::new();
        let lost = Cancel::new();
        let both = user.or(&[&lost]);
        assert!(!both.is_cancelled());
        lost.cancel();
        assert!(both.is_cancelled());
        assert!(!user.is_cancelled());

        let other = Cancel::new();
        let chained = both.or(&[&other]);
        assert!(chained.is_cancelled());
        let chained = user.or(&[&other]);
        assert!(!chained.is_cancelled());
        user.cancel();
        assert!(chained.is_cancelled());
        assert!(user.is_cancelled());
        assert!(Cancel::cancelled().is_cancelled());
        assert!(!Cancel::new().is_cancelled());
    }

    #[test]
    fn a_name_or_a_number_is_read_the_way_javascript_reads_it() {
        assert!(truthy(&Value::from("x")));
        assert!(!truthy(&Value::from("")));
        assert!(!truthy(&Value::Null));
        assert!(truthy(&Value::from(1.0)));
        assert!(!truthy(&Value::from(0.0)));
        assert!(truthy(&Value::Array(vec![])));
        assert_eq!(display(&Value::from("text")), "text");
        assert_eq!(display(&Value::from(42.0)), "42");
        assert_eq!(display(&Value::from(12.5)), "12.5");
        assert_eq!(display(&Value::Null), "null");
        assert_eq!(display(&Value::from(true)), "true");
        assert_eq!(
            display(&json::object(vec![("a", Value::from(1.0))])),
            "[object Object]"
        );
        assert_eq!(
            display(&Value::Array(vec![
                Value::from("a"),
                Value::Null,
                Value::from(2.0)
            ])),
            "a,,2"
        );
    }

    #[test]
    fn an_error_message_comes_from_the_body_or_the_status_text() {
        assert_eq!(
            error_message(r#"{"error":{"message":"bad key"}}"#, "Unauthorized").unwrap(),
            "bad key"
        );
        assert_eq!(
            error_message("not json", "Bad Request").unwrap(),
            "Bad Request"
        );
        assert_eq!(
            error_message(r#"{"error":{}}"#, "Bad Request").unwrap(),
            "Bad Request"
        );
        assert_eq!(
            error_message(r#"{"error":{"message":""}}"#, "X").unwrap(),
            "X"
        );
        assert_eq!(
            error_message(r#"{"error":{"message":123}}"#, "X").unwrap(),
            "123"
        );
        assert_eq!(error_message("null", "X").unwrap_err().status, None);
        assert_eq!(
            extract_api_error_message(r#"{"error":{"type":"overloaded"}}"#, "NVIDIA", 503),
            "NVIDIA API error: overloaded"
        );
        assert_eq!(
            extract_api_error_message(r#"{"detail":"down"}"#, "Anthropic", 502),
            "Anthropic API error: down"
        );
        assert_eq!(
            extract_api_error_message(r#"{"error":{"message":"  "}}"#, "NVIDIA", 418),
            "NVIDIA API error (status 418)"
        );
        assert_eq!(
            extract_api_error_message("not json", "NVIDIA", 500),
            "NVIDIA API error (status 500)"
        );
    }

    #[test]
    fn a_character_cut_in_two_is_put_together_again() {
        let mut lines = Lines::new();
        let text = "one\ntwé\n三\n";
        let bytes = text.as_bytes();
        let mut seen: Vec<String> = Vec::new();
        for byte in bytes.chunks(1) {
            assert!(lines.push(byte, &mut |line| {
                seen.push(line.to_string());
                true
            }));
        }
        assert_eq!(seen, ["one", "twé", "三"]);
        assert_eq!(lines.rest(), "");
        // Bytes that are not a character become the replacement character.
        let mut lines = Lines::new();
        lines.push(&[b'a', 0xff, b'b', b'\n'], &mut |_| true);
        assert_eq!(lines.rest(), "");
        // A line that is not finished stays for the next piece.
        let mut lines = Lines::new();
        lines.push(b"data: {\"a\":", &mut |_| true);
        assert_eq!(lines.rest(), "data: {\"a\":");
    }

    #[test]
    fn a_daily_quota_is_told_from_a_per_minute_limit() {
        // The pattern is not anchored: "superday" holds "perday".
        for message in [
            "quota per day",
            "Per-Day",
            "PERDAY",
            "daily limit",
            "per\u{a0}day",
            "superday",
        ] {
            assert!(is_daily(message), "{message}");
        }
        for message in ["per minute", "rate limit", "per  day", "per--day", "today"] {
            assert!(!is_daily(message), "{message}");
        }
    }

    #[test]
    fn only_the_piece_between_the_first_two_commas_is_an_image() {
        let with_image = |data: &str| AnswerRequest {
            base64_image: Some(data.to_string()),
            ..AnswerRequest::default()
        };
        assert_eq!(
            inline_image(&with_image("data:image/png;base64,iVBORw0KGgo=")),
            Some("iVBORw0KGgo=")
        );
        assert_eq!(
            inline_image(&with_image("iVBORw0KGgo=")),
            Some("iVBORw0KGgo=")
        );
        assert_eq!(inline_image(&with_image("a,b,c")), Some("b"));
        assert_eq!(inline_image(&with_image("data:image/png;base64,")), None);
        assert_eq!(inline_image(&with_image(",")), None);
        assert_eq!(inline_image(&with_image("")), None);
        assert_eq!(inline_image(&AnswerRequest::default()), None);
        assert!(!AnswerRequest::default().has_image());
        assert!(with_image("x").has_image());
    }

    #[test]
    fn a_model_name_is_sent_without_spaces() {
        assert_eq!(clean_model("  gemini / 3.6\tflash "), "gemini/3.6flash");
        assert!(contains_ignore_case("gemini-3.1-PRO", "pro"));
        assert!(!contains_ignore_case("gemini-3.6-flash", "pro"));
    }

    #[test]
    fn think_blocks_are_stripped_from_answers() {
        // Mirrors tests/ai/thinkFilter.test.ts (stripThink).
        assert_eq!(
            strip_think("plain <div>text</div>"),
            "plain <div>text</div>"
        );
        assert_eq!(strip_think("<think>secret</think>answer"), "answer");
        assert_eq!(strip_think("pre <THINK>mid</think> post"), "pre  post");
        assert_eq!(strip_think("<think>never closed"), "");
        assert_eq!(strip_think("<antml:thinking>x</antml:thinking>y"), "y");
        assert_eq!(strip_think("a</think>b"), "ab");
        // A tag split across stream chunks is still caught.
        let mut filter = ThinkFilter::new();
        assert_eq!(filter.push("<thi"), "");
        assert_eq!(filter.push("nk>secret</thi"), "");
        assert_eq!(filter.push("nk>answer"), "answer");
        assert_eq!(filter.flush(), "");
    }
}

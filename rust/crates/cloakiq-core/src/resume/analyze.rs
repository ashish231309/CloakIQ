//! Sends the extracted resume to the user's own AI provider and turns the
//! answer into a candidate profile.
//!
//! Ported from `src/lib/resume/analyze.ts`.
//!
//! - The app's own provider chain answers: the user's provider and model
//!   first, and the fallback to another configured provider comes with it.
//! - Every model call has its own timeout and stops when the caller raises
//!   the cancel flag (the Cancel button).
//! - Resume text and API keys are never written anywhere but the request.

use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use crate::ai::{ApiKeys, FallbackEvent, FallbackReason, Health};
use crate::catalog::{Provider, FALLBACK_ORDER};
use crate::chain::{self, ChainError, ChainRequest};
use crate::provider::{AnswerRequest, Cancel, Http};
use crate::regex::Regex;
use crate::resume::{parse, prompt, ErrorCode, Extracted, ResumeError, AI_TIMEOUT};
use crate::store::{CandidateProfile, Settings};
use crate::text::{trim, utf16_len, utf16_slice};

/// The most tokens one call may answer with: the lowest ceiling across the
/// providers a fallback might land on.
const MAX_TOKENS: u32 = 4096;
/// A resume profile is about 3 KB; a longer answer is a runaway and the
/// stream is stopped.
const MAX_ANSWER_CHARS: usize = 60_000;
/// How many characters of a transcribed scan are put together.
const MAX_SCAN_CHARS: usize = 30_000;
/// A page of a scan with fewer non-space characters than this is not text.
const MIN_PAGE_CHARS: usize = 20;

/// Why a provider other than the intended one answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderReason {
    /// The chosen provider cannot see images.
    Vision,
    /// The chosen provider is out of quota.
    Quota,
    /// The chosen provider failed.
    Error,
}

impl ProviderReason {
    pub fn as_str(self) -> &'static str {
        match self {
            ProviderReason::Vision => "vision",
            ProviderReason::Quota => "quota",
            ProviderReason::Error => "error",
        }
    }
}

/// The provider and model that answer, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderInfo {
    pub provider: Provider,
    pub label: String,
    pub model: String,
    /// Why this provider; `None` when it is the intended one.
    pub reason: Option<ProviderReason>,
}

/// What [`analyze_resume`] needs to make its calls.
pub struct AnalyzeOptions<'a> {
    /// What the user has set: which providers may answer, and with what.
    pub settings: &'a Settings,
    /// The network the providers talk over.
    pub http: &'a dyn Http,
    /// What the app remembers about providers that failed.
    pub health: &'a mut Health,
    /// Raised when the user presses Cancel.
    pub cancel: Cancel,
    /// Called when the analysis starts, and again if another provider takes
    /// over.
    pub on_provider: Option<&'a mut dyn FnMut(&ProviderInfo)>,
    /// Called with a sub-status, such as "Reading page 2 of 3".
    pub on_note: Option<&'a mut dyn FnMut(&str)>,
    /// How long one model call may take.
    pub timeout: Duration,
    /// The time the request is made, in milliseconds since the epoch.
    pub now: f64,
}

impl<'a> AnalyzeOptions<'a> {
    /// The options with nothing to report and the usual timeout.
    pub fn new(
        settings: &'a Settings,
        http: &'a dyn Http,
        health: &'a mut Health,
        cancel: Cancel,
        now: f64,
    ) -> AnalyzeOptions<'a> {
        AnalyzeOptions {
            settings,
            http,
            health,
            cancel,
            on_provider: None,
            on_note: None,
            timeout: AI_TIMEOUT,
            now,
        }
    }
}

/// What an analysis produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalyzeResult {
    pub profile: CandidateProfile,
    /// The provider that actually answered, which is not the intended one
    /// after a quota or vision fallback.
    pub provider: ProviderInfo,
}

/// The provider that should answer: the user's active one if it is usable,
/// else the best configured one.
pub fn plan_provider(settings: &Settings, needs_vision: bool) -> Result<ProviderInfo, ResumeError> {
    let usable = settings.usable_keys();
    if usable.is_empty() {
        return Err(ResumeError::new(
            ErrorCode::NoKey,
            "Resume analysis needs an AI API key. Add one first.",
            false,
        ));
    }
    // Groq and NVIDIA have no image-capable model.
    let capable: Vec<Provider> = usable
        .iter()
        .map(|(provider, _)| *provider)
        .filter(|provider| provider.sees_images())
        .collect();
    if needs_vision && capable.is_empty() {
        return Err(ResumeError::new(
            ErrorCode::NoVisionKey,
            "Scanned and image resumes need a provider that can read images: add a Gemini, OpenAI, Anthropic, OpenRouter or Grok key. (Groq and NVIDIA can't.) Text resumes (PDF, Word or .txt) work with any provider.",
            false,
        ));
    }
    let pool: Vec<Provider> = if needs_vision {
        capable
    } else {
        usable.iter().map(|(provider, _)| *provider).collect()
    };
    let active = Provider::from_name(&settings.active_provider).filter(|it| pool.contains(it));
    if let Some(active) = active {
        let model = if settings.active_model.is_empty() {
            active.default_model()
        } else {
            &settings.active_model
        };
        return Ok(ProviderInfo {
            provider: active,
            label: active.label().to_string(),
            model: model.to_string(),
            reason: None,
        });
    }
    let best = FALLBACK_ORDER
        .iter()
        .copied()
        .find(|provider| pool.contains(provider))
        .or_else(|| pool.first().copied())
        .unwrap_or(usable[0].0);
    Ok(ProviderInfo {
        provider: best,
        label: best.label().to_string(),
        model: best.default_model().to_string(),
        reason: None,
    })
}

fn timeout_error(timeout: Duration) -> ResumeError {
    ResumeError::new(
        ErrorCode::Timeout,
        format!(
            "The AI took longer than {} seconds to answer. Try again, or pick a faster model in Settings.",
            (timeout.as_millis() as f64 / 1000.0).round()
        ),
        true,
    )
}

const RATE_LIMIT: &str = r"\b429\b|rate.?limit|too many requests|quota|resource.?exhausted|insufficient.{0,12}(credit|quota|funds)|billing";
// The last alternative is how the Rust app's own transport says that
// nothing answered; the others are what `fetch` and Node say.
const OFFLINE: &str = r"failed to fetch|networkerror|load failed|network request failed|fetch failed|network error|ERR_INTERNET_DISCONNECTED|ERR_NETWORK|ENOTFOUND|ECONNREFUSED|ECONNRESET|getaddrinfo|could not be reached";
const AUTH: &str = r"api[\s_-]?key|unauthori[sz]ed|authentication|permission.?denied|forbidden|invalid.{0,24}(token|credential)|\b401\b|\b403\b";
const MODEL: &str =
    r"model.{0,30}(not found|not available|does not exist|unavailable|no longer)|\b404\b|not_found";

fn matches(pattern: &str, text: &str) -> bool {
    Regex::new(pattern, true)
        .expect("an error pattern")
        .is_match(text)
}

/// What a failed call tells the user.
fn map_ai_error(error: &ChainError, label: &str) -> ResumeError {
    let (raw, rate_limited, unreachable) = match error {
        // Only the first line is the provider's own words: it is the failure
        // that caused all the others. The lines the app adds itself ("Also
        // tried", "No other provider is configured — add a second API key")
        // are not, and the Electron app's own hint would turn every failure
        // into a rejected key when only one provider is configured.
        ChainError::AllFailed(message) => (
            message.lines().next().unwrap_or("").to_string(),
            false,
            false,
        ),
        ChainError::Stopped(error) => (
            error.message.clone(),
            error.status == Some(429),
            error.status == Some(0),
        ),
    };
    if rate_limited || matches(RATE_LIMIT, &raw) {
        return ResumeError::new(
            ErrorCode::RateLimit,
            format!("{label} is rate-limited or out of quota right now (free tiers allow only a few requests a minute). Wait a minute and try again, or add another provider's key."),
            true,
        );
    }
    if unreachable || matches(OFFLINE, &raw) {
        return ResumeError::new(
            ErrorCode::Offline,
            format!("Couldn't reach {label}. Check your internet connection and try again."),
            true,
        );
    }
    if matches(AUTH, &raw) {
        return ResumeError::new(
            ErrorCode::Auth,
            format!("{label} rejected your API key. Check it in API Setup (or add a different provider's key) and try again."),
            false,
        );
    }
    if matches(MODEL, &raw) {
        return ResumeError::new(
            ErrorCode::Model,
            format!("{label} says the selected model isn't available for this key. Choose another model in Settings and try again."),
            false,
        );
    }
    let detail = if raw.is_empty() {
        ".".to_string()
    } else {
        format!(": {}", parse::redact_for_display(&raw, 140))
    };
    ResumeError::new(
        ErrorCode::AiFailed,
        format!("{label} couldn't analyze the resume{detail} Please try again."),
        true,
    )
}

/// One model call.
struct Call {
    prompt: String,
    /// A JPEG data URL.
    image: Option<String>,
}

struct Answer {
    text: String,
    used: ProviderInfo,
}

struct Ctx<'o, 'a> {
    opts: &'o mut AnalyzeOptions<'a>,
    keys: ApiKeys,
    plan: ProviderInfo,
    timeout: Duration,
}

fn call_model(ctx: &mut Ctx<'_, '_>, call: &Call) -> Result<Answer, ResumeError> {
    if ctx.opts.cancel.is_cancelled() {
        return Err(ResumeError::cancelled());
    }
    // The call stops when the user stops it, or when its time is up. A
    // thread raises the second flag, and ends as soon as the call is over.
    let deadline = Cancel::new();
    let cancel = ctx.opts.cancel.or(&[&deadline]);
    let (done, wait) = mpsc::channel::<()>();
    let flag = deadline.clone();
    let timeout = ctx.timeout;
    let timer = thread::Builder::new()
        .name("resume-deadline".to_string())
        .spawn(move || {
            if let Err(mpsc::RecvTimeoutError::Timeout) = wait.recv_timeout(timeout) {
                flag.cancel();
            }
        })
        .ok();

    let answer = AnswerRequest {
        prompt: call.prompt.clone(),
        messages: Vec::new(),
        model: ctx.plan.model.clone(),
        api_key: ctx.keys.get(&ctx.plan.provider).cloned(),
        max_tokens: Some(MAX_TOKENS),
        base64_image: call.image.clone(),
        mime_type: call.image.as_ref().map(|_| "image/jpeg".to_string()),
        reasoning_effort: None,
    };
    let chain = ChainRequest {
        primary: ctx.plan.provider,
        answer: &answer,
        keys: &ctx.keys,
        enabled: ctx.opts.settings.auto_switch_provider,
        speed: None,
        speed_at: None,
        now: ctx.opts.now,
        cancel: cancel.clone(),
    };
    let mut used = ctx.plan.clone();
    let mut out = String::new();
    let mut too_long = false;
    let result = {
        let AnalyzeOptions {
            http,
            health,
            on_provider,
            ..
        } = &mut *ctx.opts;
        chain::stream_with_fallback(
            *http,
            &chain,
            health,
            &mut |_| {},
            &mut |event: &FallbackEvent| {
                used = ProviderInfo {
                    provider: event.to,
                    label: event.to.label().to_string(),
                    model: event.to.default_model().to_string(),
                    reason: Some(match event.reason {
                        FallbackReason::Vision => ProviderReason::Vision,
                        FallbackReason::Quota => ProviderReason::Quota,
                        _ => ProviderReason::Error,
                    }),
                };
                if let Some(on_provider) = on_provider.as_mut() {
                    on_provider(&used);
                }
            },
            &mut |text: &str| {
                out.push_str(text);
                if utf16_len(&out) > MAX_ANSWER_CHARS {
                    too_long = true;
                    return false;
                }
                true
            },
        )
    };
    drop(done);
    if let Some(timer) = timer {
        let _ = timer.join();
    }

    match result {
        // The whole answer came before anything stopped it.
        Ok(()) => Ok(Answer { text: out, used }),
        Err(error) => {
            if ctx.opts.cancel.is_cancelled() {
                Err(ResumeError::cancelled())
            } else if deadline.is_cancelled() {
                Err(timeout_error(ctx.timeout))
            } else if too_long {
                // A runaway answer is cut off where it is and read like
                // any other: it will not parse, and that is what the user
                // is told.
                Ok(Answer { text: out, used })
            } else {
                Err(map_ai_error(&error, &ctx.plan.label))
            }
        }
    }
}

/// Runs a prompt that must produce the profile JSON; one automatic retry
/// if the answer is unusable.
fn structure(
    ctx: &mut Ctx<'_, '_>,
    make: &dyn Fn(bool) -> Call,
) -> Result<(CandidateProfile, ProviderInfo), ResumeError> {
    let mut last: Option<ResumeError> = None;
    for attempt in 0..2 {
        let answer = call_model(ctx, &make(attempt > 0))?;
        match parse::parse_resume_response(&answer.text) {
            Ok(profile) => return Ok((profile, answer.used)),
            Err(error) => {
                if !matches!(error.code, ErrorCode::BadJson | ErrorCode::Truncated) {
                    return Err(error);
                }
                // An unusable answer: try once more with the stricter
                // reminder.
                last = Some(error);
            }
        }
    }
    Err(last.unwrap_or_else(|| {
        ResumeError::new(
            ErrorCode::AiFailed,
            "The AI answered in an unexpected format. Please try again.",
            true,
        )
    }))
}

fn note(opts: &mut AnalyzeOptions<'_>, text: &str) {
    if let Some(on_note) = opts.on_note.as_mut() {
        on_note(text);
    }
}

fn non_space_len(text: &str) -> usize {
    text.chars()
        .filter(|c| !crate::text::is_space(*c))
        .map(char::len_utf16)
        .sum()
}

/// Reads an extracted resume into a profile.
pub fn analyze_resume(
    extracted: &Extracted,
    opts: &mut AnalyzeOptions<'_>,
) -> Result<AnalyzeResult, ResumeError> {
    let needs_vision = matches!(extracted, Extracted::Images { .. });
    let plan = plan_provider(opts.settings, needs_vision)?;
    let keys: ApiKeys = opts.settings.usable_keys().into_iter().collect();
    let timeout = opts.timeout;
    if let Some(on_provider) = opts.on_provider.as_mut() {
        on_provider(&plan);
    }
    let mut ctx = Ctx {
        opts,
        keys,
        plan,
        timeout,
    };

    let (profile, provider) = match extracted {
        Extracted::Text { text, .. } => structure(&mut ctx, &|retry| Call {
            prompt: prompt::build_text_resume_prompt(text, retry),
            image: None,
        })?,
        Extracted::Images { pages, .. } if pages.len() == 1 => {
            structure(&mut ctx, &|retry| Call {
                prompt: prompt::build_image_resume_prompt(retry),
                image: pages.first().cloned(),
            })?
        }
        Extracted::Images { pages, .. } => {
            // A model call carries ONE image, and stitching pages into one
            // tall image would shrink the text below what vision models
            // (which downscale to about 1.5-2k px) can read. So: transcribe
            // each page on its own, one after the other, which is gentler on
            // free-tier rate limits, then structure the combined text in a
            // final call.
            let total = pages.len();
            let mut parts: Vec<String> = Vec::new();
            for (index, page) in pages.iter().enumerate() {
                note(ctx.opts, &format!("Reading page {} of {total}", index + 1));
                let answer = call_model(
                    &mut ctx,
                    &Call {
                        prompt: prompt::build_transcribe_prompt(index + 1, total),
                        image: Some(page.clone()),
                    },
                )?;
                let text = trim(&answer.text).to_string();
                if non_space_len(&text) >= MIN_PAGE_CHARS {
                    parts.push(format!("--- Page {} ---\n{text}", index + 1));
                }
            }
            if parts.is_empty() {
                return Err(ResumeError::new(
                    ErrorCode::NoText,
                    "We couldn't read any text in that scan. Try a clearer, higher-resolution copy.",
                    false,
                ));
            }
            note(ctx.opts, "Putting it together");
            let joined = utf16_slice(&parts.join("\n\n"), 0, MAX_SCAN_CHARS);
            structure(&mut ctx, &|retry| Call {
                prompt: prompt::build_text_resume_prompt(&joined, retry),
                image: None,
            })?
        }
    };
    Ok(AnalyzeResult { profile, provider })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Value;
    use crate::provider::{HttpRequest, Response, TransportError};
    use crate::resume::SourceKind;
    use std::collections::{BTreeMap, VecDeque};
    use std::sync::Mutex;

    const NOW: f64 = 1_796_293_800_000.0;
    const PROFILE: &str = r#"{"fullName":"Ada Lovelace","email":"ada@example.com","phone":"+44 20 7946 0000","location":"London, UK","summary":"Backend engineer.","skills":"Rust, Go","experience":"Engineer at Acme","projects":"LedgerLite","education":"BSc Mathematics","certifications":"AWS","linkedin":"linkedin.com/in/adalovelace","github":"github.com/adalovelace"}"#;

    /// What the next request is answered with.
    enum Reply {
        /// This text, as the provider streams it.
        Text(String),
        /// This HTTP status and body.
        Status(u16, String),
        /// Nothing answers.
        Refuse(String),
        /// The answer never comes.
        Hang,
    }

    struct FakeResponse {
        status: u16,
        body: Vec<u8>,
        cancel: Cancel,
        hang: bool,
    }

    impl Response for FakeResponse {
        fn status(&self) -> u16 {
            self.status
        }

        fn status_text(&self) -> &str {
            ""
        }

        fn read(&mut self, on_chunk: &mut dyn FnMut(&[u8]) -> bool) -> Result<(), TransportError> {
            if self.hang {
                while !self.cancel.is_cancelled() {
                    thread::sleep(Duration::from_millis(5));
                }
                return Err(TransportError::Aborted(
                    "The operation was aborted".to_string(),
                ));
            }
            if self.cancel.is_cancelled() {
                return Err(TransportError::Aborted(
                    "The operation was aborted".to_string(),
                ));
            }
            on_chunk(&self.body);
            Ok(())
        }
    }

    /// The network, replaced by a queue of replies.
    struct Fake {
        replies: Mutex<VecDeque<Reply>>,
        sent: Mutex<Vec<(String, String)>>,
    }

    impl Fake {
        fn new(replies: Vec<Reply>) -> Fake {
            Fake {
                replies: Mutex::new(replies.into()),
                sent: Mutex::new(Vec::new()),
            }
        }

        fn sent(&self) -> Vec<(String, String)> {
            self.sent.lock().unwrap().clone()
        }
    }

    impl Http for Fake {
        fn send(&self, request: &HttpRequest) -> Result<Box<dyn Response>, TransportError> {
            self.sent.lock().unwrap().push((
                request.url.clone(),
                String::from_utf8_lossy(&request.body).to_string(),
            ));
            match self.replies.lock().unwrap().pop_front() {
                Some(Reply::Text(text)) => Ok(Box::new(FakeResponse {
                    status: 200,
                    body: openai_chunk(&text).into_bytes(),
                    cancel: request.cancel.clone(),
                    hang: false,
                })),
                Some(Reply::Status(status, body)) => Ok(Box::new(FakeResponse {
                    status,
                    body: body.into_bytes(),
                    cancel: request.cancel.clone(),
                    hang: false,
                })),
                Some(Reply::Refuse(message)) => Err(TransportError::Failed(message)),
                Some(Reply::Hang) => Ok(Box::new(FakeResponse {
                    status: 200,
                    body: Vec::new(),
                    cancel: request.cancel.clone(),
                    hang: true,
                })),
                None => panic!("no reply is left"),
            }
        }
    }

    /// One piece of an answer, as an OpenAI-compatible provider sends it.
    fn openai_chunk(text: &str) -> String {
        format!(
            "data: {{\"choices\":[{{\"delta\":{{\"content\":{}}}}}]}}\n\ndata: [DONE]\n\n",
            Value::from(text).to_json()
        )
    }

    fn with_keys(provider: &str, keys: &[&str]) -> Settings {
        Settings {
            active_provider: provider.to_string(),
            active_model: Provider::from_name(provider)
                .map_or(String::new(), |it| it.default_model().to_string()),
            api_keys: keys
                .iter()
                .map(|name| (name.to_string(), format!("{name}-key")))
                .collect::<BTreeMap<_, _>>(),
            ..Settings::default()
        }
    }

    fn text_resume() -> Extracted {
        Extracted::Text {
            text: "Ada Lovelace\nBackend engineer in London.".to_string(),
            source: SourceKind::Pdf,
            truncated: false,
        }
    }

    fn scan(pages: usize) -> Extracted {
        Extracted::Images {
            pages: (0..pages)
                .map(|page| format!("data:image/jpeg;base64,page{page}"))
                .collect(),
            source: SourceKind::Pdf,
            total_pages: pages,
        }
    }

    #[test]
    fn the_provider_is_planned() {
        let none = with_keys("groq", &[]);
        let error = plan_provider(&none, false).unwrap_err();
        assert_eq!(error.code, ErrorCode::NoKey);
        assert_eq!(
            error.message,
            "Resume analysis needs an AI API key. Add one first."
        );

        let groq = with_keys("groq", &["groq"]);
        assert_eq!(
            plan_provider(&groq, false).unwrap(),
            ProviderInfo {
                provider: Provider::Groq,
                label: "Groq".to_string(),
                model: "openai/gpt-oss-120b".to_string(),
                reason: None,
            }
        );
        // Groq cannot see an image.
        let error = plan_provider(&groq, true).unwrap_err();
        assert_eq!(error.code, ErrorCode::NoVisionKey);
        assert!(error
            .message
            .starts_with("Scanned and image resumes need a provider that can read images"));

        // A key that is switched off is not a key.
        let mut off = with_keys("groq", &["groq", "gemini"]);
        off.disabled_providers = vec!["groq".to_string()];
        let plan = plan_provider(&off, false).unwrap();
        assert_eq!(plan.provider, Provider::Gemini);
        assert_eq!(plan.model, Provider::Gemini.default_model());
        assert_eq!(plan.reason, None);

        // With no active provider to use, the order decides.
        let mut openrouter = with_keys("openrouter", &["groq", "openrouter"]);
        openrouter.active_model = String::new();
        assert_eq!(
            plan_provider(&openrouter, true).unwrap().provider,
            Provider::OpenRouter
        );

        // A blank key is not a key either.
        let mut blank = with_keys("groq", &["groq", "gemini"]);
        blank.api_keys.insert("groq".to_string(), "  ".to_string());
        assert_eq!(
            plan_provider(&blank, false).unwrap().provider,
            Provider::Gemini
        );
    }

    #[test]
    fn a_text_resume_is_asked_for_and_read() {
        let settings = with_keys("groq", &["groq"]);
        let http = Fake::new(vec![Reply::Text(format!("```json\n{PROFILE}\n```"))]);
        let mut health = Health::new();
        let mut seen: Vec<ProviderInfo> = Vec::new();
        let mut on_provider = |info: &ProviderInfo| seen.push(info.clone());
        let mut opts = AnalyzeOptions::new(&settings, &http, &mut health, Cancel::new(), NOW);
        opts.on_provider = Some(&mut on_provider);
        let result = analyze_resume(&text_resume(), &mut opts).unwrap();

        assert_eq!(result.profile.full_name, "Ada Lovelace");
        assert_eq!(result.profile.email, "ada@example.com");
        assert_eq!(result.profile.github, "github.com/adalovelace");
        assert_eq!(result.provider.provider, Provider::Groq);
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].provider, Provider::Groq);

        let sent = http.sent();
        assert_eq!(sent.len(), 1);
        assert!(sent[0].0.starts_with("https://api.groq.com/"));
        assert!(sent[0].1.contains("You are a precise resume parser."));
        assert!(sent[0]
            .1
            .contains("Ada Lovelace\\nBackend engineer in London."));
        assert!(sent[0].1.contains("\"max_tokens\":4096"));
        assert!(!sent[0].1.contains("IMPORTANT"));
    }

    #[test]
    fn an_unusable_answer_is_asked_for_again() {
        let settings = with_keys("groq", &["groq"]);
        let http = Fake::new(vec![
            Reply::Text("I'm sorry, I can't do that.".to_string()),
            Reply::Text(PROFILE.to_string()),
        ]);
        let mut health = Health::new();
        let mut opts = AnalyzeOptions::new(&settings, &http, &mut health, Cancel::new(), NOW);
        let result = analyze_resume(&text_resume(), &mut opts).unwrap();
        assert_eq!(result.profile.full_name, "Ada Lovelace");
        let sent = http.sent();
        assert_eq!(sent.len(), 2);
        assert!(sent[1]
            .1
            .contains("IMPORTANT: your previous reply could not be parsed."));

        // A cut-off answer is asked for again as well; the second failure
        // is what the user is told about.
        let http = Fake::new(vec![
            Reply::Text(r#"{"fullName":"Ada"#.to_string()),
            Reply::Text(r#"{"fullName":"Ada"#.to_string()),
        ]);
        let mut health = Health::new();
        let mut opts = AnalyzeOptions::new(&settings, &http, &mut health, Cancel::new(), NOW);
        let error = analyze_resume(&text_resume(), &mut opts).unwrap_err();
        assert_eq!(error.code, ErrorCode::Truncated);
        assert!(error.retryable);
        assert_eq!(http.sent().len(), 2);

        // An answer with nothing in it is not worth a second call.
        let http = Fake::new(vec![Reply::Text("{}".to_string())]);
        let mut health = Health::new();
        let mut opts = AnalyzeOptions::new(&settings, &http, &mut health, Cancel::new(), NOW);
        let error = analyze_resume(&text_resume(), &mut opts).unwrap_err();
        assert_eq!(error.code, ErrorCode::NoDetails);
        assert!(!error.retryable);
        assert_eq!(http.sent().len(), 1);
    }

    #[test]
    fn one_page_is_sent_as_an_image() {
        let settings = with_keys("openrouter", &["openrouter"]);
        let http = Fake::new(vec![Reply::Text(PROFILE.to_string())]);
        let mut health = Health::new();
        let mut opts = AnalyzeOptions::new(&settings, &http, &mut health, Cancel::new(), NOW);
        let result = analyze_resume(&scan(1), &mut opts).unwrap();
        assert_eq!(result.profile.full_name, "Ada Lovelace");
        let sent = http.sent();
        assert_eq!(sent.len(), 1);
        assert!(sent[0].1.contains("The resume is the attached image"));
        assert!(sent[0].1.contains("data:image/jpeg;base64,page0"));
        assert!(sent[0].1.contains("image/jpeg"));

        // Groq cannot see it, and says so before anything is sent.
        let groq = with_keys("groq", &["groq"]);
        let http = Fake::new(vec![]);
        let mut health = Health::new();
        let mut opts = AnalyzeOptions::new(&groq, &http, &mut health, Cancel::new(), NOW);
        assert_eq!(
            analyze_resume(&scan(1), &mut opts).unwrap_err().code,
            ErrorCode::NoVisionKey
        );
        assert!(http.sent().is_empty());
    }

    #[test]
    fn a_scan_is_transcribed_page_by_page() {
        let settings = with_keys("openrouter", &["openrouter"]);
        let http = Fake::new(vec![
            Reply::Text("Ada Lovelace\nEngineer at Acme".to_string()),
            // Too little to be a page.
            Reply::Text("  ".to_string()),
            Reply::Text(PROFILE.to_string()),
        ]);
        let mut health = Health::new();
        let mut notes: Vec<String> = Vec::new();
        let mut on_note = |text: &str| notes.push(text.to_string());
        let mut opts = AnalyzeOptions::new(&settings, &http, &mut health, Cancel::new(), NOW);
        opts.on_note = Some(&mut on_note);
        let result = analyze_resume(&scan(2), &mut opts).unwrap();
        assert_eq!(result.profile.full_name, "Ada Lovelace");
        assert_eq!(
            notes,
            [
                "Reading page 1 of 2",
                "Reading page 2 of 2",
                "Putting it together"
            ]
        );
        let sent = http.sent();
        assert_eq!(sent.len(), 3);
        assert!(sent[0].1.contains("This image is page 1 of 2 of a resume."));
        assert!(sent[0].1.contains("data:image/jpeg;base64,page0"));
        assert!(sent[1].1.contains("data:image/jpeg;base64,page1"));
        // The page that held nothing is left out of what is put together.
        assert!(sent[2]
            .1
            .contains("--- Page 1 ---\\nAda Lovelace\\nEngineer at Acme"));
        assert!(!sent[2].1.contains("--- Page 2 ---"));

        // Nothing readable in any page.
        let http = Fake::new(vec![
            Reply::Text("illegible".to_string()),
            Reply::Text("illegible".to_string()),
        ]);
        let mut health = Health::new();
        let mut opts = AnalyzeOptions::new(&settings, &http, &mut health, Cancel::new(), NOW);
        let error = analyze_resume(&scan(2), &mut opts).unwrap_err();
        assert_eq!(error.code, ErrorCode::NoText);
        assert_eq!(
            error.message,
            "We couldn't read any text in that scan. Try a clearer, higher-resolution copy."
        );
    }

    #[test]
    fn another_provider_answers_when_the_first_cannot() {
        let settings = with_keys("groq", &["groq", "openrouter"]);
        let http = Fake::new(vec![
            Reply::Status(
                429,
                r#"{"error":{"message":"rate limit reached"}}"#.to_string(),
            ),
            Reply::Text(PROFILE.to_string()),
        ]);
        let mut health = Health::new();
        let mut seen: Vec<ProviderInfo> = Vec::new();
        let mut on_provider = |info: &ProviderInfo| seen.push(info.clone());
        let mut opts = AnalyzeOptions::new(&settings, &http, &mut health, Cancel::new(), NOW);
        opts.on_provider = Some(&mut on_provider);
        let result = analyze_resume(&text_resume(), &mut opts).unwrap();
        assert_eq!(result.provider.provider, Provider::OpenRouter);
        assert_eq!(result.provider.reason, Some(ProviderReason::Quota));
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[1].provider, Provider::OpenRouter);
        let sent = http.sent();
        assert_eq!(sent.len(), 2);
        assert!(sent[0].0.starts_with("https://api.groq.com/"));
        assert!(sent[1].0.starts_with("https://openrouter.ai/"));
    }

    #[test]
    fn a_call_that_takes_too_long_is_a_timeout() {
        let settings = with_keys("groq", &["groq"]);
        let http = Fake::new(vec![Reply::Hang]);
        let mut health = Health::new();
        let mut opts = AnalyzeOptions::new(&settings, &http, &mut health, Cancel::new(), NOW);
        opts.timeout = Duration::from_millis(1200);
        let started = std::time::Instant::now();
        let error = analyze_resume(&text_resume(), &mut opts).unwrap_err();
        assert_eq!(error.code, ErrorCode::Timeout);
        assert!(error.retryable);
        assert_eq!(
            error.message,
            "The AI took longer than 1 seconds to answer. Try again, or pick a faster model in Settings."
        );
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn the_user_can_cancel() {
        let settings = with_keys("groq", &["groq"]);
        let http = Fake::new(vec![Reply::Text(PROFILE.to_string())]);
        let mut health = Health::new();
        let cancel = Cancel::cancelled();
        let mut opts = AnalyzeOptions::new(&settings, &http, &mut health, cancel, NOW);
        let error = analyze_resume(&text_resume(), &mut opts).unwrap_err();
        assert_eq!(error.code, ErrorCode::Cancelled);
        assert_eq!(error.message, "Cancelled.");
        assert!(http.sent().is_empty());

        // A cancel while a call is running ends it.
        let http = Fake::new(vec![Reply::Hang]);
        let mut health = Health::new();
        let cancel = Cancel::new();
        let flag = cancel.clone();
        let canceller = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            flag.cancel();
        });
        let mut opts = AnalyzeOptions::new(&settings, &http, &mut health, cancel, NOW);
        let error = analyze_resume(&text_resume(), &mut opts).unwrap_err();
        canceller.join().unwrap();
        assert_eq!(error.code, ErrorCode::Cancelled);
    }

    #[test]
    fn an_answer_that_never_ends_is_stopped() {
        let settings = with_keys("groq", &["groq"]);
        let long = "x".repeat(MAX_ANSWER_CHARS + 10);
        let http = Fake::new(vec![Reply::Text(long.clone()), Reply::Text(long)]);
        let mut health = Health::new();
        let mut opts = AnalyzeOptions::new(&settings, &http, &mut health, Cancel::new(), NOW);
        let error = analyze_resume(&text_resume(), &mut opts).unwrap_err();
        assert_eq!(error.code, ErrorCode::BadJson);
        assert_eq!(http.sent().len(), 2);
    }

    #[test]
    fn failures_are_told_apart() {
        let map = |reply: Reply| {
            let settings = with_keys("groq", &["groq"]);
            let http = Fake::new(vec![reply]);
            let mut health = Health::new();
            let mut opts = AnalyzeOptions::new(&settings, &http, &mut health, Cancel::new(), NOW);
            analyze_resume(&text_resume(), &mut opts).unwrap_err()
        };
        let rate = map(Reply::Status(
            429,
            r#"{"error":{"message":"Rate limit reached"}}"#.to_string(),
        ));
        assert_eq!(rate.code, ErrorCode::RateLimit);
        assert!(rate.retryable);
        assert!(rate
            .message
            .starts_with("Groq is rate-limited or out of quota right now"));

        let offline = map(Reply::Refuse("Failed to fetch".to_string()));
        assert_eq!(offline.code, ErrorCode::Offline);
        assert_eq!(
            offline.message,
            "Couldn't reach Groq. Check your internet connection and try again."
        );

        let auth = map(Reply::Status(
            401,
            r#"{"error":{"message":"Invalid API key"}}"#.to_string(),
        ));
        assert_eq!(auth.code, ErrorCode::Auth);
        assert!(!auth.retryable);
        assert!(auth.message.starts_with("Groq rejected your API key."));

        let model = map(Reply::Status(
            404,
            r#"{"error":{"message":"The model does not exist"}}"#.to_string(),
        ));
        assert_eq!(model.code, ErrorCode::Model);
        assert!(model
            .message
            .starts_with("Groq says the selected model isn't available"));

        // Anything else is a failure with the provider's own words, made
        // short and safe to show.
        let other = map(Reply::Status(
            500,
            format!(
                r#"{{"error":{{"message":"boom sk-abcdefghijklmnopqrstuvwxyz012345 {}"}}}}"#,
                "y".repeat(300)
            ),
        ));
        assert_eq!(other.code, ErrorCode::AiFailed);
        assert!(other.retryable);
        assert!(other
            .message
            .starts_with("Groq couldn't analyze the resume: Groq API error: boom …"));
        assert!(other.message.ends_with("… Please try again."));
        assert!(!other
            .message
            .contains("sk-abcdefghijklmnopqrstuvwxyz012345"));
        assert!(utf16_len(&other.message) < 220);
    }
}

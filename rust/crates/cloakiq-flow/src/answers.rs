//! Asking a provider for an answer, and showing what comes back.
//!
//! The flow is the one in `src/pages/Home.tsx`: one request writes into one
//! page, a newer request takes over from the one before it, live and screen
//! answers may be hedged and chat and follow-ups never are, and an answer
//! the user did not ask for takes the view only when the user is not
//! reading something else.

use std::cell::Cell;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use cloakiq_core::ai::{
    self, ApiKeys, Attempt, FallbackEvent, FallbackReason, Health, ModelSpeed, ModelSpeedAt,
};
use cloakiq_core::catalog::Provider;
use cloakiq_core::chain::{self, ChainError, ChainRequest};
use cloakiq_core::hedge::{self, HedgeCallbacks, Winner};
use cloakiq_core::prompts;
use cloakiq_core::provider::{AnswerRequest, Cancel, Http, Message, ReasoningEffort, Role};
use cloakiq_core::store::{LatencyRecord, QAPair};

use crate::app::{lock, spawn, App};
use crate::state::{new_id, now_f64, now_ms, ChatMessage, Kind, Page, Tab};

/// How long the provider switch of an answer stays on screen.
const NOTICE_MS: u64 = 6_000;

/// What an answer is asked for.
pub struct Request {
    /// The page the answer is written into. A question that was shown while
    /// it was still being formed keeps its page.
    pub id: String,
    pub kind: Kind,
    /// What the user sees as the question. Empty for a screenshot.
    pub question: String,
    /// What the model is asked.
    pub prompt: String,
    pub screenshot: Option<String>,
    pub max_tokens: u32,
    /// When the question was noticed, so the wait can be told apart from
    /// the time the model took.
    pub detected_at: u64,
    /// The user asked for this answer (Send, screenshot, follow-up) rather
    /// than it being picked up automatically from the transcript.
    pub explicit: bool,
}

/// A request as the thread that sends it holds it.
pub(crate) struct Prepared {
    primary: Provider,
    answer: AnswerRequest,
    keys: ApiKeys,
    enabled: bool,
    speed: Option<ModelSpeed>,
    speed_at: Option<ModelSpeedAt>,
    health: Health,
    hedge: bool,
}

/// What an answer tells its caller while it runs.
struct Hooks<'a> {
    attempt: &'a mut dyn FnMut(&Attempt),
    fallback: &'a mut dyn FnMut(&FallbackEvent),
    hedge: &'a mut dyn FnMut(&Attempt),
    winner: &'a mut dyn FnMut(&Winner),
    text: &'a mut dyn FnMut(&str) -> bool,
}

/// Sends the request, hedged when it may be, and hands every piece of the
/// answer to `hooks.text` as it arrives. Returning `false` from it stops
/// the answer.
fn stream(
    prepared: &mut Prepared,
    http: &Arc<dyn Http + Send + Sync>,
    cancel: Cancel,
    hooks: &mut Hooks<'_>,
) -> Result<(), ChainError> {
    let chain = ChainRequest {
        primary: prepared.primary,
        answer: &prepared.answer,
        keys: &prepared.keys,
        enabled: prepared.enabled,
        speed: prepared.speed.as_ref(),
        speed_at: prepared.speed_at.as_ref(),
        now: now_f64(),
        cancel,
    };
    if prepared.hedge {
        hedge::stream_with_hedge(
            Arc::clone(http),
            &chain,
            &mut prepared.health,
            Duration::from_millis(ai::HEDGE_AFTER_MS),
            &mut HedgeCallbacks {
                on_attempt: &mut *hooks.attempt,
                on_fallback: &mut *hooks.fallback,
                on_hedge: &mut *hooks.hedge,
                on_winner: &mut *hooks.winner,
                on_text: &mut *hooks.text,
            },
        )
    } else {
        chain::stream_with_fallback(
            http.as_ref(),
            &chain,
            &mut prepared.health,
            &mut *hooks.attempt,
            &mut *hooks.fallback,
            &mut *hooks.text,
        )
    }
}

/// Why an answer failed, as the user is told.
fn message(error: &ChainError) -> String {
    match error {
        ChainError::AllFailed(message) => message.clone(),
        ChainError::Stopped(error) => error.message.clone(),
    }
}

/// How long each step of one answer took.
#[allow(clippy::too_many_arguments)]
fn record(
    id: &str,
    kind: Kind,
    detected_at: u64,
    request_at: f64,
    first_token_at: Option<f64>,
    done_at: Option<f64>,
    who: &Attempt,
    hedged: bool,
    reason: &str,
) -> LatencyRecord {
    LatencyRecord {
        id: id.to_string(),
        kind: kind.name().to_string(),
        detected_at: detected_at as f64,
        request_at,
        first_token_at,
        done_at,
        provider: who.provider.name().to_string(),
        model: who.model.clone(),
        fallback: who.attempt > 0,
        reason: reason.to_string(),
        hedged,
        first_token_ms: first_token_at.map(|at| (at - request_at).max(0.0)),
        total_ms: done_at.map(|at| (at - request_at).max(0.0)),
        detect_to_request_ms: (request_at - detected_at as f64).max(0.0),
    }
}

impl App {
    /// Everything one request needs, read from the settings at this moment.
    /// The error is what the user is shown when no provider can answer.
    pub(crate) fn prepare(
        &self,
        prompt: String,
        messages: Vec<Message>,
        screenshot: Option<String>,
        max_tokens: u32,
        effort: ReasoningEffort,
        hedge: bool,
    ) -> Result<Prepared, String> {
        let (primary, answer, keys, enabled, speed, speed_at, hedged) = {
            let st = self.lock();
            let settings = &st.settings;
            let Some(key) = settings.active_key().map(str::to_string) else {
                return Err(if settings.is_disabled(&settings.active_provider) {
                    format!(
                        "{} is deactivated. Open Settings → API Keys and activate a provider.",
                        settings.active_provider
                    )
                } else {
                    format!(
                        "No API key for {}. Open Settings to add one.",
                        settings.active_provider
                    )
                });
            };
            let primary = Provider::from_name(&settings.active_provider).unwrap_or(Provider::Groq);
            let mime_type = screenshot.as_ref().map(|image| {
                if image.contains("image/jpeg") {
                    "image/jpeg"
                } else {
                    "image/png"
                }
                .to_string()
            });
            let answer = AnswerRequest {
                prompt,
                messages,
                model: settings.active_model.clone(),
                api_key: Some(key),
                max_tokens: Some(max_tokens),
                base64_image: screenshot,
                mime_type,
                reasoning_effort: Some(effort),
            };
            let keys: ApiKeys = settings.usable_keys().into_iter().collect();
            (
                primary,
                answer,
                keys,
                settings.auto_switch_provider,
                (!settings.model_speed.is_empty()).then(|| settings.model_speed.clone()),
                (!settings.model_speed_at.is_empty()).then(|| settings.model_speed_at.clone()),
                hedge && settings.hedge_answers,
            )
        };
        Ok(Prepared {
            primary,
            answer,
            keys,
            enabled,
            speed,
            speed_at,
            health: lock(&self.inner.health).clone(),
            hedge: hedged,
        })
    }

    /// Asks for a whole answer and waits for it. For the requests nothing
    /// is shown while they are written.
    pub(crate) fn complete(
        &self,
        prompt: String,
        messages: Vec<Message>,
        max_tokens: u32,
        effort: ReasoningEffort,
    ) -> Result<String, String> {
        let mut prepared = self.prepare(prompt, messages, None, max_tokens, effort, false)?;
        let http = self.inner.platform.http();
        let mut text = String::new();
        let result = {
            let mut hooks = Hooks {
                attempt: &mut |_| {},
                fallback: &mut |_| {},
                hedge: &mut |_| {},
                winner: &mut |_| {},
                text: &mut |piece: &str| {
                    text.push_str(piece);
                    true
                },
            };
            stream(&mut prepared, &http, Cancel::new(), &mut hooks)
        };
        *lock(&self.inner.health) = prepared.health;
        result.map(|()| text).map_err(|error| message(&error))
    }

    /// Shows the provider switch of the answer being written.
    fn notice(&self, event: &FallbackEvent) {
        let text = if event.reason == FallbackReason::Vision {
            format!(
                "👁️ {} can't see screenshots — this answer used {} instead.",
                event.from.name(),
                event.to.name()
            )
        } else {
            format!(
                "⚠️ {} — this answer used {} instead.",
                ai::describe_failure(event),
                event.to.name()
            )
        };
        let mut st = self.lock();
        st.notice = Some(text);
        st.notice_until = now_ms() + NOTICE_MS;
    }

    /// Adds the page for an answer and starts writing it.
    pub(crate) fn answer(&self, request: Request) {
        let effort = match request.kind {
            // Screen Analysis keeps medium effort because depth matters
            // there; live answers and follow-ups skip the model's hidden
            // reasoning.
            Kind::Screen | Kind::Chat => ReasoningEffort::Medium,
            Kind::Live | Kind::FollowUp => ReasoningEffort::Low,
        };
        let messages = {
            let st = self.lock();
            let recent = st.call.messages.iter().rev().take(4).cloned();
            recent.collect::<Vec<_>>().into_iter().rev().collect()
        };
        let prepared = match self.prepare(
            request.prompt.clone(),
            messages,
            request.screenshot.clone(),
            request.max_tokens,
            effort,
            request.kind.hedged(),
        ) {
            Ok(prepared) => prepared,
            Err(message) => {
                // A page that never got an answer is not worth keeping, and
                // a question that was still being formed is not either.
                {
                    let mut st = self.lock();
                    st.error = Some(message);
                    if st.pending.as_deref() == Some(request.id.as_str()) {
                        st.pending = None;
                    }
                }
                self.drop_empty(&request.id);
                return;
            }
        };

        // Only one answer is generated at a time: a newer request takes
        // over from the previous one, which keeps whatever it had already
        // streamed.
        let generation = self.inner.generation.fetch_add(1, Ordering::Relaxed) + 1;
        let cancel = Cancel::new();
        {
            let mut current = lock(&self.inner.current);
            if let Some((_, previous)) = current.take() {
                previous.cancel();
            }
            *current = Some((generation, cancel.clone()));
        }
        {
            let mut st = self.lock();
            st.error = None;
            st.streaming = true;
            let page = Page {
                id: request.id.clone(),
                kind: request.kind,
                question: request.question.clone(),
                answer: String::new(),
                streaming: true,
                pending: false,
                latency: None,
                detected_at: request.detected_at,
            };
            // A question that was already shown as "forming" keeps its
            // page; the answer fills in on the page the user is looking at.
            match st.pages.iter().position(|page| page.id == request.id) {
                Some(index) => {
                    st.pages[index] = page;
                    if request.explicit {
                        st.page_index = index;
                    }
                }
                None => {
                    st.pages.push(page);
                    if request.explicit {
                        st.page_index = st.pages.len() - 1;
                    }
                }
            }
            if st.pending.as_deref() == Some(request.id.as_str()) {
                st.pending = None;
            }
        }

        let app = self.clone();
        spawn("cloakiq-answer", move || {
            run(app, request, prepared, cancel, generation)
        });
    }

    /// Answers something the interviewer said. 600 tokens is far more than
    /// a spoken answer needs and stops a runaway response from streaming
    /// forever.
    pub fn ask_live(
        &self,
        question: String,
        explicit: bool,
        detected_at: u64,
        reuse: Option<String>,
    ) {
        let prompt = prompts::build_live_prompt(&question, Some(&self.lock().interview));
        self.answer(Request {
            id: reuse.unwrap_or_else(new_id),
            kind: Kind::Live,
            question,
            prompt,
            screenshot: None,
            max_tokens: 600,
            detected_at,
            explicit,
        });
    }

    /// Answers what is on the screen. A screenshot takes over from whatever
    /// was being generated, and listening stops so the two never collide.
    pub fn ask_screen(&self, screenshot: String) {
        self.stop_answer();
        self.stop_live();
        let prompt = prompts::build_screen_prompt(Some(&self.lock().interview));
        self.answer(Request {
            id: new_id(),
            kind: Kind::Screen,
            question: String::new(),
            prompt,
            screenshot: Some(screenshot),
            max_tokens: 1_400,
            detected_at: now_ms(),
            explicit: true,
        });
    }

    /// Answers what the user typed under an answer.
    pub fn ask_follow_up(&self, text: &str) {
        let question = text.trim().to_string();
        if question.is_empty() {
            return;
        }
        let prompt = prompts::build_follow_up_prompt(&question, Some(&self.lock().interview));
        self.answer(Request {
            id: new_id(),
            kind: Kind::FollowUp,
            question,
            prompt,
            screenshot: None,
            max_tokens: 700,
            detected_at: now_ms(),
            explicit: true,
        });
    }

    /// The Screen tab: capture the screen and answer what is on it.
    pub fn screen_analysis(&self) {
        self.set_tab(Tab::Answers);
        let app = self.clone();
        spawn("cloakiq-capture", move || app.capture_and_solve());
    }

    /// Takes a screenshot and answers it. Meant for a thread of its own:
    /// this waits for the screen.
    pub fn capture_and_solve(&self) {
        self.lock().shots.clear();
        match self.inner.platform.screenshot() {
            Ok(shot) => {
                self.lock().shots.push(shot);
                // The Electron app sends the screenshot and the request to
                // answer it a moment apart; what a capture is allowed to
                // show is the same here.
                thread::sleep(Duration::from_millis(100));
                self.solve();
            }
            Err(message) => {
                self.lock().error = Some(format!("Failed to capture screen. {message}"));
            }
        }
    }

    /// Answers whatever was captured or is being said.
    pub fn solve(&self) {
        let shot = self.lock().shots.pop();
        if let Some(shot) = shot {
            self.ask_screen(shot);
            return;
        }
        let said = {
            let st = self.lock();
            (st.live.active, st.live.text.trim().to_string())
        };
        if said.0 && !said.1.is_empty() {
            self.manual_send();
            return;
        }
        self.lock().error = Some(String::from(
            "Nothing to answer yet — press Ctrl+E to capture the screen, or start AI Answer to listen.",
        ));
    }

    /// Reads a file for the next chat message. The file is read on the
    /// device with the resume reader; what fails carries a message the
    /// chat can show as it is.
    pub fn attach_file(&self, bytes: Vec<u8>, file_name: String, mime: String) {
        {
            let st = self.lock();
            if st.attachments.len() >= cloakiq_core::attachments::ATTACHMENT_MAX_FILES {
                let mut st = st;
                st.attachment_error = Some(format!(
                    "Up to {} files can be attached to one message.",
                    cloakiq_core::attachments::ATTACHMENT_MAX_FILES
                ));
                return;
            }
        }
        match cloakiq_core::attachments::read_attachment(&bytes, &file_name, &mime) {
            Ok(mut attachment) => {
                attachment.id = new_id();
                let mut st = self.lock();
                st.attachments.push(attachment);
                st.attachment_error = None;
            }
            Err(error) => {
                self.lock().attachment_error = Some(error.message);
            }
        }
    }

    /// Takes a waiting file off the list, as the chip's ✕ does.
    pub fn remove_attachment(&self, id: &str) {
        let mut st = self.lock();
        st.attachments.retain(|attachment| attachment.id != id);
    }

    /// Sends a chat message and writes the reply under it. Any files
    /// waiting go with it: their text is folded into the prompt, an
    /// image is sent the way a screenshot is, and the list is emptied
    /// for the next message.
    pub fn chat_send(&self, text: &str) {
        let question = text.trim().to_string();
        let files = {
            let st = self.lock();
            if st.chat_streaming {
                return;
            }
            st.attachments.clone()
        };
        if question.is_empty() && files.is_empty() {
            return;
        }
        let (messages, prompt, image) = {
            let mut st = self.lock();
            st.call.features.insert(String::from("chat"));
            // The last four messages are enough context for a chat reply.
            let recent = st.chat.iter().rev().take(4).map(|message| Message {
                role: if message.from_user {
                    Role::User
                } else {
                    Role::Assistant
                },
                content: message.text.clone(),
            });
            let messages = recent.collect::<Vec<_>>().into_iter().rev().collect();
            st.chat.push(ChatMessage {
                from_user: true,
                text: question.clone(),
                files: files
                    .iter()
                    .map(|file| {
                        format!(
                            "{} · {}",
                            file.name,
                            cloakiq_core::attachments::format_bytes(file.size)
                        )
                    })
                    .collect(),
            });
            st.chat.push(ChatMessage {
                from_user: false,
                text: String::new(),
                files: Vec::new(),
            });
            st.chat_streaming = true;
            st.error = None;
            st.attachments.clear();
            st.attachment_error = None;
            let image =
                cloakiq_core::attachments::first_attachment_image(&files).map(str::to_string);
            let prompt = prompts::build_chat_prompt(
                &cloakiq_core::attachments::build_attachment_prompt(&question, &files),
                Some(&st.interview),
            );
            (messages, prompt, image)
        };
        let detected_at = now_ms();
        let app = self.clone();
        spawn("cloakiq-chat", move || {
            let mut prepared = match app.prepare(
                prompt,
                messages,
                image,
                2_048,
                ReasoningEffort::Medium,
                false,
            ) {
                Ok(prepared) => prepared,
                Err(message) => {
                    let mut st = app.lock();
                    st.chat_streaming = false;
                    if let Some(last) = st.chat.last_mut() {
                        last.text = message;
                    }
                    return;
                }
            };
            let http = app.inner.platform.http();
            let request_at = now_f64();
            let mut first_token_at: Option<f64> = None;
            let mut attempt = Attempt {
                provider: prepared.primary,
                model: prepared.answer.model.clone(),
                attempt: 0,
            };
            let mut reason = String::new();
            let mut full = String::new();
            let result = {
                let mut hooks = Hooks {
                    attempt: &mut |next: &Attempt| attempt = next.clone(),
                    fallback: &mut |event: &FallbackEvent| {
                        reason = event.reason.name().to_string();
                        app.notice(event);
                    },
                    hedge: &mut |_| {},
                    winner: &mut |_| {},
                    text: &mut |piece: &str| {
                        if first_token_at.is_none() {
                            first_token_at = Some(now_f64());
                        }
                        full.push_str(piece);
                        if let Some(last) = app.lock().chat.last_mut() {
                            last.text.push_str(piece);
                        }
                        true
                    },
                };
                stream(&mut prepared, &http, Cancel::new(), &mut hooks)
            };
            *lock(&app.inner.health) = prepared.health;
            let done_at = now_f64();
            let mut st = app.lock();
            st.chat_streaming = false;
            match result {
                Ok(()) => {
                    let why = if reason.is_empty() { "ok" } else { &reason };
                    let latency = record(
                        &new_id(),
                        Kind::Chat,
                        detected_at,
                        request_at,
                        first_token_at,
                        Some(done_at),
                        &attempt,
                        false,
                        why,
                    );
                    st.call.qa.push(QAPair {
                        id: None,
                        question,
                        answer: full,
                        feature: String::from("chat"),
                        timestamp: done_at,
                        latency: Some(latency),
                        vote: None,
                        marked: None,
                    });
                }
                Err(error) => {
                    if let Some(last) = st.chat.last_mut() {
                        last.text = format!("Error: {}", message(&error));
                    }
                }
            }
        });
    }
}

/// Writes one answer into its page. Runs on the answer's own thread.
fn run(app: App, request: Request, mut prepared: Prepared, cancel: Cancel, generation: u64) {
    let http = app.inner.platform.http();
    let request_at = now_f64();
    let mut first_token_at: Option<f64> = None;
    let mut attempt = Attempt {
        provider: prepared.primary,
        model: prepared.answer.model.clone(),
        attempt: 0,
    };
    let mut answered: Option<Attempt> = None;
    // Both the hedge starting and the winner say whether a second request
    // was made, so the flag is shared rather than borrowed twice.
    let hedged = Cell::new(false);
    let mut reason = String::new();
    let mut full = String::new();

    let result = {
        let mut hooks = Hooks {
            attempt: &mut |next: &Attempt| attempt = next.clone(),
            fallback: &mut |event: &FallbackEvent| {
                reason = event.reason.name().to_string();
                app.notice(event);
            },
            hedge: &mut |_| hedged.set(true),
            winner: &mut |winner: &Winner| {
                answered = Some(Attempt {
                    provider: winner.provider,
                    model: winner.model.clone(),
                    attempt: winner.attempt,
                });
                hedged.set(winner.hedged);
            },
            text: &mut |piece: &str| {
                if cancel.is_cancelled() {
                    return false;
                }
                if first_token_at.is_none() {
                    first_token_at = Some(now_f64());
                    app.first_token(&request);
                }
                full.push_str(piece);
                if let Some(page) = app.lock().page_mut(&request.id) {
                    page.answer.push_str(piece);
                }
                true
            },
        };
        stream(&mut prepared, &http, cancel.clone(), &mut hooks)
    };
    *lock(&app.inner.health) = prepared.health;

    let done_at = now_f64();
    let hedged = hedged.get();
    let cancelled = cancel.is_cancelled();
    let still_current = {
        let mut current = lock(&app.inner.current);
        let mine = current
            .as_ref()
            .is_some_and(|(number, _)| *number == generation);
        if mine {
            *current = None;
        }
        mine
    };

    let mut st = app.lock();
    if still_current {
        st.streaming = false;
    }
    match result {
        Ok(()) => {
            let why = if !reason.is_empty() {
                reason.as_str()
            } else if hedged {
                "hedge"
            } else {
                "ok"
            };
            let who = answered.as_ref().unwrap_or(&attempt);
            let latency = record(
                &request.id,
                request.kind,
                request.detected_at,
                request_at,
                first_token_at,
                Some(done_at),
                who,
                hedged,
                why,
            );
            if let Some(page) = st.page_mut(&request.id) {
                page.streaming = false;
                page.latency = Some(latency.clone());
            }
            if let Kind::Live | Kind::Screen = request.kind {
                st.call
                    .features
                    .insert(String::from(request.kind.feature()));
            }
            let question = if request.question.is_empty() {
                String::from("Screen Analysis")
            } else {
                request.question.clone()
            };
            st.call.qa.push(QAPair {
                id: Some(request.id.clone()),
                question: question.clone(),
                answer: full.clone(),
                feature: String::from(request.kind.feature()),
                timestamp: done_at,
                latency: Some(latency),
                vote: None,
                marked: None,
            });
            st.call.messages.push(Message {
                role: Role::User,
                content: question,
            });
            st.call.messages.push(Message {
                role: Role::Assistant,
                content: full,
            });
        }
        Err(error) => {
            if !cancelled {
                st.error = Some(message(&error));
            }
            drop(st);
            app.drop_empty(&request.id);
        }
    }
}

impl App {
    /// The first token of an automatic answer has arrived. It takes the
    /// view only when the user is on the newest page and has not touched
    /// anything for two seconds; otherwise it waits behind the others.
    fn first_token(&self, request: &Request) {
        if request.explicit {
            return;
        }
        let mut st = self.lock();
        let on_newest = st
            .pages
            .len()
            .saturating_sub(1)
            .saturating_sub(st.page_index)
            <= 1;
        if !st.may_auto_jump(on_newest) {
            return;
        }
        if let Some(index) = st.pages.iter().position(|page| page.id == request.id) {
            st.page_index = index;
        }
    }
}

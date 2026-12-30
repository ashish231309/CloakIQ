//! The hedge: a second, identical request when the first one is slow.
//!
//! Ported from `streamWithHedge` in `src/lib/ai/index.ts`. The normal
//! request goes out through [`chain::stream_with_fallback`]. If no first
//! token has arrived after the hedge delay (3 s by default), a second
//! request is started — to the next provider in the candidate order that
//! can take it (a screenshot is never hedged to a provider that cannot see
//! it), otherwise to the same provider — and whichever produces a token
//! first wins; the other is stopped at that moment. Text from the loser is
//! never shown, so an answer can never hold two interleaved texts.
//!
//! A failure is not hedged: once the first request has failed, the fallback
//! chain is already doing the retrying and a second request would only
//! double the load. Only the caller decides where hedging applies (live and
//! screen answers, never chat or follow-ups).

use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::ai::{
    self, ApiKeys, Attempt, FallbackEvent, FallbackReason, Health, ModelSpeed, ModelSpeedAt,
    OrderRequest,
};
use crate::catalog::Provider;
use crate::chain::{self, ChainError, ChainRequest};
use crate::provider::{self, AnswerRequest, Cancel, Http, ProviderError};

/// Which request produced a token first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Winner {
    pub provider: Provider,
    pub model: String,
    pub attempt: usize,
    /// Whether the second request had been started when this one won.
    pub hedged: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Racer {
    First,
    Second,
}

/// Something one of the two requests has to say.
enum Item {
    Attempt(Attempt),
    Fallback(FallbackEvent),
    Text(String),
    Done,
    Error(ChainError),
}

/// The request as a worker thread holds it.
struct Owned {
    primary: Provider,
    answer: AnswerRequest,
    keys: ApiKeys,
    enabled: bool,
    speed: Option<ModelSpeed>,
    speed_at: Option<ModelSpeedAt>,
    now: f64,
    cancel: Cancel,
}

impl Owned {
    fn new(request: &ChainRequest<'_>, lost: &Cancel) -> Owned {
        Owned {
            primary: request.primary,
            answer: request.answer.clone(),
            keys: request.keys.clone(),
            enabled: request.enabled,
            speed: request.speed.cloned(),
            speed_at: request.speed_at.cloned(),
            now: request.now,
            cancel: request.cancel.or(&[lost]),
        }
    }

    fn as_chain(&self) -> ChainRequest<'_> {
        ChainRequest {
            primary: self.primary,
            answer: &self.answer,
            keys: &self.keys,
            enabled: self.enabled,
            speed: self.speed.as_ref(),
            speed_at: self.speed_at.as_ref(),
            now: self.now,
            cancel: self.cancel.clone(),
        }
    }
}

fn spawn_failed(error: std::io::Error) -> ChainError {
    ChainError::Stopped(ProviderError::plain(&format!(
        "the request could not be started: {error}"
    )))
}

/// Starts the normal request: the chosen provider, then the fallback chain.
/// The thread gives back what it remembers about failed providers.
fn spawn_first(
    http: Arc<dyn Http + Send + Sync>,
    request: &ChainRequest<'_>,
    health: &Health,
    lost: &Cancel,
    tx: Sender<(Racer, Item)>,
) -> Result<JoinHandle<Health>, ChainError> {
    let owned = Owned::new(request, lost);
    let mut health = health.clone();
    thread::Builder::new()
        .name("cloakiq-answer".to_string())
        .spawn(move || {
            let chain = owned.as_chain();
            let result = chain::stream_with_fallback(
                http.as_ref(),
                &chain,
                &mut health,
                &mut |attempt| {
                    let _ = tx.send((Racer::First, Item::Attempt(attempt.clone())));
                },
                &mut |event| {
                    let _ = tx.send((Racer::First, Item::Fallback(event.clone())));
                },
                &mut |text| {
                    tx.send((Racer::First, Item::Text(text.to_string())))
                        .is_ok()
                },
            );
            let _ = tx.send((
                Racer::First,
                match result {
                    Ok(()) => Item::Done,
                    Err(error) => Item::Error(error),
                },
            ));
            health
        })
        .map_err(spawn_failed)
}

/// Starts the second request: one provider, no fallback.
fn spawn_second(
    http: Arc<dyn Http + Send + Sync>,
    request: &ChainRequest<'_>,
    name: Provider,
    model: &str,
    lost: &Cancel,
    tx: Sender<(Racer, Item)>,
) -> Result<JoinHandle<()>, ChainError> {
    let mut answer = request.answer.clone();
    answer.model = model.to_string();
    answer.api_key = request.keys.get(&name).cloned();
    let cancel = request.cancel.or(&[lost]);
    thread::Builder::new()
        .name("cloakiq-hedge".to_string())
        .spawn(move || {
            let result =
                provider::stream_answer(name, http.as_ref(), &answer, &cancel, &mut |text| {
                    tx.send((Racer::Second, Item::Text(text.to_string())))
                        .is_ok()
                });
            let _ = tx.send((
                Racer::Second,
                match result {
                    Ok(()) => Item::Done,
                    Err(error) => Item::Error(ChainError::Stopped(error)),
                },
            ));
        })
        .map_err(spawn_failed)
}

/// What a hedged answer tells its caller while it runs. Every callback is
/// called on the thread that asked for the answer, in order.
pub struct HedgeCallbacks<'a> {
    /// A request was handed to a provider, before it was sent.
    pub on_attempt: &'a mut dyn FnMut(&Attempt),
    /// The first request moved to another provider.
    pub on_fallback: &'a mut dyn FnMut(&FallbackEvent),
    /// The second request was started.
    pub on_hedge: &'a mut dyn FnMut(&Attempt),
    /// One of the two requests produced the first token; the other was
    /// stopped.
    pub on_winner: &'a mut dyn FnMut(&Winner),
    /// A piece of the answer arrived. Returning `false` stops both
    /// requests.
    pub on_text: &'a mut dyn FnMut(&str) -> bool,
}

/// Asks for an answer with a hedge, handing every piece of it to
/// [`HedgeCallbacks::on_text`] as it arrives. Returning `false` from it
/// stops both requests.
pub fn stream_with_hedge(
    http: Arc<dyn Http + Send + Sync>,
    request: &ChainRequest<'_>,
    health: &mut Health,
    hedge_after: Duration,
    callbacks: &mut HedgeCallbacks<'_>,
) -> Result<(), ChainError> {
    let HedgeCallbacks {
        on_attempt,
        on_fallback,
        on_hedge,
        on_winner,
        on_text,
    } = callbacks;
    let has_image = request.answer.has_image();
    let order = ai::candidate_order(
        &OrderRequest {
            primary: request.primary,
            model: &request.answer.model,
            has_image,
            keys: request.keys,
            enabled: request.enabled,
            speed: request.speed,
            speed_at: request.speed_at,
            now: request.now,
        },
        health,
    );
    // The next provider that can actually take this request; when nothing
    // else qualifies the hedge repeats whatever the first request is using.
    let hedge_name = order
        .iter()
        .skip(1)
        .copied()
        .find(|name| !has_image || name.sees_images())
        .or_else(|| order.first().copied())
        .unwrap_or(request.primary);
    let hedge_model = if hedge_name == request.primary {
        request.answer.model.clone()
    } else {
        ai::stand_in_model(
            hedge_name,
            request.speed,
            request.speed_at,
            has_image,
            request.now,
        )
        .to_string()
    };
    let hedge_info = Attempt {
        provider: hedge_name,
        model: hedge_model.clone(),
        attempt: 1,
    };

    // "This request lost", one for each of the two.
    let lost_first = Cancel::new();
    let lost_second = Cancel::new();

    let (tx, rx) = mpsc::channel();
    let first = Some(spawn_first(
        Arc::clone(&http),
        request,
        health,
        &lost_first,
        tx.clone(),
    )?);
    let mut second: Option<JoinHandle<()>> = None;

    let deadline = Instant::now() + hedge_after;
    let mut timer_running = true;
    let mut started_second = false;
    let mut finished = [false, false];
    let mut winner: Option<Racer> = None;
    let mut first_error: Option<ChainError> = None;
    // The latest attempt of the first request, so the winner report knows
    // what it was on.
    let mut latest_attempt = Attempt {
        provider: request.primary,
        model: request.answer.model.clone(),
        attempt: 0,
    };

    let outcome = loop {
        if timer_running
            && !started_second
            && !finished[0]
            && winner.is_none()
            && Instant::now() >= deadline
        {
            timer_running = false;
            started_second = true;
            on_hedge(&hedge_info);
            match spawn_second(
                Arc::clone(&http),
                request,
                hedge_name,
                &hedge_model,
                &lost_second,
                tx.clone(),
            ) {
                Ok(handle) => second = Some(handle),
                // The second request never got off the ground: the first
                // one carries on alone.
                Err(_) => finished[1] = true,
            }
        }

        let waiting = timer_running && !started_second && !finished[0] && winner.is_none();
        let received = if waiting {
            rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        } else {
            rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        let (racer, item) = match received {
            Ok(item) => item,
            // The delay is over: the top of the loop starts the second
            // request.
            Err(RecvTimeoutError::Timeout) => continue,
            // Both requests are gone without a word.
            Err(RecvTimeoutError::Disconnected) => {
                break Err(ChainError::Stopped(ProviderError::plain(
                    "the request ended without an answer",
                )));
            }
        };
        let index = racer as usize;
        // Once one request has won, anything from the other is discarded.
        if winner.is_some_and(|winner| winner != racer) {
            continue;
        }

        match item {
            Item::Attempt(attempt) => {
                latest_attempt = attempt.clone();
                on_attempt(&attempt);
            }
            Item::Fallback(event) => {
                // A failure is a fallback, not a hedge. (A vision reroute is
                // not a failure — it happens before anything is sent.)
                if event.reason != FallbackReason::Vision {
                    timer_running = false;
                }
                on_fallback(&event);
            }
            Item::Text(text) => {
                if winner.is_none() {
                    winner = Some(racer);
                    timer_running = false;
                    match racer {
                        Racer::First => lost_second.cancel(),
                        Racer::Second => lost_first.cancel(),
                    }
                    on_winner(&match racer {
                        Racer::First => Winner {
                            provider: latest_attempt.provider,
                            model: latest_attempt.model.clone(),
                            attempt: latest_attempt.attempt,
                            hedged: started_second,
                        },
                        Racer::Second => Winner {
                            provider: hedge_name,
                            model: hedge_model.clone(),
                            attempt: 1,
                            hedged: true,
                        },
                    });
                }
                if !on_text(&text) {
                    // The caller stopped the answer.
                    break Ok(());
                }
            }
            Item::Done => {
                finished[index] = true;
                if winner == Some(racer) {
                    break Ok(());
                }
                // A request that ends without a token: the other one may
                // still answer.
                if !started_second || (finished[0] && finished[1]) {
                    break match first_error {
                        Some(error) => Err(error),
                        None => Ok(()),
                    };
                }
            }
            Item::Error(error) => {
                finished[index] = true;
                // The request that was already answering failed: that is
                // the real error, and nothing else may take over an answer
                // that has started.
                if winner == Some(racer) {
                    break Err(error);
                }
                if racer == Racer::First && first_error.is_none() {
                    first_error = Some(error.clone());
                }
                if !started_second {
                    // Failed before any token and before the hedge: the
                    // fallback chain has already exhausted its options, so
                    // this is the real error.
                    break Err(error);
                }
                if finished[0] && finished[1] {
                    break Err(first_error.unwrap_or(error));
                }
            }
        }
    };

    // Whatever happened, nothing is left running.
    lost_first.cancel();
    lost_second.cancel();
    drop(tx);
    if let Some(handle) = first {
        if let Ok(remembered) = handle.join() {
            *health = remembered;
        }
    }
    if let Some(handle) = second {
        let _ = handle.join();
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::TransportError;
    use std::collections::{HashMap, VecDeque};
    use std::sync::{Condvar, Mutex};

    const NOW: f64 = 1_796_293_800_000.0;
    const GROQ: &str = "https://api.groq.com/openai/v1/chat/completions";
    const GEMINI: &str = "https://generativelanguage.googleapis.com/v1beta/models/gemini-3.6-flash:streamGenerateContent?alt=sse";
    const OPENROUTER: &str = "https://openrouter.ai/api/v1/chat/completions";
    /// Long enough that nothing in these tests waits for it.
    const LONG: Duration = Duration::from_secs(30);
    /// How often a waiting request looks at its stop flag.
    const POLL: Duration = Duration::from_millis(5);

    /// A gate the test opens to let a request go on.
    #[derive(Clone, Default)]
    struct Gate(Arc<(Mutex<bool>, Condvar)>);

    impl Gate {
        fn open(&self) {
            *self.0 .0.lock().unwrap() = true;
            self.0 .1.notify_all();
        }

        fn is_open(&self) -> bool {
            *self.0 .0.lock().unwrap()
        }

        /// Waits for the gate to open, for at most `timeout`.
        fn wait(&self, timeout: Duration) {
            let (lock, condvar) = &*self.0;
            let guard = lock.lock().unwrap();
            if *guard {
                return;
            }
            let _ = condvar.wait_timeout(guard, timeout).unwrap();
        }
    }

    /// What a request does after it has been sent.
    enum Step {
        /// Nothing until the gate is open.
        Wait(Gate),
        /// Hands this text to the caller.
        Chunk(String),
        /// Fails with this error.
        Fail(TransportError),
    }

    struct Script {
        status: u16,
        status_text: &'static str,
        /// A failure of the request itself, before any answer.
        refuse: Option<TransportError>,
        steps: Vec<Step>,
    }

    impl Script {
        fn ok(steps: Vec<Step>) -> Script {
            Script {
                status: 200,
                status_text: "OK",
                refuse: None,
                steps,
            }
        }

        /// The request itself fails: nothing answers.
        fn fails(message: &str) -> Script {
            Script {
                refuse: Some(TransportError::Failed(message.to_string())),
                ..Script::ok(vec![])
            }
        }
    }

    fn aborted() -> TransportError {
        TransportError::Aborted("The operation was aborted".to_string())
    }

    struct ScriptedResponse {
        status: u16,
        status_text: &'static str,
        steps: VecDeque<Step>,
        cancel: Cancel,
    }

    impl provider::Response for ScriptedResponse {
        fn status(&self) -> u16 {
            self.status
        }

        fn status_text(&self) -> &str {
            self.status_text
        }

        fn read(&mut self, on_chunk: &mut dyn FnMut(&[u8]) -> bool) -> Result<(), TransportError> {
            let until = Instant::now() + LONG;
            while let Some(step) = self.steps.pop_front() {
                match step {
                    Step::Wait(gate) => loop {
                        if self.cancel.is_cancelled() {
                            return Err(aborted());
                        }
                        if gate.is_open() {
                            break;
                        }
                        if Instant::now() >= until {
                            return Err(TransportError::Failed(
                                "the test never opened the gate".to_string(),
                            ));
                        }
                        gate.wait(POLL);
                    },
                    Step::Chunk(text) => {
                        if !on_chunk(text.as_bytes()) {
                            return Ok(());
                        }
                    }
                    Step::Fail(error) => return Err(error),
                }
            }
            Ok(())
        }
    }

    /// The network, replaced by scripts written per address.
    struct Scripted {
        routes: Mutex<HashMap<String, VecDeque<Script>>>,
        sent: Mutex<Vec<String>>,
    }

    impl Scripted {
        fn new(routes: Vec<(&str, Vec<Script>)>) -> Scripted {
            Scripted {
                routes: Mutex::new(
                    routes
                        .into_iter()
                        .map(|(url, scripts)| (url.to_string(), scripts.into()))
                        .collect(),
                ),
                sent: Mutex::new(Vec::new()),
            }
        }

        fn sent(&self) -> Vec<String> {
            self.sent.lock().unwrap().clone()
        }
    }

    impl Http for Scripted {
        fn send(
            &self,
            request: &provider::HttpRequest,
        ) -> Result<Box<dyn provider::Response>, TransportError> {
            self.sent.lock().unwrap().push(request.url.clone());
            if request.cancel.is_cancelled() {
                return Err(aborted());
            }
            let mut routes = self.routes.lock().unwrap();
            let script = routes
                .get_mut(&request.url)
                .and_then(VecDeque::pop_front)
                .unwrap_or_else(|| panic!("no script is left for {}", request.url));
            if let Some(error) = script.refuse {
                return Err(error);
            }
            Ok(Box::new(ScriptedResponse {
                status: script.status,
                status_text: script.status_text,
                steps: script.steps.into(),
                cancel: request.cancel.clone(),
            }))
        }
    }

    fn openai_chunk(text: &str) -> String {
        format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"{text}\"}}}}]}}\n\n")
    }

    fn gemini_chunk(text: &str) -> String {
        format!("data: {{\"candidates\":[{{\"content\":{{\"parts\":[{{\"text\":\"{text}\"}}]}}}}]}}\n\n")
    }

    fn all_keys() -> ApiKeys {
        Provider::ALL
            .iter()
            .map(|provider| (*provider, format!("k-{}", provider.name())))
            .collect()
    }

    fn answer(image: Option<&str>) -> AnswerRequest {
        AnswerRequest {
            prompt: "Q".to_string(),
            model: "openai/gpt-oss-120b".to_string(),
            base64_image: image.map(str::to_string),
            ..AnswerRequest::default()
        }
    }

    /// What one hedged answer looked like.
    struct Seen {
        result: Result<(), ChainError>,
        chunks: Vec<String>,
        attempts: Vec<Attempt>,
        fallbacks: Vec<FallbackEvent>,
        hedges: Vec<Attempt>,
        winner: Option<Winner>,
    }

    /// Runs a hedged answer. `on_hedge` and `on_winner` are called on the
    /// thread that asked for the answer, so they can pass a signal on.
    fn run(
        http: &Arc<Scripted>,
        request: &ChainRequest<'_>,
        health: &mut Health,
        hedge_after: Duration,
        on_hedge: impl FnMut(&Attempt) + Send,
        on_winner: impl FnMut(&Winner) + Send,
        keep_going: impl FnMut(&str) -> bool + Send,
    ) -> Seen {
        let shared: Arc<dyn Http + Send + Sync> = http.clone();
        let mut on_hedge = on_hedge;
        let mut on_winner = on_winner;
        let mut keep_going = keep_going;
        let mut chunks = Vec::new();
        let mut attempts = Vec::new();
        let mut fallbacks = Vec::new();
        let mut hedges = Vec::new();
        let mut winner = None;
        let result = stream_with_hedge(
            shared,
            request,
            health,
            hedge_after,
            &mut HedgeCallbacks {
                on_attempt: &mut |attempt| attempts.push(attempt.clone()),
                on_fallback: &mut |event| fallbacks.push(event.clone()),
                on_hedge: &mut |attempt| {
                    hedges.push(attempt.clone());
                    on_hedge(attempt);
                },
                on_winner: &mut |won| {
                    winner = Some(won.clone());
                    on_winner(won);
                },
                on_text: &mut |text| {
                    chunks.push(text.to_string());
                    keep_going(text)
                },
            },
        );
        Seen {
            result,
            chunks,
            attempts,
            fallbacks,
            hedges,
            winner,
        }
    }

    fn chain<'a>(answer: &'a AnswerRequest, keys: &'a ApiKeys) -> ChainRequest<'a> {
        ChainRequest {
            primary: Provider::Groq,
            answer,
            keys,
            enabled: true,
            speed: None,
            speed_at: None,
            now: NOW,
            cancel: Cancel::new(),
        }
    }

    #[test]
    fn the_first_request_answers_before_the_hedge() {
        let http = Arc::new(Scripted::new(vec![(
            GROQ,
            vec![Script::ok(vec![
                Step::Chunk(openai_chunk("a1")),
                Step::Chunk(openai_chunk("a2")),
            ])],
        )]));
        let answer = answer(None);
        let keys = all_keys();
        let mut health = Health::new();
        let seen = run(
            &http,
            &chain(&answer, &keys),
            &mut health,
            LONG,
            |_| {},
            |_| {},
            |_| true,
        );
        assert!(seen.result.is_ok());
        assert_eq!(seen.chunks, ["a1", "a2"]);
        assert!(seen.hedges.is_empty());
        assert_eq!(
            seen.attempts,
            [Attempt {
                provider: Provider::Groq,
                model: "openai/gpt-oss-120b".to_string(),
                attempt: 0,
            }]
        );
        assert_eq!(
            seen.winner,
            Some(Winner {
                provider: Provider::Groq,
                model: "openai/gpt-oss-120b".to_string(),
                attempt: 0,
                hedged: false,
            })
        );
        assert_eq!(http.sent(), [GROQ]);
    }

    #[test]
    fn the_second_request_wins_when_it_answers_first() {
        let a1 = Gate::default();
        let b2 = Gate::default();
        let http = Arc::new(Scripted::new(vec![
            (
                GROQ,
                vec![Script::ok(vec![
                    Step::Wait(a1.clone()),
                    Step::Chunk(openai_chunk("a1")),
                ])],
            ),
            (
                GEMINI,
                vec![Script::ok(vec![
                    Step::Chunk(gemini_chunk("b1")),
                    Step::Wait(b2.clone()),
                    Step::Chunk(gemini_chunk("b2")),
                ])],
            ),
        ]));
        let (hedge_tx, hedge_rx) = mpsc::channel();
        let (winner_tx, winner_rx) = mpsc::channel();
        let controller = thread::spawn(move || {
            hedge_rx.recv_timeout(LONG).expect("the hedge starts");
            winner_rx.recv_timeout(LONG).expect("a request wins");
            b2.open();
        });
        let answer = answer(None);
        let keys = all_keys();
        let mut health = Health::new();
        let seen = run(
            &http,
            &chain(&answer, &keys),
            &mut health,
            Duration::from_millis(20),
            move |_| {
                let _ = hedge_tx.send(());
            },
            move |won| {
                let _ = winner_tx.send(won.clone());
            },
            |_| true,
        );
        controller.join().unwrap();
        assert!(seen.result.is_ok());
        // Nothing the loser wrote is ever shown.
        assert_eq!(seen.chunks, ["b1", "b2"]);
        assert_eq!(
            seen.winner,
            Some(Winner {
                provider: Provider::Gemini,
                model: "gemini-3.6-flash".to_string(),
                attempt: 1,
                hedged: true,
            })
        );
        assert_eq!(seen.hedges.len(), 1);
        assert_eq!(http.sent(), [GROQ, GEMINI]);
    }

    #[test]
    fn the_first_request_can_still_win_after_the_hedge_started() {
        let a1 = Gate::default();
        let a2 = Gate::default();
        let b1 = Gate::default();
        let http = Arc::new(Scripted::new(vec![
            (
                GROQ,
                vec![Script::ok(vec![
                    Step::Wait(a1.clone()),
                    Step::Chunk(openai_chunk("a1")),
                    Step::Wait(a2.clone()),
                    Step::Chunk(openai_chunk("a2")),
                ])],
            ),
            (
                GEMINI,
                vec![Script::ok(vec![
                    Step::Wait(b1.clone()),
                    Step::Chunk(gemini_chunk("b1")),
                ])],
            ),
        ]));
        let (hedge_tx, hedge_rx) = mpsc::channel();
        let (winner_tx, winner_rx) = mpsc::channel();
        let controller = thread::spawn(move || {
            hedge_rx.recv_timeout(LONG).expect("the hedge starts");
            a1.open();
            winner_rx.recv_timeout(LONG).expect("a request wins");
            a2.open();
        });
        let answer = answer(None);
        let keys = all_keys();
        let mut health = Health::new();
        let seen = run(
            &http,
            &chain(&answer, &keys),
            &mut health,
            Duration::from_millis(20),
            move |_| {
                let _ = hedge_tx.send(());
            },
            move |won| {
                let _ = winner_tx.send(won.clone());
            },
            |_| true,
        );
        controller.join().unwrap();
        assert!(seen.result.is_ok());
        assert_eq!(seen.chunks, ["a1", "a2"]);
        assert_eq!(
            seen.winner,
            Some(Winner {
                provider: Provider::Groq,
                model: "openai/gpt-oss-120b".to_string(),
                attempt: 0,
                hedged: true,
            })
        );
    }

    #[test]
    fn a_fallback_is_not_hedged() {
        let http = Arc::new(Scripted::new(vec![
            (GROQ, vec![Script::fails("boom")]),
            (
                GEMINI,
                vec![Script::ok(vec![Step::Chunk(gemini_chunk("g1"))])],
            ),
        ]));
        let answer = answer(None);
        let keys = all_keys();
        let mut health = Health::new();
        let seen = run(
            &http,
            &chain(&answer, &keys),
            &mut health,
            LONG,
            |_| panic!("a failure is not hedged"),
            |_| {},
            |_| true,
        );
        assert!(seen.result.is_ok());
        assert_eq!(seen.chunks, ["g1"]);
        assert!(seen.hedges.is_empty());
        assert_eq!(seen.fallbacks.len(), 1);
        assert_eq!(
            seen.winner,
            Some(Winner {
                provider: Provider::Gemini,
                model: "gemini-3.6-flash".to_string(),
                attempt: 1,
                hedged: false,
            })
        );
        assert_eq!(http.sent(), [GROQ, GEMINI]);
    }

    #[test]
    fn a_chain_that_fails_before_the_hedge_is_the_real_error() {
        let routes: Vec<(&str, Vec<Script>)> = [
            GROQ,
            GEMINI,
            OPENROUTER,
            provider::NVIDIA_URL,
            "https://api.openai.com/v1/chat/completions",
            provider::ANTHROPIC_URL,
            "https://api.x.ai/v1/chat/completions",
            provider::REQUESTY_URL,
            provider::COHERE_URL,
            provider::HUGGINGFACE_URL,
        ]
        .into_iter()
        .map(|url| (url, vec![Script::fails("boom")]))
        .collect();
        let http = Arc::new(Scripted::new(routes));
        let answer = answer(None);
        let keys = all_keys();
        let mut health = Health::new();
        let seen = run(
            &http,
            &chain(&answer, &keys),
            &mut health,
            LONG,
            |_| panic!("a failure is not hedged"),
            |_| {},
            |_| true,
        );
        match seen.result {
            Err(ChainError::AllFailed(message)) => {
                assert!(
                    message.starts_with("Groq could not be reached: boom"),
                    "{message}"
                );
            }
            other => panic!("every provider failed, got {other:?}"),
        }
        assert!(seen.chunks.is_empty());
        assert_eq!(http.sent().len(), 10);
    }

    #[test]
    fn the_second_request_answers_when_the_first_one_fails() {
        let a1 = Gate::default();
        let http = Arc::new(Scripted::new(vec![(
            GROQ,
            vec![
                Script::ok(vec![
                    Step::Wait(a1.clone()),
                    Step::Fail(TransportError::Failed("boom".to_string())),
                ]),
                Script::ok(vec![Step::Chunk(openai_chunk("b1"))]),
            ],
        )]));
        let (hedge_tx, hedge_rx) = mpsc::channel();
        let controller = thread::spawn(move || {
            hedge_rx.recv_timeout(LONG).expect("the hedge starts");
            a1.open();
        });
        let answer = answer(None);
        let mut keys = ApiKeys::new();
        keys.insert(Provider::Groq, "k-groq".to_string());
        let mut health = Health::new();
        let seen = run(
            &http,
            &chain(&answer, &keys),
            &mut health,
            Duration::from_millis(20),
            move |_| {
                let _ = hedge_tx.send(());
            },
            |_| {},
            |_| true,
        );
        controller.join().unwrap();
        assert!(seen.result.is_ok());
        assert_eq!(seen.chunks, ["b1"]);
        assert_eq!(
            seen.winner,
            Some(Winner {
                provider: Provider::Groq,
                model: "openai/gpt-oss-120b".to_string(),
                attempt: 1,
                hedged: true,
            })
        );
        assert_eq!(http.sent(), [GROQ, GROQ]);
    }

    #[test]
    fn the_first_error_is_the_one_reported_when_both_fail() {
        let a1 = Gate::default();
        let b1 = Gate::default();
        let http = Arc::new(Scripted::new(vec![(
            GROQ,
            vec![
                Script::ok(vec![
                    Step::Wait(a1.clone()),
                    Step::Fail(TransportError::Failed("a-first".to_string())),
                ]),
                Script::ok(vec![
                    Step::Wait(b1.clone()),
                    Step::Fail(TransportError::Failed("b-second".to_string())),
                ]),
            ],
        )]));
        let (hedge_tx, hedge_rx) = mpsc::channel();
        let controller = thread::spawn(move || {
            hedge_rx.recv_timeout(LONG).expect("the hedge starts");
            a1.open();
            b1.open();
        });
        let answer = answer(None);
        let mut keys = ApiKeys::new();
        keys.insert(Provider::Groq, "k-groq".to_string());
        let mut health = Health::new();
        let seen = run(
            &http,
            &chain(&answer, &keys),
            &mut health,
            Duration::from_millis(20),
            move |_| {
                let _ = hedge_tx.send(());
            },
            |_| {},
            |_| true,
        );
        controller.join().unwrap();
        match seen.result {
            Err(ChainError::AllFailed(message)) => {
                assert!(message.contains("a-first"), "{message}");
                assert!(!message.contains("b-second"), "{message}");
            }
            other => panic!("both requests failed, got {other:?}"),
        }
        assert!(seen.chunks.is_empty());
        assert!(seen.winner.is_none());
    }

    #[test]
    fn a_request_that_ends_without_a_token_before_the_hedge_is_an_empty_answer() {
        let http = Arc::new(Scripted::new(vec![(GROQ, vec![Script::ok(vec![])])]));
        let answer = answer(None);
        let keys = all_keys();
        let mut health = Health::new();
        let seen = run(
            &http,
            &chain(&answer, &keys),
            &mut health,
            LONG,
            |_| panic!("nothing is hedged"),
            |_| {},
            |_| true,
        );
        assert!(seen.result.is_ok());
        assert!(seen.chunks.is_empty());
        assert!(seen.winner.is_none());
        assert_eq!(http.sent(), [GROQ]);
    }

    #[test]
    fn the_second_request_answers_when_the_first_one_has_nothing_to_say() {
        let a1 = Gate::default();
        let http = Arc::new(Scripted::new(vec![
            (GROQ, vec![Script::ok(vec![Step::Wait(a1.clone())])]),
            (
                GEMINI,
                vec![Script::ok(vec![Step::Chunk(gemini_chunk("b1"))])],
            ),
        ]));
        let (hedge_tx, hedge_rx) = mpsc::channel();
        let controller = thread::spawn(move || {
            hedge_rx.recv_timeout(LONG).expect("the hedge starts");
            a1.open();
        });
        let answer = answer(None);
        let keys = all_keys();
        let mut health = Health::new();
        let seen = run(
            &http,
            &chain(&answer, &keys),
            &mut health,
            Duration::from_millis(20),
            move |_| {
                let _ = hedge_tx.send(());
            },
            |_| {},
            |_| true,
        );
        controller.join().unwrap();
        assert!(seen.result.is_ok());
        assert_eq!(seen.chunks, ["b1"]);
        assert_eq!(
            seen.winner.map(|winner| winner.provider),
            Some(Provider::Gemini)
        );
    }

    #[test]
    fn two_requests_that_have_nothing_to_say_are_an_empty_answer() {
        let a1 = Gate::default();
        let b1 = Gate::default();
        let http = Arc::new(Scripted::new(vec![
            (GROQ, vec![Script::ok(vec![Step::Wait(a1.clone())])]),
            (GEMINI, vec![Script::ok(vec![Step::Wait(b1.clone())])]),
        ]));
        let (hedge_tx, hedge_rx) = mpsc::channel();
        let controller = thread::spawn(move || {
            hedge_rx.recv_timeout(LONG).expect("the hedge starts");
            a1.open();
            b1.open();
        });
        let answer = answer(None);
        let keys = all_keys();
        let mut health = Health::new();
        let seen = run(
            &http,
            &chain(&answer, &keys),
            &mut health,
            Duration::from_millis(20),
            move |_| {
                let _ = hedge_tx.send(());
            },
            |_| {},
            |_| true,
        );
        controller.join().unwrap();
        assert!(seen.result.is_ok());
        assert!(seen.chunks.is_empty());
        assert!(seen.winner.is_none());
    }

    #[test]
    fn a_screenshot_is_never_hedged_to_a_provider_that_cannot_see_it() {
        let a1 = Gate::default();
        let b1 = Gate::default();
        let http = Arc::new(Scripted::new(vec![
            (
                GEMINI,
                vec![Script::ok(vec![
                    Step::Wait(a1.clone()),
                    Step::Chunk(gemini_chunk("a1")),
                ])],
            ),
            (
                OPENROUTER,
                vec![Script::ok(vec![
                    Step::Wait(b1.clone()),
                    Step::Chunk(openai_chunk("b1")),
                ])],
            ),
        ]));
        let (hedge_tx, hedge_rx) = mpsc::channel();
        let controller = thread::spawn(move || {
            hedge_rx.recv_timeout(LONG).expect("the hedge starts");
            a1.open();
        });
        let mut answer = answer(Some("iVBORw0KGgo="));
        answer.model = "gemini-3.6-flash".to_string();
        let keys = all_keys();
        let mut request = chain(&answer, &keys);
        request.primary = Provider::Gemini;
        let mut health = Health::new();
        let seen = run(
            &http,
            &request,
            &mut health,
            Duration::from_millis(20),
            move |_| {
                let _ = hedge_tx.send(());
            },
            |_| {},
            |_| true,
        );
        controller.join().unwrap();
        assert!(seen.result.is_ok());
        assert_eq!(seen.chunks, ["a1"]);
        // Groq and NVIDIA are blind: neither is asked, though both have a key.
        assert_eq!(http.sent(), [GEMINI, OPENROUTER]);
        assert_eq!(
            seen.hedges,
            [Attempt {
                provider: Provider::OpenRouter,
                model: "openrouter/auto".to_string(),
                attempt: 1,
            }]
        );
    }

    #[test]
    fn with_nothing_else_configured_the_hedge_repeats_the_same_provider() {
        let a1 = Gate::default();
        let b1 = Gate::default();
        let http = Arc::new(Scripted::new(vec![(
            GROQ,
            vec![
                Script::ok(vec![
                    Step::Wait(a1.clone()),
                    Step::Chunk(openai_chunk("a1")),
                ]),
                Script::ok(vec![
                    Step::Wait(b1.clone()),
                    Step::Chunk(openai_chunk("b1")),
                ]),
            ],
        )]));
        let (hedge_tx, hedge_rx) = mpsc::channel();
        let controller = thread::spawn(move || {
            hedge_rx.recv_timeout(LONG).expect("the hedge starts");
            a1.open();
        });
        let answer = answer(None);
        let mut keys = ApiKeys::new();
        keys.insert(Provider::Groq, "k-groq".to_string());
        let mut health = Health::new();
        let seen = run(
            &http,
            &chain(&answer, &keys),
            &mut health,
            Duration::from_millis(20),
            move |_| {
                let _ = hedge_tx.send(());
            },
            |_| {},
            |_| true,
        );
        controller.join().unwrap();
        assert!(seen.result.is_ok());
        assert_eq!(seen.chunks, ["a1"]);
        assert_eq!(http.sent(), [GROQ, GROQ]);
        assert_eq!(
            seen.winner,
            Some(Winner {
                provider: Provider::Groq,
                model: "openai/gpt-oss-120b".to_string(),
                attempt: 0,
                hedged: true,
            })
        );
    }

    #[test]
    fn the_caller_can_stop_the_answer() {
        let never = Gate::default();
        let http = Arc::new(Scripted::new(vec![(
            GROQ,
            vec![Script::ok(vec![
                Step::Chunk(openai_chunk("a1")),
                Step::Wait(never.clone()),
                Step::Chunk(openai_chunk("a2")),
            ])],
        )]));
        let answer = answer(None);
        let keys = all_keys();
        let mut health = Health::new();
        let seen = run(
            &http,
            &chain(&answer, &keys),
            &mut health,
            LONG,
            |_| {},
            |_| {},
            |_| false,
        );
        // Stopping is not a failure, and nothing is left waiting: the
        // function only returns once both requests are gone.
        assert!(seen.result.is_ok());
        assert_eq!(seen.chunks, ["a1"]);
        assert_eq!(http.sent(), [GROQ]);
    }

    #[test]
    fn the_user_can_stop_the_answer() {
        let a1 = Gate::default();
        let http = Arc::new(Scripted::new(vec![(
            GROQ,
            vec![Script::ok(vec![
                Step::Wait(a1.clone()),
                Step::Chunk(openai_chunk("a1")),
            ])],
        )]));
        let answer = answer(None);
        let keys = all_keys();
        let request = chain(&answer, &keys);
        request.cancel.cancel();
        let mut health = Health::new();
        let seen = run(
            &http,
            &request,
            &mut health,
            LONG,
            |_| panic!("nothing is hedged"),
            |_| {},
            |_| true,
        );
        match seen.result {
            Err(ChainError::Stopped(error)) => {
                assert!(error.aborted);
                assert_eq!(error.message, "The operation was aborted");
            }
            other => panic!("the answer was stopped, got {other:?}"),
        }
        assert!(seen.chunks.is_empty());
        assert_eq!(http.sent(), [GROQ]);
    }

    #[test]
    fn what_the_first_request_learned_about_a_provider_is_kept() {
        let http = Arc::new(Scripted::new(vec![
            (
                GROQ,
                vec![Script {
                    status: 404,
                    status_text: "Not Found",
                    refuse: None,
                    steps: vec![],
                }],
            ),
            (
                GEMINI,
                vec![Script::ok(vec![Step::Chunk(gemini_chunk("g1"))])],
            ),
        ]));
        let answer = answer(None);
        let keys = all_keys();
        let mut health = Health::new();
        let seen = run(
            &http,
            &chain(&answer, &keys),
            &mut health,
            LONG,
            |_| {},
            |_| {},
            |_| true,
        );
        assert!(seen.result.is_ok());
        assert_eq!(seen.chunks, ["g1"]);
        assert!(health.is_unhealthy(
            Provider::Groq,
            &ai::failure_fingerprint("k-groq", "openai/gpt-oss-120b"),
            NOW
        ));
        assert_eq!(health.len(), 1);
    }
}

//! The app, on a machine made of test doubles.
//!
//! Every test gets its own stand-in for the network, the sound card, the
//! screen and the disk, and drives the app the way the interface and the
//! shortcuts do. What is checked is what the user would see: the pages,
//! the transcript, the history, the store.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use cloakiq_audio::socket::{Connector, Message, Socket, SocketError};
use cloakiq_core::catalog::Provider;
use cloakiq_core::detector::{detect_question, Context};
use cloakiq_core::export::LocalTime;
use cloakiq_core::meetings::MeetingApp;
use cloakiq_core::provider::{Cancel, Http, HttpRequest, Response, TransportError};
use cloakiq_core::shortcuts::{Action, Shortcuts};
use cloakiq_core::store::{Protector, QAPair, TranscriptSegment};

use cloakiq_flow::state::{ImportStep, Kind, NotesStatus, Page, PageTurn, ResumeImport, Screen};
use cloakiq_flow::{App, Platform};

// --- The network -----------------------------------------------------------

/// What one request is answered with.
enum Reply {
    /// A streamed answer, one piece per entry.
    Chunks(Vec<&'static str>),
    /// A whole body and its status.
    Body { status: u16, body: String },
    /// A request that never answers until it is stopped.
    Hang,
    /// A network that is not there.
    Fail,
}

struct FakeInner {
    replies: Mutex<VecDeque<Reply>>,
    requests: Mutex<Vec<HttpRequest>>,
    inbox: Mutex<VecDeque<String>>,
    capture_fails: AtomicBool,
    captures: AtomicUsize,
    screenshot: Mutex<Result<String, String>>,
    shortcuts: Mutex<Vec<Shortcuts>>,
    /// The actions another program holds, as `apply_shortcuts` reports them.
    conflicts: Mutex<Vec<String>>,
    root: PathBuf,
}

/// The machine, as the app sees it.
#[derive(Clone)]
struct Fake {
    inner: Arc<FakeInner>,
}

impl Fake {
    fn new() -> Fake {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "cloakiq-flow-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).expect("a directory of its own");
        Fake {
            inner: Arc::new(FakeInner {
                replies: Mutex::new(VecDeque::new()),
                requests: Mutex::new(Vec::new()),
                inbox: Mutex::new(VecDeque::new()),
                capture_fails: AtomicBool::new(false),
                captures: AtomicUsize::new(0),
                screenshot: Mutex::new(Ok(String::from("data:image/jpeg;base64,QUJDREVGRw=="))),
                shortcuts: Mutex::new(Vec::new()),
                conflicts: Mutex::new(Vec::new()),
                root,
            }),
        }
    }

    fn reply(&self, reply: Reply) {
        self.inner.replies.lock().unwrap().push_back(reply);
    }

    fn requests(&self) -> Vec<HttpRequest> {
        self.inner.requests.lock().unwrap().clone()
    }

    /// The speech engine hears these words, finalised, and says the speaker
    /// has stopped.
    fn say(&self, text: &str) {
        self.inner.inbox.lock().unwrap().push_back(format!(
            "{{\"type\":\"Results\",\"channel\":{{\"alternatives\":[{{\"transcript\":\"{text}\",\"words\":[{{\"confidence\":0.95}}]}}]}},\"is_final\":true,\"speech_final\":true}}"
        ));
    }

    fn fail_capture(&self) {
        self.inner.capture_fails.store(true, Ordering::SeqCst);
    }

    fn fail_screenshot(&self, message: &str) {
        *self.inner.screenshot.lock().unwrap() = Err(message.to_string());
    }

    fn registered(&self) -> Vec<Shortcuts> {
        self.inner.shortcuts.lock().unwrap().clone()
    }

    /// From now on, the keys of these actions are held by another program.
    fn hold(&self, actions: &[Action]) {
        *self.inner.conflicts.lock().unwrap() = actions
            .iter()
            .map(|action| action.label().to_string())
            .collect();
    }

    fn root(&self) -> PathBuf {
        self.inner.root.clone()
    }

    fn downloads(&self) -> PathBuf {
        self.inner.root.join("downloads")
    }
}

impl Drop for FakeInner {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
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
        if self.status == 200 {
            "OK"
        } else {
            "Error"
        }
    }

    fn read(&mut self, on_chunk: &mut dyn FnMut(&[u8]) -> bool) -> Result<(), TransportError> {
        if self.hang {
            while !self.cancel.is_cancelled() {
                thread::sleep(Duration::from_millis(5));
            }
            return Err(TransportError::Aborted(String::from("stopped")));
        }
        for piece in self.body.chunks(1) {
            if !on_chunk(piece) {
                break;
            }
        }
        Ok(())
    }
}

struct FakeHttp {
    inner: Arc<FakeInner>,
}

impl Http for FakeHttp {
    fn send(&self, request: &HttpRequest) -> Result<Box<dyn Response>, TransportError> {
        self.inner.requests.lock().unwrap().push(request.clone());
        let reply = self
            .inner
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Reply::Body {
                status: 500,
                body: String::from("{\"error\":{\"message\":\"no reply was queued\"}}"),
            });
        let response = match reply {
            Reply::Chunks(pieces) => {
                let mut body = String::new();
                for piece in pieces {
                    body.push_str(&format!(
                        "data: {{\"choices\":[{{\"delta\":{{\"content\":\"{}\"}}}}]}}\n\n",
                        json_text(piece)
                    ));
                }
                body.push_str("data: [DONE]\n\n");
                FakeResponse {
                    status: 200,
                    body: body.into_bytes(),
                    cancel: request.cancel.clone(),
                    hang: false,
                }
            }
            Reply::Body { status, body } => FakeResponse {
                status,
                body: body.into_bytes(),
                cancel: request.cancel.clone(),
                hang: false,
            },
            Reply::Hang => FakeResponse {
                status: 200,
                body: Vec::new(),
                cancel: request.cancel.clone(),
                hang: true,
            },
            Reply::Fail => {
                return Err(TransportError::Failed(String::from(
                    "the network is not there",
                )))
            }
        };
        Ok(Box::new(response))
    }
}

/// The text as it is written inside a JSON string.
fn json_text(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

// --- The speech stream -----------------------------------------------------

struct FakeSocket {
    inner: Arc<FakeInner>,
    closed: Arc<AtomicBool>,
}

impl Socket for FakeSocket {
    fn send(&mut self, _message: Message) -> Result<(), SocketError> {
        Ok(())
    }

    fn receive(&mut self, timeout: Duration) -> Result<Option<Message>, SocketError> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(text) = self.inner.inbox.lock().unwrap().pop_front() {
                return Ok(Some(Message::Text(text)));
            }
            if self.closed.load(Ordering::SeqCst) {
                return Err(SocketError::Closed(String::from("closed")));
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn close(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
    }
}

struct FakeConnector {
    inner: Arc<FakeInner>,
}

impl Connector for FakeConnector {
    fn connect(&mut self, _url: &str, api_key: &str) -> Result<Box<dyn Socket + Send>, String> {
        if api_key.is_empty() {
            return Err(String::from("no key"));
        }
        Ok(Box::new(FakeSocket {
            inner: Arc::clone(&self.inner),
            closed: Arc::new(AtomicBool::new(false)),
        }))
    }
}

// --- The disk --------------------------------------------------------------

/// A seal that is not one: it only has to be undone by the same code.
struct Xor;

impl Protector for Xor {
    fn protect(&self, plain: &[u8]) -> Result<Vec<u8>, String> {
        Ok(plain.iter().map(|byte| byte ^ 0x5A).collect())
    }

    fn unprotect(&self, sealed: &[u8]) -> Result<Vec<u8>, String> {
        Ok(sealed.iter().map(|byte| byte ^ 0x5A).collect())
    }
}

impl Platform for Fake {
    fn http(&self) -> Arc<dyn Http + Send + Sync> {
        Arc::new(FakeHttp {
            inner: Arc::clone(&self.inner),
        })
    }

    fn connector(&self) -> Box<dyn Connector + Send> {
        Box::new(FakeConnector {
            inner: Arc::clone(&self.inner),
        })
    }

    fn protector(&self) -> Arc<dyn Protector + Send + Sync> {
        Arc::new(Xor)
    }

    fn app_data(&self) -> PathBuf {
        self.root()
    }

    fn downloads(&self) -> PathBuf {
        Fake::downloads(self)
    }

    fn screenshot(&self) -> Result<String, String> {
        self.inner.screenshot.lock().unwrap().clone()
    }

    fn capture(&self, audio: Sender<Vec<i16>>, stop: Arc<AtomicBool>) -> Result<(), String> {
        if self.inner.capture_fails.load(Ordering::SeqCst) {
            return Err(String::from("no playback device"));
        }
        self.inner.captures.fetch_add(1, Ordering::SeqCst);
        thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                if audio.send(vec![0; 160]).is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
        });
        Ok(())
    }

    fn local_time(&self, _ts: f64) -> LocalTime {
        LocalTime {
            year: 2026,
            month: 12,
            day: 22,
            hour: 9,
            minute: 5,
        }
    }

    fn apply_shortcuts(&self, bindings: &Shortcuts) -> Result<Vec<String>, String> {
        self.inner.shortcuts.lock().unwrap().push(bindings.clone());
        Ok(self.inner.conflicts.lock().unwrap().clone())
    }
}

// --- Helpers ---------------------------------------------------------------

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

/// An app with a speech key and a Groq key.
fn app_with_keys(platform: &Fake) -> App {
    let app = App::new(Arc::new(platform.clone()));
    {
        let mut st = app.lock();
        st.settings.deepgram_api_key = String::from("dg-key");
        st.settings.set_api_key(Provider::Groq, "gsk-key");
        st.settings.active_provider = Provider::Groq.name().to_string();
        st.settings.active_model = Provider::Groq.default_model().to_string();
    }
    app
}

fn segment(at: f64, text: &str) -> TranscriptSegment {
    TranscriptSegment {
        at,
        text: text.to_string(),
    }
}

// --- The tests -------------------------------------------------------------

#[test]
fn a_question_that_was_heard_is_answered() {
    // The sentence the test speaks must be one the detector answers.
    let context = Context {
        early_in_call: true,
        ..Context::default()
    };
    let verdict = detect_question("how do you reverse a linked list", &context);
    assert!(verdict.is_question, "{verdict:?}");

    let platform = Fake::new();
    platform.reply(Reply::Chunks(vec![
        "Reversing ",
        "a linked list ",
        "takes three pointers.",
    ]));
    let app = app_with_keys(&platform);
    app.start_live(false);
    assert!(app.lock().live.active);
    wait_until("the stream", || app.lock().live.connected);

    platform.say("how do you reverse a linked list");
    wait_until("the answer", || {
        app.lock()
            .pages
            .first()
            .is_some_and(|page| !page.streaming && !page.answer.is_empty())
    });

    let st = app.lock();
    assert_eq!(st.pages.len(), 1);
    assert_eq!(st.pages[0].kind, Kind::Live);
    assert_eq!(st.pages[0].question, "how do you reverse a linked list");
    assert_eq!(
        st.pages[0].answer,
        "Reversing a linked list takes three pointers."
    );
    // The words are in the transcript of the call, and no longer "live".
    assert_eq!(st.transcript.len(), 1);
    assert_eq!(st.transcript[0].text, "how do you reverse a linked list");
    assert!(!st.streaming);
    assert_eq!(st.call.qa.len(), 1);
    assert_eq!(st.call.qa[0].feature, "ai-answer");
    assert!(st.call.features.contains("ai-answer"));
    let latency = st.pages[0].latency.as_ref().expect("a latency record");
    assert_eq!(latency.provider, "groq");
    assert!(latency.first_token_ms.is_some());
    drop(st);

    // The words leave the live line as the question is sent.
    wait_until("the live text to clear", || app.lock().live.text.is_empty());

    // The request the provider was sent is the one the app has always sent.
    let requests = platform.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(
        requests[0].url,
        "https://api.groq.com/openai/v1/chat/completions"
    );
    let body = String::from_utf8_lossy(&requests[0].body);
    assert!(body.contains("how do you reverse a linked list"), "{body}");
    app.shutdown();
}

#[test]
fn nothing_is_answered_without_a_key() {
    let platform = Fake::new();
    let app = App::new(Arc::new(platform.clone()));
    app.ask_live(String::from("why"), true, 0, None);
    {
        let st = app.lock();
        assert_eq!(
            st.error.as_deref(),
            Some("No API key for groq. Open Settings to add one.")
        );
        assert!(st.pages.is_empty());
        assert!(!st.streaming);
    }
    app.start_live(false);
    {
        let st = app.lock();
        assert_eq!(
            st.error.as_deref(),
            Some("Deepgram API key missing — add it in Settings.")
        );
        assert!(!st.live.active);
    }
    assert_eq!(platform.inner.captures.load(Ordering::SeqCst), 0);

    // A key alone is not a sound card.
    let app = app_with_keys(&platform);
    platform.fail_capture();
    app.start_live(false);
    {
        let st = app.lock();
        assert_eq!(st.error.as_deref(), Some("no playback device"));
        assert!(!st.live.active);
    }
    app.shutdown();
}

#[test]
fn a_screenshot_is_answered_and_listening_stops() {
    let platform = Fake::new();
    platform.reply(Reply::Chunks(vec!["Use ", "a hash map."]));
    let app = app_with_keys(&platform);
    app.start_live(false);
    wait_until("the stream", || app.lock().live.connected);

    app.ask_screen(String::from("data:image/jpeg;base64,QUJD"));
    wait_until("the answer", || {
        app.lock()
            .pages
            .first()
            .is_some_and(|page| !page.streaming && !page.answer.is_empty())
    });
    {
        let st = app.lock();
        assert!(!st.live.active, "listening stops for a screenshot");
        assert_eq!(st.pages.len(), 1);
        assert_eq!(st.pages[0].kind, Kind::Screen);
        assert!(st.pages[0].question.is_empty());
        assert_eq!(st.pages[0].answer, "Use a hash map.");
        assert_eq!(st.call.qa[0].question, "Screen Analysis");
        assert!(st.call.features.contains("screen"));
    }
    // Groq cannot see images, so its request says that a screenshot was
    // attached rather than sending it; the page is a screen page either way.
    let requests = platform.requests();
    let body = String::from_utf8_lossy(&requests[0].body);
    assert!(body.contains("a screenshot was attached"), "{body}");
    assert!(
        body.contains("screenshot of the candidate's screen"),
        "{body}"
    );
    app.shutdown();
}

#[test]
fn a_screenshot_that_fails_is_said_so() {
    let platform = Fake::new();
    platform.fail_screenshot("the display went away");
    let app = app_with_keys(&platform);
    app.capture_and_solve();
    let st = app.lock();
    assert_eq!(
        st.error.as_deref(),
        Some("Failed to capture screen. the display went away")
    );
    assert!(st.pages.is_empty());
}

#[test]
fn a_newer_answer_takes_over_from_the_one_before_it() {
    let platform = Fake::new();
    platform.reply(Reply::Hang);
    platform.reply(Reply::Chunks(vec!["second"]));
    let app = app_with_keys(&platform);

    app.ask_follow_up("first");
    wait_until("the first request", || platform.requests().len() == 1);
    assert!(app.lock().pages[0].streaming);

    app.ask_follow_up("second");
    wait_until("the second answer", || {
        let st = app.lock();
        st.pages.len() == 1 && !st.pages[0].streaming && st.pages[0].answer == "second"
    });
    let st = app.lock();
    assert_eq!(st.pages[0].question, "second");
    assert!(!st.streaming);
    assert_eq!(st.call.qa.len(), 1);
    assert_eq!(st.call.qa[0].question, "second");
    drop(st);
    app.shutdown();
}

#[test]
fn an_answer_that_fails_says_why() {
    let platform = Fake::new();
    platform.reply(Reply::Body {
        status: 401,
        body: String::from("{\"error\":{\"message\":\"Invalid API Key\"}}"),
    });
    let app = app_with_keys(&platform);
    app.ask_follow_up("why");
    wait_until("the failure", || app.lock().error.is_some());
    let st = app.lock();
    assert!(st.error.as_deref().unwrap().contains("Invalid API Key"));
    assert!(st.pages.is_empty(), "a page without an answer is not kept");
    assert!(!st.streaming);
}

#[test]
fn a_network_that_is_not_there_is_said_so() {
    let platform = Fake::new();
    platform.reply(Reply::Fail);
    let app = app_with_keys(&platform);
    app.ask_follow_up("why");
    wait_until("the failure", || app.lock().error.is_some());
    let st = app.lock();
    let error = st.error.clone().expect("an error");
    assert!(error.contains("the network is not there"), "{error}");
    assert!(st.pages.is_empty());
    assert!(!st.streaming);
}

#[test]
fn a_chat_message_is_answered_in_the_chat() {
    let platform = Fake::new();
    platform.reply(Reply::Chunks(vec!["Hello ", "there"]));
    let app = app_with_keys(&platform);
    app.chat_send("explain this");
    wait_until("the reply", || !app.lock().chat_streaming);
    let st = app.lock();
    assert_eq!(st.chat.len(), 2);
    assert!(st.chat[0].from_user);
    assert_eq!(st.chat[0].text, "explain this");
    assert!(!st.chat[1].from_user);
    assert_eq!(st.chat[1].text, "Hello there");
    assert_eq!(st.call.qa.len(), 1);
    assert_eq!(st.call.qa[0].feature, "chat");
    assert!(st.call.features.contains("chat"));
    // The chat is not a page, and the request carried the message before it.
    assert!(st.pages.is_empty());
    drop(st);
    let body = String::from_utf8_lossy(&platform.requests()[0].body).into_owned();
    assert!(body.contains("explain this"), "{body}");
    app.shutdown();
}

#[test]
fn the_call_is_saved_with_its_notes_when_it_ends() {
    let platform = Fake::new();
    let app = app_with_keys(&platform);
    app.lock().settings.deepgram_api_key = String::new();
    {
        let mut st = app.lock();
        st.screen = Screen::Interview;
        st.transcript = (0..3)
            .map(|index| {
                segment(
                    1_000.0 + index as f64 * 1_000.0,
                    "the interviewer is asking about distributed systems and how the candidate would design a cache for a global payments platform",
                )
            })
            .collect();
        st.call.qa.push(QAPair {
            id: Some(String::from("q1")),
            question: String::from("how would you design a cache"),
            answer: String::from("With consistent hashing."),
            feature: String::from("ai-answer"),
            timestamp: 2_000.0,
            latency: None,
            vote: None,
            marked: None,
        });
    }
    platform.reply(Reply::Chunks(vec!["## Summary\n", "It went well."]));

    app.finish_session(true);
    wait_until("the notes", || {
        app.lock().notes.status == NotesStatus::Ready
    });
    {
        let st = app.lock();
        assert_eq!(st.screen, Screen::Home);
        assert_eq!(st.history.len(), 1);
        let entry = &st.history[0];
        assert_eq!(entry.transcript.len(), 3);
        assert_eq!(entry.qa_history.len(), 1);
        assert_eq!(entry.solution, "With consistent hashing.");
        assert_eq!(entry.interview_type, "general");
        assert_eq!(entry.notes.as_deref(), Some("## Summary\nIt went well."));
        assert_eq!(st.notes.text, "## Summary\nIt went well.");
        // The next call starts clean.
        assert!(st.pages.is_empty());
        assert!(st.transcript.is_empty());
        assert!(st.call.qa.is_empty());
    }

    // And it is in the store, not only in memory. The store is written
    // just after the notes are shown, so this waits for that write.
    wait_until("the store", || {
        let again = App::new(Arc::new(platform.clone()));
        let saved = again
            .lock()
            .history
            .first()
            .and_then(|entry| entry.notes.clone());
        again.shutdown();
        saved.as_deref() == Some("## Summary\nIt went well.")
    });
    app.shutdown();
}

#[test]
fn the_transcript_is_exported_to_downloads() {
    let platform = Fake::new();
    std::fs::create_dir_all(platform.downloads()).unwrap();
    let app = app_with_keys(&platform);
    {
        let mut st = app.lock();
        st.interview.company_name = String::from("Acme Corp");
        st.transcript = vec![segment(1_000.0, "hello there")];
        st.call.qa.push(QAPair {
            id: Some(String::from("q1")),
            question: String::from("why"),
            answer: String::from("because"),
            feature: String::from("ai-answer"),
            timestamp: 1_500.0,
            latency: None,
            vote: None,
            marked: None,
        });
    }
    app.export_transcript();
    let st = app.lock();
    let path = PathBuf::from(st.export_path.clone().expect("a path"));
    assert_eq!(
        path.file_name().unwrap().to_string_lossy(),
        "CloakIQ-transcript-acme-corp-2026-12-22-0905.txt"
    );
    let text = std::fs::read_to_string(&path).expect("the exported file");
    assert!(text.contains("hello there"), "{text}");
    assert!(text.contains("because"), "{text}");
    assert!(st.export_error.is_none());
}

#[test]
fn a_key_is_tested_with_the_cheapest_request() {
    let platform = Fake::new();
    platform.reply(Reply::Body {
        status: 200,
        body: String::from("{}"),
    });
    platform.reply(Reply::Body {
        status: 401,
        body: String::from("{\"error\":{\"message\":\"Invalid API Key\"}}"),
    });
    let app = App::new(Arc::new(platform.clone()));

    app.test_key(String::from("groq"), String::from("gsk-key"), None);
    wait_until("the key test", || {
        app.lock()
            .key_tests
            .get("groq")
            .is_some_and(|test| !test.testing)
    });
    {
        let st = app.lock();
        let test = &st.key_tests["groq"];
        assert!(test.ok);
        assert_eq!(test.message, "Groq Key Valid! ⚡");
    }
    assert_eq!(
        platform.requests()[0].url,
        "https://api.groq.com/openai/v1/chat/completions"
    );

    app.test_key(String::from("groq"), String::from("bad"), None);
    wait_until("the second key test", || {
        app.lock()
            .key_tests
            .get("groq")
            .is_some_and(|test| !test.testing && !test.ok)
    });
    assert_eq!(
        app.lock().key_tests["groq"].message,
        "Invalid Key (HTTP 401)"
    );
}

#[test]
fn a_shortcut_is_registered_at_once_and_saved() {
    let platform = Fake::new();
    let app = App::new(Arc::new(platform.clone()));
    app.set_shortcut(Action::CaptureAndSolve, "CommandOrControl+Alt+E");
    assert_eq!(
        app.lock().shortcuts.get(Action::CaptureAndSolve),
        "CommandOrControl+Alt+E"
    );
    let registered = platform.registered();
    assert_eq!(registered.len(), 1);
    assert_eq!(
        registered[0].get(Action::CaptureAndSolve),
        "CommandOrControl+Alt+E"
    );

    let again = App::new(Arc::new(platform.clone()));
    assert_eq!(
        again.lock().shortcuts.get(Action::CaptureAndSolve),
        "CommandOrControl+Alt+E"
    );
}

#[test]
fn the_electron_store_is_read_and_never_written() {
    let platform = Fake::new();
    let app = App::new(Arc::new(platform.clone()));
    let directory = platform.root().join("CloakIQ");
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("cloakiq-data.json");
    let model = Provider::Gemini.default_model();
    let saved = format!(
        "{{\"settings\":{{\"activeProvider\":\"gemini\",\"activeModel\":\"{model}\",\"apiKeys\":{{\"gemini\":\"g-key\"}},\"deepgramApiKey\":\"dg-key\"}},\"history\":[],\"savedProfile\":{{\"fullName\":\"Ada\"}}}}"
    );
    std::fs::write(&path, &saved).unwrap();

    app.import_electron();
    {
        let st = app.lock();
        assert_eq!(st.settings.active_provider, "gemini");
        assert_eq!(st.settings.active_model, model);
        assert_eq!(st.settings.deepgram_api_key, "dg-key");
        assert_eq!(st.settings.api_key(Provider::Gemini), "g-key");
        assert_eq!(st.profile.as_ref().unwrap().full_name, "Ada");
        assert!(st.import_status.is_some());
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap(), saved);
    // The app's own store has it now.
    assert!(directory.join("cloakiq-rust.store").exists());
}

#[test]
fn the_meeting_prompt_starts_listening_and_asks_when_the_call_ends() {
    let platform = Fake::new();
    let app = app_with_keys(&platform);
    let meeting = MeetingApp {
        id: String::from("zoom"),
        name: String::from("Zoom"),
        process: String::from("Zoom.exe"),
        title: String::from("Zoom Meeting"),
    };

    app.meeting_changed(std::slice::from_ref(&meeting));
    assert_eq!(app.lock().meeting.as_ref(), Some(&meeting));
    // The prompt is shown once, and not while the app is already listening.
    app.meeting_changed(std::slice::from_ref(&meeting));
    assert_eq!(app.lock().meeting.as_ref(), Some(&meeting));

    app.meeting_start();
    wait_until("the stream", || app.lock().live.connected);
    {
        let st = app.lock();
        assert!(st.meeting.is_none());
        assert_eq!(st.screen, Screen::Interview);
        assert!(st.live.by_meeting);
    }

    app.meeting_changed(&[]);
    assert!(app.lock().meeting_ended);
    app.meeting_keep_listening();
    assert!(!app.lock().meeting_ended);
    assert!(app.lock().live.active);
    app.shutdown();
    assert!(!app.lock().live.active);
}

#[test]
fn automatic_answers_can_be_switched_off() {
    let platform = Fake::new();
    platform.reply(Reply::Chunks(vec!["never asked"]));
    let app = app_with_keys(&platform);
    app.lock().settings.auto_ai = false;
    app.start_live(false);
    wait_until("the stream", || app.lock().live.connected);

    platform.say("how do you reverse a linked list");
    // Long enough for the question to have been due.
    thread::sleep(Duration::from_millis(1_500));
    let st = app.lock();
    assert!(st.pages.is_empty());
    assert!(platform.requests().is_empty());
    assert_eq!(st.transcript.len(), 1);
    drop(st);
    app.shutdown();
}

#[test]
fn a_shortcut_that_is_not_a_shortcut_or_is_taken_is_refused() {
    let platform = Fake::new();
    let app = App::new(Arc::new(platform.clone()));

    // No modifier: a bare key would be taken from every window.
    assert!(!app.set_shortcut(Action::Solve, "F5"));
    assert_eq!(
        app.lock().error.as_deref(),
        Some("\"F5\" is not a shortcut — use a modifier and a key, such as Ctrl + Alt + E.")
    );
    assert!(!app.set_shortcut(Action::Solve, "CommandOrControl+"));
    assert!(app.lock().error.is_some());
    assert_eq!(
        app.lock().shortcuts.get(Action::Solve),
        "CommandOrControl+Return"
    );
    assert!(platform.registered().is_empty());

    // The combination of another action, however it is written.
    assert!(!app.set_shortcut(Action::Solve, "ctrl+e"));
    assert_eq!(
        app.lock().error.as_deref(),
        Some("\"ctrl + e\" is already used by \"Screenshot\" — pick a different combo.")
    );
    assert_eq!(
        app.lock().shortcuts.get(Action::Solve),
        "CommandOrControl+Return"
    );
    assert!(platform.registered().is_empty());

    // A combination of its own is taken, and the complaint goes with it.
    assert!(app.set_shortcut(Action::Solve, " CommandOrControl+Alt+E "));
    assert_eq!(
        app.lock().shortcuts.get(Action::Solve),
        "CommandOrControl+Alt+E"
    );
    assert_eq!(platform.registered().len(), 1);
    assert_eq!(app.lock().error, None);

    // An error that is not about a shortcut is left alone.
    app.lock().error = Some(String::from("No API key for groq."));
    assert!(app.set_shortcut(Action::Solve, "CommandOrControl+Alt+F"));
    assert_eq!(app.lock().error.as_deref(), Some("No API key for groq."));
}

#[test]
fn a_shortcut_another_program_holds_is_kept_and_named() {
    let platform = Fake::new();
    let app = App::new(Arc::new(platform.clone()));
    platform.hold(&[Action::Solve]);

    assert!(app.set_shortcut(Action::Solve, "CommandOrControl+Alt+E"));
    {
        let st = app.lock();
        assert_eq!(st.shortcuts.get(Action::Solve), "CommandOrControl+Alt+E");
        assert_eq!(st.hotkey_conflicts, vec![String::from("Ask AI")]);
        assert_eq!(
            st.error.as_deref(),
            Some("\"Ctrl + Alt + E\" couldn't be registered (already in use by another app?)")
        );
    }

    // The keys are free again: the binding is registered, and nothing is
    // said about it any more.
    platform.hold(&[]);
    app.reset_shortcuts();
    assert!(app.lock().hotkey_conflicts.is_empty());
    assert_eq!(app.lock().error, None);
    assert_eq!(
        app.lock().shortcuts.get(Action::Solve),
        "CommandOrControl+Return"
    );
}

#[test]
fn the_saved_shortcuts_are_registered_when_the_interface_asks() {
    let platform = Fake::new();
    let app = App::new(Arc::new(platform.clone()));
    app.set_shortcut(Action::ToggleVisibility, "CommandOrControl+Alt+B");
    platform.hold(&[Action::StartOver]);
    let before = platform.registered().len();

    app.start_shortcuts();
    let registered = platform.registered();
    assert_eq!(registered.len(), before + 1);
    assert_eq!(
        registered[before].get(Action::ToggleVisibility),
        "CommandOrControl+Alt+B"
    );
    assert_eq!(
        app.lock().hotkey_conflicts,
        vec![String::from("Start Over")]
    );
    app.clear_conflicts();
    assert!(app.lock().hotkey_conflicts.is_empty());
}

#[test]
fn turning_the_pages_shows_another_answer() {
    let platform = Fake::new();
    let app = App::new(Arc::new(platform.clone()));
    // Nothing to turn.
    app.turn_page(PageTurn::Next);
    assert_eq!(app.lock().page_index, 0);

    {
        let mut st = app.lock();
        for id in ["a", "b", "c"] {
            st.pages.push(Page {
                id: id.to_string(),
                kind: Kind::Live,
                question: id.to_string(),
                answer: String::new(),
                streaming: false,
                pending: false,
                latency: None,
                detected_at: 0,
            });
        }
        st.page_index = 2;
    }
    let shown = |app: &App| app.lock().page().map(|page| page.id.clone());

    app.turn_page(PageTurn::Prev);
    assert_eq!(shown(&app).as_deref(), Some("b"));
    app.turn_page(PageTurn::Prev);
    app.turn_page(PageTurn::Prev);
    assert_eq!(shown(&app).as_deref(), Some("a"));
    app.turn_page(PageTurn::Next);
    assert_eq!(shown(&app).as_deref(), Some("b"));
    app.turn_page(PageTurn::Next);
    app.turn_page(PageTurn::Next);
    assert_eq!(shown(&app).as_deref(), Some("c"));
    app.turn_page(PageTurn::Prev);
    app.turn_page(PageTurn::Newest);
    assert_eq!(shown(&app).as_deref(), Some("c"));
}

#[test]
fn a_resume_field_is_changed_and_an_empty_resume_is_not_made() {
    let platform = Fake::new();
    let app = App::new(Arc::new(platform.clone()));
    assert!(!app.set_profile_field("fullName", ""));
    assert!(app.lock().profile.is_none());
    assert!(!app.set_profile_field("unknown", "x"));
    assert!(app.lock().profile.is_none());

    assert!(app.set_profile_field("fullName", "Ada"));
    assert!(app.set_profile_field("skills", "Rust"));
    {
        let st = app.lock();
        let profile = st.profile.as_ref().expect("a resume");
        assert_eq!(profile.full_name, "Ada");
        assert_eq!(profile.skills, "Rust");
    }
    app.save();
    let again = App::new(Arc::new(platform.clone()));
    assert_eq!(
        again
            .lock()
            .profile
            .as_ref()
            .map(|profile| profile.full_name.clone()),
        Some(String::from("Ada"))
    );
}

#[test]
fn ending_a_meeting_saves_the_call_and_goes_home() {
    let platform = Fake::new();
    let app = app_with_keys(&platform);
    let meeting = MeetingApp {
        id: String::from("zoom"),
        name: String::from("Zoom"),
        process: String::from("Zoom.exe"),
        title: String::from("Zoom Meeting"),
    };
    app.meeting_changed(std::slice::from_ref(&meeting));
    app.meeting_start();
    wait_until("the stream", || app.lock().live.connected);
    {
        let mut st = app.lock();
        st.settings_open = true;
        st.transcript.push(segment(0.0, "what is a closure"));
    }
    app.meeting_changed(&[]);
    assert!(app.lock().meeting_ended);

    app.meeting_end();
    {
        let st = app.lock();
        assert!(!st.meeting_ended);
        assert_eq!(st.screen, Screen::Home);
        assert!(!st.settings_open);
        assert!(!st.live.active);
        assert_eq!(st.history.len(), 1);
        assert!(st.transcript.is_empty());
    }
    app.shutdown();
}

// --- The resume import -----------------------------------------------------

/// A text file the reader accepts: more than 120 non-space characters.
fn resume_bytes() -> Vec<u8> {
    let text = "Ada Lovelace\nSoftware engineer in London. \
        Analytical engine notes, mathematical modelling, and ten years of \
        building systems in Rust, Python and TypeScript for research teams.";
    assert!(text.chars().filter(|c| !c.is_whitespace()).count() >= 120);
    text.as_bytes().to_vec()
}

#[test]
fn a_resume_file_is_read_analyzed_and_fills_the_profile() {
    let platform = Fake::new();
    platform.reply(Reply::Chunks(vec![
        r#"{"fullName":"Ada Lovelace","email":"ada@example.com","skills":"Rust, testing"}"#,
    ]));
    let app = app_with_keys(&platform);
    app.start_resume_import(
        resume_bytes(),
        String::from("resume.txt"),
        String::from("text/plain"),
    );
    wait_until("the import to finish", || {
        matches!(app.lock().resume_import, ResumeImport::Done { .. })
    });
    let st = app.lock();
    match &st.resume_import {
        ResumeImport::Done {
            file_name,
            provider,
        } => {
            assert_eq!(file_name, "resume.txt");
            assert!(!provider.is_empty(), "the card names the provider");
        }
        other => panic!("expected Done, got {other:?}"),
    }
    let profile = st.profile.as_ref().expect("the profile was filled");
    assert_eq!(profile.field("fullName"), "Ada Lovelace");
    assert_eq!(profile.field("email"), "ada@example.com");
    assert!(st.profile_auto_filled.iter().any(|key| key == "fullName"));
    drop(st);
    app.shutdown();
}

#[test]
fn cancel_stops_the_analysis_and_puts_the_card_back_to_idle() {
    let platform = Fake::new();
    platform.reply(Reply::Hang);
    let app = app_with_keys(&platform);
    app.start_resume_import(
        resume_bytes(),
        String::from("resume.txt"),
        String::from("text/plain"),
    );
    wait_until("the analysis to begin", || {
        matches!(
            &app.lock().resume_import,
            ResumeImport::Working { step: ImportStep::Analyzing, provider, .. } if !provider.is_empty()
        )
    });
    app.cancel_resume_import();
    assert!(matches!(app.lock().resume_import, ResumeImport::Idle));
    // Whatever the stopped request does next, it writes nothing.
    thread::sleep(Duration::from_millis(80));
    assert!(matches!(app.lock().resume_import, ResumeImport::Idle));
    assert!(app.lock().profile.is_none());
    app.shutdown();
}

#[test]
fn a_failed_analysis_can_be_run_again() {
    let platform = Fake::new();
    platform.reply(Reply::Body {
        status: 500,
        body: String::from(r#"{"error":{"message":"boom"}}"#),
    });
    let app = app_with_keys(&platform);
    app.start_resume_import(
        resume_bytes(),
        String::from("resume.txt"),
        String::from("text/plain"),
    );
    wait_until("the failure", || {
        matches!(app.lock().resume_import, ResumeImport::Error { .. })
    });
    {
        let st = app.lock();
        match &st.resume_import {
            ResumeImport::Error {
                file_name,
                code,
                retryable,
                ..
            } => {
                assert_eq!(file_name, "resume.txt");
                assert_eq!(code, "ai_failed");
                assert!(retryable, "a provider failure is worth another go");
            }
            other => panic!("expected Error, got {other:?}"),
        }
        assert!(st.profile.is_none());
    }
    // "Try again" runs the same file; this time the provider answers.
    platform.reply(Reply::Chunks(vec![r#"{"fullName":"Ada Lovelace"}"#]));
    app.retry_resume_import();
    wait_until("the retry to finish", || {
        matches!(app.lock().resume_import, ResumeImport::Done { .. })
    });
    assert_eq!(
        app.lock().profile.as_ref().map(|p| p.field("fullName")),
        Some("Ada Lovelace")
    );
    app.shutdown();
}

#[test]
fn an_empty_file_is_reported_without_a_request() {
    let platform = Fake::new();
    let app = app_with_keys(&platform);
    app.start_resume_import(
        Vec::new(),
        String::from("resume.txt"),
        String::from("text/plain"),
    );
    wait_until("the error", || {
        matches!(app.lock().resume_import, ResumeImport::Error { .. })
    });
    let st = app.lock();
    match &st.resume_import {
        ResumeImport::Error {
            code,
            message,
            retryable,
            ..
        } => {
            assert_eq!(code, "empty");
            assert!(!retryable, "the user must pick another file");
            assert!(!message.is_empty());
        }
        other => panic!("expected Error, got {other:?}"),
    }
    assert!(platform.requests().is_empty(), "nothing was sent");
    drop(st);
    app.shutdown();
}

#[test]
fn a_new_file_takes_over_from_the_run_going() {
    let platform = Fake::new();
    // The first run hangs on the provider; the second gets an answer.
    platform.reply(Reply::Hang);
    platform.reply(Reply::Chunks(vec![r#"{"fullName":"Grace Hopper"}"#]));
    let app = app_with_keys(&platform);
    app.start_resume_import(
        resume_bytes(),
        String::from("first.txt"),
        String::from("text/plain"),
    );
    wait_until("the first analysis to begin", || {
        matches!(
            &app.lock().resume_import,
            ResumeImport::Working {
                step: ImportStep::Analyzing,
                ..
            }
        )
    });
    app.start_resume_import(
        resume_bytes(),
        String::from("second.txt"),
        String::from("text/plain"),
    );
    wait_until("the second import to finish", || {
        matches!(
            &app.lock().resume_import,
            ResumeImport::Done { file_name, .. } if file_name == "second.txt"
        )
    });
    // The first run's late result is ignored: the card still shows the file that won.
    thread::sleep(Duration::from_millis(80));
    let st = app.lock();
    assert!(
        matches!(&st.resume_import, ResumeImport::Done { file_name, .. } if file_name == "second.txt"),
        "{:?}",
        st.resume_import
    );
    assert_eq!(
        st.profile.as_ref().map(|p| p.field("fullName")),
        Some("Grace Hopper")
    );
    drop(st);
    app.shutdown();
}

// --- Chat attachments ------------------------------------------------------

#[test]
fn a_text_file_attaches_and_goes_with_the_next_message() {
    let platform = Fake::new();
    platform.reply(Reply::Chunks(vec!["It is about a migration."]));
    let app = app_with_keys(&platform);
    app.attach_file(
        resume_bytes(),
        String::from("notes.txt"),
        String::from("text/plain"),
    );
    {
        let st = app.lock();
        assert_eq!(st.attachments.len(), 1);
        assert_eq!(st.attachments[0].name, "notes.txt");
        assert!(st.attachment_error.is_none());
    }
    app.chat_send("");
    wait_until("the reply", || !app.lock().chat_streaming);
    // The question was only the attachment, so the prompt says so.
    let request = platform.requests().swap_remove(0);
    let body = String::from_utf8_lossy(&request.body).to_string();
    assert!(body.contains("Summarise the attached file."), "{body}");
    assert!(body.contains("ATTACHED FILE: notes.txt"), "{body}");
    let st = app.lock();
    // The chip is on the message, and the list is empty for the next one.
    assert_eq!(st.chat[0].files.len(), 1);
    assert!(
        st.chat[0].files[0].starts_with("notes.txt"),
        "{:?}",
        st.chat[0].files
    );
    assert!(
        st.chat[0].files[0].contains('\u{b7}'),
        "{:?}",
        st.chat[0].files
    );
    assert!(st.attachments.is_empty());
    drop(st);
    app.shutdown();
}

#[test]
fn a_file_that_cannot_be_read_says_why_and_stays_off_the_list() {
    let platform = Fake::new();
    let app = app_with_keys(&platform);
    app.attach_file(
        Vec::new(),
        String::from("empty.txt"),
        String::from("text/plain"),
    );
    {
        let st = app.lock();
        assert!(st.attachments.is_empty());
        assert_eq!(st.attachment_error.as_deref(), Some("That file is empty."));
    }
    // Three more read fine; the fourth is over the limit.
    for index in 0..3 {
        app.attach_file(
            resume_bytes(),
            format!("file{index}.txt"),
            String::from("text/plain"),
        );
    }
    app.attach_file(
        resume_bytes(),
        String::from("fourth.txt"),
        String::from("text/plain"),
    );
    let st = app.lock();
    assert_eq!(st.attachments.len(), 3);
    assert_eq!(
        st.attachment_error.as_deref(),
        Some("Up to 3 files can be attached to one message.")
    );
    drop(st);
    app.shutdown();
}

#[test]
fn a_waiting_file_can_be_taken_off() {
    let platform = Fake::new();
    let app = app_with_keys(&platform);
    app.attach_file(
        resume_bytes(),
        String::from("notes.txt"),
        String::from("text/plain"),
    );
    let id = app.lock().attachments[0].id.clone();
    app.remove_attachment(&id);
    assert!(app.lock().attachments.is_empty());
    app.shutdown();
}

#[test]
fn undo_puts_the_profile_back_before_the_import() {
    let platform = Fake::new();
    let app = app_with_keys(&platform);
    {
        let mut st = app.lock();
        let mut profile = cloakiq_core::store::CandidateProfile::default();
        profile.set_field("fullName", "Typed By Hand");
        st.profile = Some(profile);
    }
    platform.reply(Reply::Chunks(vec![
        r#"{"fullName":"Ada Lovelace","skills":"Rust"}"#,
    ]));
    app.start_resume_import(
        resume_bytes(),
        String::from("resume.txt"),
        String::from("text/plain"),
    );
    wait_until("the import to finish", || {
        matches!(app.lock().resume_import, ResumeImport::Done { .. })
    });
    assert_eq!(
        app.lock().profile.as_ref().map(|p| p.field("fullName")),
        Some("Ada Lovelace")
    );
    app.resume_undo();
    {
        let st = app.lock();
        assert_eq!(
            st.profile.as_ref().map(|p| p.field("fullName")),
            Some("Typed By Hand")
        );
        assert!(st.profile_auto_filled.is_empty());
        assert!(matches!(st.resume_import, ResumeImport::Idle));
    }
    app.shutdown();
}

#[test]
fn remove_clears_only_what_the_resume_filled() {
    let platform = Fake::new();
    let app = app_with_keys(&platform);
    {
        let mut st = app.lock();
        let mut profile = cloakiq_core::store::CandidateProfile::default();
        profile.set_field("fullName", "Typed By Hand");
        st.profile = Some(profile);
    }
    platform.reply(Reply::Chunks(vec![
        r#"{"fullName":"Ada Lovelace","skills":"Rust"}"#,
    ]));
    app.start_resume_import(
        resume_bytes(),
        String::from("resume.txt"),
        String::from("text/plain"),
    );
    wait_until("the import to finish", || {
        matches!(app.lock().resume_import, ResumeImport::Done { .. })
    });
    app.resume_remove();
    {
        let st = app.lock();
        let profile = st.profile.as_ref().expect("the profile stays");
        // Exactly what the resume filled is cleared — the typed value the
        // import overwrote comes back with Undo, as in the Electron card.
        assert_eq!(profile.field("fullName"), "");
        assert_eq!(profile.field("skills"), "");
        assert!(st.profile_auto_filled.is_empty());
        assert_eq!(st.notice.as_deref(), Some("Resume details removed."));
    }
    app.shutdown();
}

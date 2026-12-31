//! What the app knows and shows.
//!
//! Everything the interface draws is in [`State`], behind one lock. The
//! workers (the speech stream, the answers, the meeting detector, the
//! shortcuts) change it; the interface reads it. Nothing in here knows about
//! windows or about Windows.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use cloakiq_core::catalog::Provider;
use cloakiq_core::detector::{Context, Verdict};
use cloakiq_core::meetings::MeetingApp;
use cloakiq_core::provider::Message;
use cloakiq_core::shortcuts::Shortcuts;
use cloakiq_core::store::{
    CandidateProfile, Data, InterviewSession, LatencyRecord, Mode, QAPair, Settings, Solution,
    TranscriptSegment, WindowSize,
};

/// Milliseconds since the Unix epoch, as `Date.now()` gives them.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

/// The same, as the records store it.
pub fn now_f64() -> f64 {
    now_ms() as f64
}

/// An identifier nothing else has: the moment it was made and a counter,
/// mixed so that two made in the same millisecond still differ.
pub fn new_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut mixed = (now_ms() ^ (count.wrapping_mul(0x9E37_79B9_7F4A_7C15))).wrapping_add(count);
    mixed ^= mixed >> 29;
    mixed = mixed.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    mixed ^= mixed >> 32;
    format!("{mixed:016x}-{count:x}")
}

/// Which screen the window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Screen {
    #[default]
    Home,
    InterviewSetup,
    ApiSetup,
    AudioSetup,
    Interview,
    History,
}

impl Screen {
    pub fn name(self) -> &'static str {
        match self {
            Screen::Home => "home",
            Screen::InterviewSetup => "interview-setup",
            Screen::ApiSetup => "api-setup",
            Screen::AudioSetup => "audio-setup",
            Screen::Interview => "interview",
            Screen::History => "history",
        }
    }

    pub fn from_name(name: &str) -> Option<Screen> {
        [
            Screen::Home,
            Screen::InterviewSetup,
            Screen::ApiSetup,
            Screen::AudioSetup,
            Screen::Interview,
            Screen::History,
        ]
        .into_iter()
        .find(|screen| screen.name() == name)
    }
}

/// Which answer is put on screen when the user turns the pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageTurn {
    /// The answer before the one on screen.
    Prev,
    /// The answer after the one on screen.
    Next,
    /// The newest answer.
    Newest,
}

/// Which panel of the interview screen is in front.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    /// The transcript and the answers.
    #[default]
    Answers,
    /// The chat.
    Chat,
}

/// What an answer is for. It decides the prompt, the length and whether the
/// answer may be hedged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Something the interviewer said.
    Live,
    /// What is on the screen.
    Screen,
    /// Something the user typed under an answer.
    FollowUp,
    /// A message in the chat.
    Chat,
}

impl Kind {
    /// The name the latency record stores it under.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Live => "live",
            Kind::Screen => "screen",
            Kind::FollowUp => "follow-up",
            Kind::Chat => "chat",
        }
    }

    /// The name the history stores it under.
    pub fn feature(self) -> &'static str {
        match self {
            Kind::Live => "ai-answer",
            Kind::Screen => "screen",
            Kind::FollowUp => "follow-up",
            Kind::Chat => "chat",
        }
    }

    /// Live and screen answers may be hedged; chat and follow-ups never are.
    pub fn hedged(self) -> bool {
        matches!(self, Kind::Live | Kind::Screen)
    }
}

/// One answer of the session. The pages are kept in order, oldest first;
/// `page_index` in [`State`] is the one on screen.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub id: String,
    pub kind: Kind,
    pub question: String,
    pub answer: String,
    /// The answer is still being written, or is being formed.
    pub streaming: bool,
    /// The question is still being formed: no answer has been asked for.
    pub pending: bool,
    pub latency: Option<LatencyRecord>,
    pub detected_at: u64,
}

/// One message of the chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessage {
    pub from_user: bool,
    pub text: String,
    /// The files the message was sent with, as the chips show them:
    /// "name · size" each. Empty for a reply.
    pub files: Vec<String>,
}

/// What the resume import is doing, the state machine of the resume card.
///
/// It follows `useResumeImport` of the Electron app: a file starts a run,
/// Cancel puts it back to idle, and a failure can be run again when it says
/// it is retryable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResumeImport {
    /// Nothing is running.
    Idle,
    /// A file is being read, then analyzed, then the profile is filled.
    Working {
        step: ImportStep,
        file_name: String,
        /// The file's size in bytes, as the card shows it.
        file_size: usize,
        /// The provider the analysis is on, once it is known.
        provider: String,
        /// The sub-status, such as "Reading page 2 of 3".
        note: String,
    },
    /// The profile was filled with what the file held.
    Done { file_name: String, provider: String },
    /// The file could not be read, or the provider failed. The same file
    /// can be run again only when `retryable` says so.
    Error {
        file_name: String,
        /// The code as the Electron app names it, such as "empty".
        code: String,
        message: String,
        retryable: bool,
    },
}

/// Which part of the import is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportStep {
    /// The bytes are being read on the device.
    Reading,
    /// The provider is being asked.
    Analyzing,
    /// The profile has the values; the card is about to show them.
    Filling,
}

/// What listening is doing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Live {
    /// The app is listening, or trying to.
    pub active: bool,
    /// The stream to the speech engine is open.
    pub connected: bool,
    /// The connection dropped and a retry is on its way.
    pub reconnecting: bool,
    /// Something the user should act on, such as silence on the capture.
    pub warning: Option<String>,
    /// The words on screen: what is final, then what is still being spoken.
    pub text: String,
    pub partial: String,
    pub final_text: String,
    /// The engine's confidence in the words of the current utterance.
    pub confidence: Option<f32>,
    pub started_at: u64,
    /// Listening was started from the meeting prompt.
    pub by_meeting: bool,
}

/// The call being tracked: what it has produced so far, so that it can be
/// saved to the history when it ends.
#[derive(Debug, Clone, Default)]
pub struct Call {
    pub started_at: u64,
    pub features: BTreeSet<String>,
    pub qa: Vec<QAPair>,
    /// The last exchanges, as the next answer is given them.
    pub messages: Vec<Message>,
}

/// What a key test found, as the setup screen shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyTestState {
    pub testing: bool,
    pub ok: bool,
    pub message: String,
}

/// The TinyASR model download in flight, as the setup and settings
/// screens show it: how much has come down, and how it ended.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TinyAsrDownload {
    /// Gzipped bytes received in the file currently fetched.
    pub received: u64,
    /// The download thread finished (successfully or not).
    pub done: bool,
    /// Why it stopped, when it did not finish cleanly.
    pub error: Option<String>,
}

/// How the notes of the last call are doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NotesStatus {
    #[default]
    Idle,
    Generating,
    Ready,
    /// The call was too short, or there is no key to write them with.
    Skipped,
    Failed,
}

/// The notes written from a call's transcript.
#[derive(Debug, Clone, Default)]
pub struct Notes {
    pub status: NotesStatus,
    pub text: String,
    pub error: String,
    /// The history entry the notes belong to.
    pub timestamp: Option<u64>,
    pub transcript: Vec<TranscriptSegment>,
    pub mode: Mode,
}

/// One line of the detector's log, for the settings screen.
#[derive(Debug, Clone, PartialEq)]
pub struct DetectorEntry {
    pub at: u64,
    pub text: String,
    pub verdict: Verdict,
    pub context: Context,
    /// The user sent this by hand, whatever the detector thought.
    pub manual: bool,
}

/// How many lines of the detector's log are kept.
pub const DETECTOR_LOG_LIMIT: usize = 100;

/// Everything the app knows.
#[derive(Debug, Clone)]
pub struct State {
    pub screen: Screen,
    pub tab: Tab,
    /// The settings panel is open in place of the transcript and the answer.
    pub settings_open: bool,
    pub settings: Settings,
    pub shortcuts: Shortcuts,
    pub history: Vec<Solution>,
    pub window_size: Option<WindowSize>,
    /// The resume the user saved.
    pub profile: Option<CandidateProfile>,
    /// The fields the last import filled, so a later import knows which
    /// values are the resume's and not the user's own.
    pub profile_auto_filled: Vec<String>,
    /// The resume import: reading the file, analyzing it, filling the
    /// profile — with the Cancel and Try again the card shows.
    pub resume_import: ResumeImport,
    /// What the profile was before the last few imports, so Undo can
    /// put it back. Six deep, as the Electron app keeps it.
    pub profile_undo: Vec<CandidateProfile>,
    /// What the user set up for the session that is running.
    pub interview: InterviewSession,
    /// The entry of the history the history screen is showing.
    pub history_selected: Option<String>,

    pub pages: Vec<Page>,
    pub page_index: usize,
    /// The page that shows a question while it is still being formed.
    pub pending: Option<String>,
    pub chat: Vec<ChatMessage>,
    pub chat_streaming: bool,
    /// The files waiting to go with the next chat message.
    pub attachments: Vec<cloakiq_core::attachments::Attachment>,
    /// Why a file could not be attached, as the chat shows it.
    pub attachment_error: Option<String>,
    /// An answer is being written.
    pub streaming: bool,
    /// The moment the user last scrolled, typed or clicked.
    pub last_interaction: u64,

    pub live: Live,
    pub transcript: Vec<TranscriptSegment>,
    /// Screenshots that have been taken and not sent yet.
    pub shots: Vec<String>,

    /// What went wrong, as the user is told.
    pub error: Option<String>,
    /// The provider switch of the answer being written, for as long as it
    /// is shown.
    pub notice: Option<String>,
    pub notice_until: u64,
    /// The meeting app that is in a call, when the user has not answered
    /// the prompt yet.
    pub meeting: Option<MeetingApp>,
    /// The meeting ended while the app was listening to it.
    pub meeting_ended: bool,
    /// The shortcuts another program holds.
    pub hotkey_conflicts: Vec<String>,
    pub key_tests: BTreeMap<String, KeyTestState>,
    /// The TinyASR model download in flight, if any.
    pub tinyasr_download: Option<TinyAsrDownload>,
    pub notes: Notes,
    pub detector_log: Vec<DetectorEntry>,
    /// Where the transcript was saved, or why it was not.
    pub export_path: Option<String>,
    pub export_error: Option<String>,
    /// Why the store could not be read or written.
    pub store_error: Option<String>,
    /// What the audio test heard.
    pub audio_test: Option<String>,
    /// What importing from the Electron app did.
    pub import_status: Option<String>,

    pub call: Call,
}

/// A session nothing has been set up for.
pub fn empty_session() -> InterviewSession {
    InterviewSession {
        mode: Mode::Interview,
        company_name: String::new(),
        position: String::new(),
        language: String::new(),
        description: String::new(),
        profile: None,
    }
}

impl Default for State {
    fn default() -> State {
        State {
            screen: Screen::Home,
            tab: Tab::Answers,
            settings_open: false,
            settings: Settings::default(),
            shortcuts: Shortcuts::default(),
            history: Vec::new(),
            window_size: None,
            profile: None,
            profile_auto_filled: Vec::new(),
            resume_import: ResumeImport::Idle,
            profile_undo: Vec::new(),
            interview: empty_session(),
            history_selected: None,
            pages: Vec::new(),
            page_index: 0,
            pending: None,
            chat: Vec::new(),
            chat_streaming: false,
            attachments: Vec::new(),
            attachment_error: None,
            streaming: false,
            last_interaction: 0,
            live: Live::default(),
            transcript: Vec::new(),
            shots: Vec::new(),
            error: None,
            notice: None,
            notice_until: 0,
            meeting: None,
            meeting_ended: false,
            hotkey_conflicts: Vec::new(),
            key_tests: BTreeMap::new(),
            tinyasr_download: None,
            notes: Notes::default(),
            detector_log: Vec::new(),
            export_path: None,
            export_error: None,
            store_error: None,
            audio_test: None,
            import_status: None,
            call: Call::default(),
        }
    }
}

impl State {
    /// The state a new installation starts with.
    pub fn new() -> State {
        State {
            last_interaction: now_ms(),
            call: Call {
                started_at: now_ms(),
                ..Call::default()
            },
            ..State::default()
        }
    }

    /// Takes what was read from a store.
    pub fn adopt(&mut self, data: Data) {
        let Data {
            settings,
            history,
            saved_profile,
            shortcuts,
            window_size,
        } = data;
        let mut settings = settings;
        settings.normalize();
        self.settings = settings;
        self.history = history;
        self.profile = saved_profile;
        self.shortcuts = shortcuts;
        self.window_size = window_size;
        // A resume that was saved is the resume the next session starts with.
        if let Some(profile) = &self.profile {
            self.interview.profile = Some(profile.clone());
        }
    }

    /// What a store is written from.
    pub fn data(&self) -> Data {
        Data {
            settings: self.settings.clone(),
            history: self.history.clone(),
            saved_profile: self.profile.clone(),
            shortcuts: self.shortcuts.clone(),
            window_size: self.window_size,
        }
    }

    /// How many of the seven AI providers have a key.
    pub fn configured_providers(&self) -> usize {
        Provider::ALL
            .into_iter()
            .filter(|provider| !self.settings.api_key(*provider).trim().is_empty())
            .count()
    }

    /// The speech engine has a key.
    /// Whether listening can start: a Deepgram key for the cloud
    /// engine, or the downloaded model (`tinyasr_ready`) for the
    /// on-device one.
    pub fn speech_ready(&self, tinyasr_ready: bool) -> bool {
        if self.settings.transcription_engine == "tinyasr" {
            tinyasr_ready
        } else {
            !self.settings.deepgram_api_key.trim().is_empty()
        }
    }

    /// The page on screen.
    pub fn page(&self) -> Option<&Page> {
        self.pages.get(self.page_index)
    }

    /// The page with this identifier.
    pub fn page_mut(&mut self, id: &str) -> Option<&mut Page> {
        self.pages.iter_mut().find(|page| page.id == id)
    }

    /// What the answer panel says it is doing.
    pub fn status(&self) -> &'static str {
        let page = self.page();
        if page.is_some_and(|page| page.streaming && !page.pending) {
            "answering"
        } else if page.is_some_and(|page| page.pending) {
            "forming"
        } else if self.live.active {
            "listening"
        } else if !self.pages.is_empty() {
            "done"
        } else {
            "ready"
        }
    }

    /// How many answers arrived after the one on screen.
    pub fn newer(&self) -> usize {
        self.pages.len().saturating_sub(1 + self.page_index)
    }

    /// Whether a new automatic answer may take the view: the setting is on,
    /// the user is on the newest page, and they have not touched anything
    /// for two seconds.
    pub fn may_auto_jump(&self, on_newest: bool) -> bool {
        /// How long the user must have been idle, in milliseconds.
        const IDLE_MS: u64 = 2_000;
        self.settings.auto_jump_answers
            && !self.settings_open
            && on_newest
            && now_ms().saturating_sub(self.last_interaction) >= IDLE_MS
    }
}

/// `"0.9 s"`: one decimal under ten seconds, whole seconds above.
pub fn format_seconds(ms: Option<f64>) -> String {
    match ms {
        Some(ms) if ms.is_finite() => {
            let seconds = ms / 1000.0;
            if seconds < 10.0 {
                format!("{seconds:.1} s")
            } else {
                format!("{} s", seconds.round())
            }
        }
        _ => String::from("—"),
    }
}

/// `"gpt-oss-20b"` from `"openai/gpt-oss-20b"`: a model without its prefix.
pub fn short_model(model: &str) -> &str {
    model.rsplit('/').next().unwrap_or(model)
}

/// The line under an answer: `"0.8 s to first word · groq · gpt-oss-20b"`.
pub fn latency_footer(record: Option<&LatencyRecord>) -> String {
    let Some(record) = record else {
        return String::new();
    };
    let mut parts = vec![format!(
        "{} to first word",
        format_seconds(record.first_token_ms)
    )];
    if !record.provider.is_empty() {
        parts.push(record.provider.clone());
    }
    let model = short_model(&record.model);
    if !model.is_empty() {
        parts.push(model.to_string());
    }
    parts.join(" · ")
}

/// `"mm:ss"` for a call that has been running since `started_at`.
pub fn elapsed(started_at: u64, now: u64) -> String {
    let seconds = now.saturating_sub(started_at) / 1000;
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_are_never_the_same() {
        let ids: BTreeSet<String> = (0..1_000).map(|_| new_id()).collect();
        assert_eq!(ids.len(), 1_000);
    }

    #[test]
    fn a_call_is_timed_from_the_start() {
        assert_eq!(elapsed(1_000, 1_000), "00:00");
        assert_eq!(elapsed(1_000, 62_000), "01:01");
        assert_eq!(elapsed(1_000, 3_601_000), "60:00");
        // A clock that went backwards does not produce a negative time.
        assert_eq!(elapsed(5_000, 1_000), "00:00");
    }

    #[test]
    fn seconds_are_written_as_the_electron_app_writes_them() {
        assert_eq!(format_seconds(Some(800.0)), "0.8 s");
        assert_eq!(format_seconds(Some(9_940.0)), "9.9 s");
        assert_eq!(format_seconds(Some(12_300.0)), "12 s");
        assert_eq!(format_seconds(None), "—");
        assert_eq!(format_seconds(Some(f64::NAN)), "—");
    }

    #[test]
    fn the_footer_names_the_provider_and_the_model() {
        let record = LatencyRecord {
            id: String::new(),
            kind: String::from("live"),
            detected_at: 0.0,
            request_at: 1_000.0,
            first_token_at: Some(1_800.0),
            done_at: Some(3_000.0),
            provider: String::from("groq"),
            model: String::from("openai/gpt-oss-20b"),
            fallback: false,
            reason: String::from("ok"),
            hedged: false,
            first_token_ms: Some(800.0),
            total_ms: Some(2_000.0),
            detect_to_request_ms: 0.0,
        };
        assert_eq!(
            latency_footer(Some(&record)),
            "0.8 s to first word · groq · gpt-oss-20b"
        );
        assert_eq!(latency_footer(None), "");
    }

    #[test]
    fn the_status_follows_the_page_and_the_call() {
        let mut state = State::new();
        assert_eq!(state.status(), "ready");
        state.live.active = true;
        assert_eq!(state.status(), "listening");
        state.pages.push(Page {
            id: String::from("a"),
            kind: Kind::Live,
            question: String::from("why"),
            answer: String::new(),
            streaming: true,
            pending: true,
            latency: None,
            detected_at: 0,
        });
        assert_eq!(state.status(), "forming");
        state.pages[0].pending = false;
        assert_eq!(state.status(), "answering");
        state.pages[0].streaming = false;
        // The answer is there, and the call is still being listened to.
        assert_eq!(state.status(), "listening");
        state.live.active = false;
        assert_eq!(state.status(), "done");
        assert_eq!(state.newer(), 0);
        state.page_index = 0;
        state.pages.push(state.pages[0].clone());
        assert_eq!(state.newer(), 1);
    }

    #[test]
    fn an_automatic_answer_waits_for_the_user() {
        let mut state = State::new();
        // The user touched nothing for more than two seconds.
        state.last_interaction = now_ms() - 2_001;
        assert!(state.may_auto_jump(true));
        assert!(!state.may_auto_jump(false));
        state.settings.auto_jump_answers = false;
        assert!(!state.may_auto_jump(true));
        state.settings.auto_jump_answers = true;
        state.last_interaction = now_ms();
        assert!(!state.may_auto_jump(true));
        state.last_interaction = now_ms() - 2_001;
        assert!(state.may_auto_jump(true));
        state.settings_open = true;
        assert!(!state.may_auto_jump(true));
    }
}

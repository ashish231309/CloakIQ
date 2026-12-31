//! The app: what the interface and the shortcuts ask for.
//!
//! [`App`] is a handle: every copy shares one state. The interface calls it
//! from the window's thread, the shortcuts call it from theirs, and it hands
//! everything that waits (a provider, the speech engine, a process listing)
//! to a thread of its own. What each of those does is in the module that
//! owns it: `answers`, `live`, `meetings`; what is written to disk is in
//! `persist`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use cloakiq_audio::Speech;
use cloakiq_core::ai::Health;
use cloakiq_core::catalog::Provider;
use cloakiq_core::export::{self, TranscriptExport};
use cloakiq_core::keys::{self, KeyStatus};
use cloakiq_core::notes;
use cloakiq_core::provider::{Cancel, ReasoningEffort};
use cloakiq_core::shortcuts::{format_accelerator, Accelerator, Action, Shortcuts};
use cloakiq_core::store::{
    self, CandidateProfile, InterviewSession, Mode, Settings, Solution, TranscriptSegment,
    WindowSize, HISTORY_LIMIT,
};

use crate::platform::Platform;
use crate::state::{
    new_id, now_ms, Call, KeyTestState, Notes, NotesStatus, PageTurn, Screen, State, Tab,
    TinyAsrDownload,
};

/// A lock that is taken even when the thread that held it panicked: one
/// panic must not stop the whole app.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs `work` on a named thread. A thread that cannot be started is
/// reported; the caller has nothing to wait for either way.
pub(crate) fn spawn(name: &str, work: impl FnOnce() + Send + 'static) {
    if let Err(error) = thread::Builder::new().name(name.to_string()).spawn(work) {
        eprintln!("[CloakIQ] {name} could not be started: {error}");
    }
}

/// The app.
#[derive(Clone)]
pub struct App {
    pub(crate) inner: Arc<Inner>,
}

/// What every handle shares.
pub(crate) struct Inner {
    pub(crate) platform: Arc<dyn Platform>,
    pub(crate) state: Mutex<State>,
    /// What the providers that failed with a status that will not fix itself
    /// are remembered for.
    pub(crate) health: Mutex<Health>,
    /// The answer being written, with the number that tells it from the ones
    /// that were stopped.
    pub(crate) current: Mutex<Option<(u64, Cancel)>>,
    /// The resume import running now, with the same pair.
    pub(crate) import_run: Mutex<Option<(u64, Cancel)>>,
    /// The number that tells one import run from the ones that were stopped.
    pub(crate) import_generation: AtomicU64,
    /// The file the last import was given, so "Try again" can run it again.
    pub(crate) import_last: Mutex<Option<crate::resume_import::ImportFile>>,
    /// The complaint the last shortcut left, so that a shortcut which is
    /// accepted can take it away and nothing else is taken away with it.
    pub(crate) shortcut_error: Mutex<Option<String>>,
    pub(crate) generation: AtomicU64,
    /// The speech stream, while the app is listening.
    pub(crate) speech: Mutex<Option<Speech>>,
    /// What the capture and the live loop watch for the end of listening.
    pub(crate) live_stop: Mutex<Option<Arc<AtomicBool>>>,
    /// Where a manual send is handed to the live loop.
    pub(crate) manual: Mutex<Option<Sender<String>>>,
    /// What the meeting detector watches for the end of the app.
    pub(crate) meetings_stop: Arc<AtomicBool>,
    pub(crate) meetings_started: AtomicBool,
    pub(crate) store_path: PathBuf,
    /// Stops the TinyASR model download in flight, if any.
    pub(crate) tinyasr_cancel: Mutex<Option<Cancel>>,
}

impl App {
    /// The app on this machine, with what was saved before.
    pub fn new(platform: Arc<dyn Platform>) -> App {
        let store_path = store::rust_store_path(&platform.app_data());
        let app = App {
            inner: Arc::new(Inner {
                platform,
                state: Mutex::new(State::new()),
                health: Mutex::new(Health::new()),
                current: Mutex::new(None),
                import_run: Mutex::new(None),
                import_generation: AtomicU64::new(0),
                import_last: Mutex::new(None),
                shortcut_error: Mutex::new(None),
                generation: AtomicU64::new(0),
                speech: Mutex::new(None),
                live_stop: Mutex::new(None),
                manual: Mutex::new(None),
                meetings_stop: Arc::new(AtomicBool::new(false)),
                meetings_started: AtomicBool::new(false),
                store_path,
                tinyasr_cancel: Mutex::new(None),
            }),
        };
        app.load();
        app
    }

    /// The state, for reading or changing. Hold it no longer than a
    /// statement or two: nothing slow is ever done under it.
    pub fn lock(&self) -> MutexGuard<'_, State> {
        lock(&self.inner.state)
    }

    /// The user scrolled, typed or clicked.
    pub fn touch(&self) {
        self.lock().last_interaction = now_ms();
    }

    /// Stops everything that runs in the background. The window is gone by
    /// the time this is called.
    pub fn shutdown(&self) {
        self.inner.meetings_stop.store(true, Ordering::SeqCst);
        self.stop_answer();
        self.cancel_resume_import();
        self.stop_live();
    }

    // --- Where the window is ------------------------------------------------

    /// Shows another screen. Leaving the interview ends the call: it is
    /// saved, its notes are written, and the next call starts clean.
    pub fn go(&self, screen: Screen) {
        let leaving = {
            let mut st = self.lock();
            let leaving = st.screen == Screen::Interview && screen != Screen::Interview;
            st.screen = screen;
            st.settings_open = false;
            st.last_interaction = now_ms();
            leaving
        };
        if leaving {
            self.finish_session(false);
        }
    }

    /// Opens or closes the settings panel of the interview screen.
    pub fn set_settings_open(&self, open: bool) {
        let mut st = self.lock();
        st.settings_open = open;
        st.last_interaction = now_ms();
    }

    /// Switches between the answers and the chat. An answer being written
    /// is stopped, and listening stops when the answers are left, so that
    /// two features never run at once.
    pub fn set_tab(&self, tab: Tab) {
        let stop_live = {
            let mut st = self.lock();
            let stop_live = tab != Tab::Answers && st.live.active;
            st.tab = tab;
            st.last_interaction = now_ms();
            stop_live
        };
        self.stop_answer();
        if stop_live {
            self.stop_live();
        }
    }

    pub fn clear_error(&self) {
        self.lock().error = None;
        *lock(&self.inner.shortcut_error) = None;
    }

    pub fn clear_notice(&self) {
        self.lock().notice = None;
    }

    /// Puts the banner about the shortcuts that are not active away.
    pub fn clear_conflicts(&self) {
        self.lock().hotkey_conflicts.clear();
    }

    /// Puts the banner about the store away. It comes back with the next
    /// attempt to write the store, if that fails too.
    pub fn clear_store_error(&self) {
        self.lock().store_error = None;
    }

    // --- Settings -----------------------------------------------------------

    /// Changes the settings without writing them to disk.
    pub fn update_settings(&self, change: impl FnOnce(&mut Settings)) {
        let mut st = self.lock();
        change(&mut st.settings);
        st.settings.normalize();
    }

    /// The provider and the model that answer.
    pub fn set_active(&self, provider: &str, model: &str) {
        {
            let mut st = self.lock();
            st.settings.active_provider = provider.to_string();
            st.settings.active_model = model.to_string();
            st.settings.normalize();
        }
        self.save();
    }

    /// Stores the key of a provider, or the speech engine's key.
    pub fn set_key(&self, id: &str, key: &str) {
        {
            let mut st = self.lock();
            if id == "deepgram" {
                st.settings.deepgram_api_key = key.trim().to_string();
            } else if let Some(provider) = Provider::from_name(id) {
                st.settings.set_api_key(provider, key.trim());
            } else {
                return;
            }
            st.key_tests.remove(id);
        }
        self.save();
    }

    /// Switches a provider off, or on again.
    pub fn toggle_provider(&self, id: &str) {
        {
            let mut st = self.lock();
            if st.settings.is_disabled(id) {
                st.settings.disabled_providers.retain(|name| name != id);
            } else if Provider::from_name(id).is_some() {
                st.settings.disabled_providers.push(id.to_string());
            }
        }
        self.save();
    }

    /// Tests a key with the cheapest request the provider has, on a thread
    /// of its own. The answer is shown next to the key.
    pub fn test_key(&self, id: String, key: String, model: Option<String>) {
        self.lock().key_tests.insert(
            id.clone(),
            KeyTestState {
                testing: true,
                ok: false,
                message: String::from("Testing…"),
            },
        );
        let app = self.clone();
        spawn("cloakiq-key-test", move || {
            let http = app.inner.platform.http();
            let result = keys::test_api_key(http.as_ref(), &id, &key, model.as_deref());
            app.lock().key_tests.insert(
                id,
                KeyTestState {
                    testing: false,
                    ok: result.status == KeyStatus::Valid,
                    message: result.message,
                },
            );
        });
    }

    /// The language the speech engine listens in. A running stream is
    /// reopened with it; nothing already transcribed is lost.
    pub fn set_language(&self, code: &str) {
        let code = code.trim();
        if self.lock().settings.transcription_engine == "tinyasr" {
            // The on-device recognizer takes one language from the
            // downloaded pack; a running session is reopened with it.
            let language = cloakiq_core::tinyasr::session_language(code);
            self.lock().settings.tinyasr_language = code.to_string();
            if let Some(speech) = lock(&self.inner.speech).as_ref() {
                speech.set_language(Some(language));
            }
            self.save();
            return;
        }
        let language = (!code.is_empty()).then(|| code.to_string());
        self.lock().settings.deepgram_language = code.to_string();
        if let Some(speech) = lock(&self.inner.speech).as_ref() {
            speech.set_language(language);
        }
        self.save();
    }

    /// Where the downloaded TinyASR models live.
    pub fn tinyasr_dir(&self) -> PathBuf {
        cloakiq_core::tinyasr::tinyasr_dir(
            &self.inner.platform.app_data().join(store::APP_DIRECTORY),
        )
    }

    /// The model pack the chosen TinyASR language needs.
    pub fn tinyasr_pack(&self) -> String {
        let language =
            cloakiq_core::tinyasr::session_language(&self.lock().settings.tinyasr_language);
        cloakiq_core::tinyasr::pack_for_language(&language)
            .unwrap_or("en-es-it-pt")
            .to_string()
    }

    /// Whether listening can start right now: a Deepgram key for the
    /// cloud engine, or the TinyASR model for the chosen language
    /// downloaded for the on-device one.
    pub fn speech_ready(&self) -> bool {
        let engine = self.lock().settings.transcription_engine.trim().to_string();
        if engine == "tinyasr" {
            cloakiq_core::tinyasr::is_ready(&self.tinyasr_dir(), &self.tinyasr_pack())
        } else {
            !self.lock().settings.deepgram_api_key.trim().is_empty()
        }
    }

    /// Whether the chosen TinyASR language has a pack at all (some
    /// Deepgram codes, like Nepali, have none).
    pub fn tinyasr_language_known(&self) -> bool {
        let language =
            cloakiq_core::tinyasr::session_language(&self.lock().settings.tinyasr_language);
        cloakiq_core::tinyasr::pack_for_language(&language).is_some()
    }

    /// Chooses the speech engine (`"deepgram"` or `"tinyasr"`). The
    /// engines use different transports, so switching while listening
    /// stops the stream; the choice is saved either way.
    pub fn set_speech_engine(&self, engine: &str) {
        let engine = engine.trim();
        if engine != "deepgram" && engine != "tinyasr" {
            return;
        }
        {
            let mut st = self.lock();
            if st.settings.transcription_engine == engine {
                return;
            }
            st.settings.transcription_engine = engine.to_string();
        }
        if lock(&self.inner.speech).is_some() {
            self.stop_live();
        }
        self.save();
    }

    /// Downloads the TinyASR model for the chosen language (and the
    /// voice-activity file, once), reporting progress in the state.
    /// A download already running is left alone.
    pub fn download_tinyasr_model(&self) {
        {
            let st = self.lock();
            if st.tinyasr_download.as_ref().is_some_and(|d| !d.done) {
                return;
            }
        }
        let dir = self.tinyasr_dir();
        let pack = self.tinyasr_pack();
        let cancel = Cancel::new();
        *lock(&self.inner.tinyasr_cancel) = Some(cancel.clone());
        self.lock().tinyasr_download = Some(TinyAsrDownload::default());
        let app = self.clone();
        spawn("cloakiq-tinyasr-download", move || {
            let http = app.inner.platform.http();
            let outcome = cloakiq_core::tinyasr::download_model(
                &*http,
                &dir,
                &pack,
                &cancel,
                &mut |received| {
                    if let Ok(mut state) = app.inner.state.lock() {
                        if let Some(download) = &mut state.tinyasr_download {
                            download.received = received;
                        }
                    }
                },
            );
            let (done, error) = match outcome {
                Ok(()) => (true, None),
                Err(message) => (false, Some(message)),
            };
            {
                let mut state = lock(&app.inner.state);
                if let Some(download) = &mut state.tinyasr_download {
                    download.done = done;
                    download.error = error;
                }
            }
            *lock(&app.inner.tinyasr_cancel) = None;
        });
    }

    /// Deletes every downloaded TinyASR model, freeing the space. A
    /// download in flight is stopped first.
    pub fn delete_tinyasr_model(&self) {
        if let Some(cancel) = lock(&self.inner.tinyasr_cancel).take() {
            cancel.cancel();
        }
        self.lock().tinyasr_download = None;
        let _ = cloakiq_core::tinyasr::delete_models(&self.tinyasr_dir());
    }

    /// Binds an action to another key and registers the new bindings at
    /// once. A combination that is not a shortcut, or that another action
    /// already has, is refused and said so in the state; nothing changes.
    /// A combination another program holds is kept, named among the
    /// shortcuts that are not active, and said so. The answer says whether
    /// the binding was changed.
    pub fn set_shortcut(&self, action: Action, accelerator: &str) -> bool {
        let accelerator = accelerator.trim();
        let Some(wanted) = Accelerator::parse(accelerator) else {
            self.settle_shortcut_error(Some(format!(
                "\"{}\" is not a shortcut — use a modifier and a key, such as Ctrl + Alt + E.",
                format_accelerator(accelerator)
            )));
            return false;
        };
        // Only the actions the user can rebind are compared, and by the keys
        // they stand for: `Ctrl+E` and `CommandOrControl+E` are one combo.
        let clash = {
            let st = self.lock();
            Action::ALL.into_iter().find(|other| {
                *other != action && Accelerator::parse(st.shortcuts.get(*other)) == Some(wanted)
            })
        };
        if let Some(other) = clash {
            self.settle_shortcut_error(Some(format!(
                "\"{}\" is already used by \"{}\" — pick a different combo.",
                format_accelerator(accelerator),
                other.label()
            )));
            return false;
        }
        let bindings = {
            let mut st = self.lock();
            st.shortcuts.set(action, accelerator);
            st.shortcuts.clone()
        };
        self.register_shortcuts(&bindings);
        let refused = self
            .lock()
            .hotkey_conflicts
            .iter()
            .any(|label| label == action.label());
        self.settle_shortcut_error(refused.then(|| {
            format!(
                "\"{}\" couldn't be registered (already in use by another app?)",
                format_accelerator(accelerator)
            )
        }));
        self.save();
        true
    }

    /// Shows the complaint a shortcut has, or takes away the one the last
    /// shortcut left when this one is accepted. Nothing else is touched.
    fn settle_shortcut_error(&self, complaint: Option<String>) {
        let mut st = self.lock();
        let mut last = lock(&self.inner.shortcut_error);
        match complaint {
            Some(message) => {
                *last = Some(message.clone());
                st.error = Some(message);
            }
            None => {
                if st.error == *last {
                    st.error = None;
                }
                *last = None;
            }
        }
    }

    /// Puts every action back on the key a new installation starts with.
    pub fn reset_shortcuts(&self) {
        let bindings = Shortcuts::default();
        self.lock().shortcuts = bindings.clone();
        self.register_shortcuts(&bindings);
        self.settle_shortcut_error(None);
        self.save();
    }

    /// Registers the shortcuts the app was saved with. The interface asks
    /// for this once, when it is ready to handle a press; the actions
    /// another program holds are named in the state.
    pub fn start_shortcuts(&self) {
        let bindings = self.lock().shortcuts.clone();
        self.register_shortcuts(&bindings);
    }

    pub(crate) fn register_shortcuts(&self, bindings: &Shortcuts) {
        match self.inner.platform.apply_shortcuts(bindings) {
            Ok(conflicts) => self.lock().hotkey_conflicts = conflicts,
            Err(message) => self.lock().error = Some(message),
        }
    }

    /// Remembers the size of the window. The caller writes it to disk when
    /// the size has settled.
    pub fn set_window_size(&self, width: u32, height: u32) {
        self.lock().window_size = Some(WindowSize { width, height });
    }

    /// Changes one field of the resume. The answer says whether there is
    /// such a field. The caller writes the resume to disk when it is done;
    /// a resume is not made by clearing the last field of one that was
    /// never filled in.
    pub fn set_profile_field(&self, key: &str, value: &str) -> bool {
        let mut st = self.lock();
        match st.profile.as_mut() {
            Some(profile) => profile.set_field(key, value),
            // Clearing a field of a resume that was never made does not
            // make one, and neither does a field there is no such thing as.
            None if value.is_empty() => false,
            None => {
                let mut profile = CandidateProfile::default();
                let known = profile.set_field(key, value);
                if known {
                    st.profile = Some(profile);
                }
                known
            }
        }
    }

    /// Puts another answer on screen. A turn made by a shortcut is not the
    /// user touching anything: whether a new automatic answer may take the
    /// view is decided by the page that is on screen.
    pub fn turn_page(&self, turn: PageTurn) {
        let mut st = self.lock();
        let last = st.pages.len().saturating_sub(1);
        st.page_index = match turn {
            PageTurn::Prev => st.page_index.saturating_sub(1),
            PageTurn::Next => (st.page_index + 1).min(last),
            PageTurn::Newest => last,
        };
    }

    // --- The session --------------------------------------------------------

    /// What the user set up for the call, and the resume it is given.
    pub fn start_session(
        &self,
        mode: Mode,
        company: &str,
        position: &str,
        description: &str,
        profile: CandidateProfile,
    ) {
        {
            let mut st = self.lock();
            st.interview = InterviewSession {
                mode,
                company_name: company.trim().to_string(),
                position: position.trim().to_string(),
                language: st.settings.deepgram_language.clone(),
                description: description.trim().to_string(),
                profile: Some(profile.clone()),
            };
            st.profile = Some(profile);
            st.screen = Screen::Interview;
            st.tab = Tab::Answers;
            st.last_interaction = now_ms();
        }
        self.save();
    }

    /// The call is over: it is saved, its notes are written from the
    /// transcript, and the next call starts clean. `leave` also goes back
    /// to the home screen.
    pub fn finish_session(&self, leave: bool) {
        let (segments, mode) = {
            let st = self.lock();
            (st.transcript.clone(), st.interview.mode)
        };
        let worth_saving = {
            let st = self.lock();
            !st.call.qa.is_empty() || !segments.is_empty()
        };
        if worth_saving {
            let timestamp = self.save_session(segments.clone());
            self.generate_notes(segments, mode, timestamp);
        }
        self.restart();
        if leave {
            let mut st = self.lock();
            st.screen = Screen::Home;
            // The settings panel belongs to the interview screen, which is
            // gone.
            st.settings_open = false;
        }
    }

    /// Clears everything the call left on screen. Listening stops and an
    /// answer being written is dropped.
    fn restart(&self) {
        self.stop_answer();
        self.stop_live();
        let mut st = self.lock();
        st.pending = None;
        st.streaming = false;
        st.chat.clear();
        st.chat_streaming = false;
        st.pages.clear();
        st.page_index = 0;
        st.shots.clear();
        st.transcript.clear();
        st.export_path = None;
        st.export_error = None;
        st.call = Call {
            started_at: now_ms(),
            ..Call::default()
        };
    }

    /// Writes the call to the history. The tracking of the call starts
    /// again, so a call is never saved twice. The answer is when the call
    /// started, which is what its notes are filed under.
    fn save_session(&self, segments: Vec<TranscriptSegment>) -> Option<u64> {
        let mut st = self.lock();
        let call = std::mem::take(&mut st.call);
        st.call = Call {
            started_at: now_ms(),
            ..Call::default()
        };
        if call.qa.is_empty() && segments.is_empty() {
            return None;
        }
        let mode = st.interview.mode;
        let has_live = call.features.contains("ai-answer");
        let entry = Solution {
            id: new_id(),
            timestamp: call.started_at as f64,
            screenshot_base64: None,
            solution: call
                .qa
                .first()
                .map(|qa| qa.answer.clone())
                .unwrap_or_default(),
            provider: st.settings.active_provider.clone(),
            model: st.settings.active_model.clone(),
            interview_type: match mode {
                Mode::Call => "call",
                Mode::Interview if has_live => "live-interview",
                Mode::Interview => "general",
            }
            .to_string(),
            mode: Some(mode),
            language: Some(st.settings.deepgram_language.clone()),
            company_name: Some(st.interview.company_name.clone()),
            position: Some(st.interview.position.clone()),
            duration_seconds: Some(((now_ms().saturating_sub(call.started_at)) / 1000) as f64),
            features_used: call.features.into_iter().collect(),
            qa_history: call.qa,
            transcript: segments,
            notes: None,
        };
        st.history.insert(0, entry);
        st.history.truncate(HISTORY_LIMIT);
        drop(st);
        self.save();
        Some(call.started_at)
    }

    /// Writes the notes of a call from its transcript. A call that was too
    /// short for notes gets none, and so does one with no key to write them
    /// with; the transcript is saved either way.
    fn generate_notes(&self, segments: Vec<TranscriptSegment>, mode: Mode, timestamp: Option<u64>) {
        if !notes::wants_notes(&segments) {
            return;
        }
        let (transcript, has_key) = {
            let mut st = self.lock();
            st.notes = Notes {
                status: NotesStatus::Generating,
                text: String::new(),
                error: String::new(),
                timestamp,
                transcript: segments,
                mode,
            };
            (
                notes::transcript_text(&st.notes.transcript, notes::NOTES_MAX_CHARS),
                st.settings.active_key().is_some(),
            )
        };
        if !has_key {
            self.lock().notes.status = NotesStatus::Skipped;
            return;
        }
        if transcript.is_empty() {
            let mut st = self.lock();
            st.notes.status = NotesStatus::Failed;
            st.notes.error = String::from("There is no transcript to summarise.");
            return;
        }
        let prompt = notes::build_notes_prompt(&transcript, mode);
        let app = self.clone();
        spawn("cloakiq-notes", move || {
            let written = app
                .complete(prompt, Vec::new(), 900, ReasoningEffort::Low)
                .map(|raw| notes::clean_notes(&raw));
            let mut st = app.lock();
            match written {
                Ok(text) if text.is_empty() => {
                    st.notes.status = NotesStatus::Failed;
                    st.notes.error = String::from("The model returned no notes.");
                }
                Ok(text) => {
                    st.notes.status = NotesStatus::Ready;
                    st.notes.text = text.clone();
                    let at = st.notes.timestamp;
                    if let Some(entry) = st
                        .history
                        .iter_mut()
                        .find(|entry| Some(entry.timestamp as u64) == at)
                    {
                        entry.notes = Some(text);
                    }
                    drop(st);
                    app.save();
                }
                Err(message) => {
                    st.notes.status = NotesStatus::Failed;
                    st.notes.error = message;
                }
            }
        });
    }

    /// Writes the notes of the last call again.
    pub fn regenerate_notes(&self) {
        let (segments, mode, timestamp) = {
            let st = self.lock();
            (
                st.notes.transcript.clone(),
                st.notes.mode,
                st.notes.timestamp,
            )
        };
        self.generate_notes(segments, mode, timestamp);
    }

    /// Takes the notes of the last call off the home screen.
    pub fn clear_notes(&self) {
        self.lock().notes = Notes::default();
    }

    // --- The history --------------------------------------------------------

    pub fn select_history(&self, id: Option<String>) {
        self.lock().history_selected = id;
    }

    pub fn delete_history(&self, id: &str) {
        {
            let mut st = self.lock();
            st.history.retain(|entry| entry.id != id);
            if st.history_selected.as_deref() == Some(id) {
                st.history_selected = None;
            }
        }
        self.save();
    }

    pub fn clear_history(&self) {
        {
            let mut st = self.lock();
            st.history.clear();
            st.history_selected = None;
        }
        self.save();
    }

    // --- Exporting ----------------------------------------------------------

    /// Saves the transcript of the call, with its questions and answers, to
    /// the Downloads folder.
    pub fn export_transcript(&self) {
        let (text, path) = {
            let st = self.lock();
            let input = TranscriptExport {
                started_at: st.call.started_at as f64,
                duration_seconds: Some((now_ms().saturating_sub(st.call.started_at) / 1000) as f64),
                company_name: Some(st.interview.company_name.clone()),
                position: Some(st.interview.position.clone()),
                transcript: st.transcript.clone(),
                qa: st.call.qa.clone(),
                mode: st.interview.mode,
            };
            let clock = |ts: f64| self.inner.platform.local_time(ts);
            let name = export::transcript_file_name(
                input.started_at,
                input.company_name.as_deref(),
                &clock,
            );
            let text = export::build_transcript_text(&input, &clock);
            (text, self.inner.platform.downloads().join(name))
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut st = self.lock();
        match std::fs::write(&path, text) {
            Ok(()) => {
                st.export_path = Some(path.display().to_string());
                st.export_error = None;
            }
            Err(error) => {
                st.export_error = Some(error.to_string());
                st.export_path = None;
            }
        }
    }

    // --- The audio test -----------------------------------------------------

    /// Listens to the computer for three seconds and says whether anything
    /// was playing.
    pub fn test_capture(&self) {
        self.lock().audio_test = Some(String::from("Listening for three seconds…"));
        let (audio, frames) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        if let Err(message) = self.inner.platform.capture(audio, Arc::clone(&stop)) {
            self.lock().audio_test = Some(message);
            return;
        }
        let app = self.clone();
        spawn("cloakiq-audio-test", move || {
            /// Above this (of 32,767) the capture hears something.
            const SIGNAL: i16 = 400;
            let deadline = Instant::now() + Duration::from_secs(3);
            let mut peak: i16 = 0;
            while Instant::now() < deadline {
                match frames.recv_timeout(Duration::from_millis(100)) {
                    Ok(frame) => {
                        peak = frame
                            .iter()
                            .map(|sample| sample.saturating_abs())
                            .max()
                            .unwrap_or(0)
                            .max(peak);
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            stop.store(true, Ordering::SeqCst);
            let heard = if peak > SIGNAL {
                format!(
                    "Sound is being captured (peak {}%).",
                    (peak as f32 / 327.67).round()
                )
            } else {
                String::from(
                    "No sound was heard. Start playing something on this computer and try again.",
                )
            };
            app.lock().audio_test = Some(heard);
        });
    }

    // --- The meeting prompt -------------------------------------------------

    /// The user chose to listen to the meeting that was detected.
    pub fn meeting_start(&self) {
        {
            let mut st = self.lock();
            st.meeting = None;
            st.meeting_ended = false;
            st.screen = Screen::Interview;
            st.tab = Tab::Answers;
        }
        self.start_live(true);
    }

    pub fn meeting_dismiss(&self) {
        self.lock().meeting = None;
    }

    /// The meeting ended and the user chose to stop: the call is saved, its
    /// notes are written, and the app goes back to the home screen.
    pub fn meeting_end(&self) {
        self.lock().meeting_ended = false;
        self.finish_session(true);
    }

    /// The meeting ended and the user chose to keep listening.
    pub fn meeting_keep_listening(&self) {
        self.lock().meeting_ended = false;
    }

    // --- Helpers the other modules share ------------------------------------

    /// Takes the answer being written off the screen when it has nothing to
    /// show; one that has text keeps it.
    pub(crate) fn drop_empty(&self, id: &str) {
        let mut st = self.lock();
        if let Some(index) = st.pages.iter().position(|page| page.id == id) {
            if st.pages[index].answer.is_empty() {
                st.pages.remove(index);
                let last = st.pages.len().saturating_sub(1);
                st.page_index = if st.page_index > index {
                    st.page_index - 1
                } else {
                    st.page_index.min(last)
                };
            } else {
                st.pages[index].streaming = false;
            }
        }
    }

    /// Stops the answer being written.
    pub fn stop_answer(&self) {
        let stopped = lock(&self.inner.current)
            .take()
            .map(|(_, cancel)| cancel.cancel());
        if stopped.is_some() {
            self.lock().streaming = false;
        }
    }
}

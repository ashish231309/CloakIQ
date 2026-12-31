//! Listening to the call: the speech stream, and when what was said
//! becomes a question to answer.
//!
//! The Electron app keeps a WebSocket open to the speech engine for as long
//! as a call lasts and watches what comes back in a React effect: when the
//! words on screen change, when the engine says the speaker has stopped,
//! when it says someone has started again. Here the speech stream is
//! `cloakiq-audio`'s [`Speech`], the capture that feeds it is the
//! platform's, and the effect is the loop below, which asks
//! `cloakiq-core`'s [`TurnTracker`] what is due.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use cloakiq_audio::session::Shared;
use cloakiq_audio::{Options, Speech, StreamConfig};
use cloakiq_core::detector::{detect_question, Context, QuestionDetector, Verdict};
use cloakiq_core::pcm;
use cloakiq_core::turn::{Event, Outcome, TurnTracker};

use crate::app::{lock, spawn, App};
use crate::state::{new_id, now_ms, DetectorEntry, Kind, Live, Page, State, DETECTOR_LOG_LIMIT};

/// How often the loop looks at what the speech engine has heard.
const POLL: Duration = Duration::from_millis(40);

/// How long a manual send waits for the engine's last words. The stream
/// answers within half a second; this is the margin around that.
const FINALIZE_WAIT: Duration = Duration::from_millis(700);

/// What the loop has already told the tracker.
struct Seen {
    text: String,
    end_of_speech: u64,
    speech_started: u64,
}

impl App {
    /// Starts or stops listening.
    pub fn toggle_live(&self) {
        if self.lock().live.active {
            self.stop_live();
        } else {
            self.start_live(false);
        }
    }

    /// Starts listening to what the computer is playing and sending it to
    /// the speech engine. `by_meeting` says that listening was started
    /// from the meeting prompt, which is what asks the user to stop when
    /// the meeting ends.
    pub fn start_live(&self, by_meeting: bool) {
        self.stop_live();
        let (engine, key, language, tinyasr_language) = {
            let st = self.lock();
            (
                st.settings.transcription_engine.trim().to_string(),
                st.settings.deepgram_api_key.trim().to_string(),
                st.settings.deepgram_language.trim().to_string(),
                st.settings.tinyasr_language.trim().to_string(),
            )
        };
        let speech = if engine == "tinyasr" {
            // On-device: the pack for the chosen language must already
            // be downloaded (setup and Settings offer the download).
            let language = cloakiq_core::tinyasr::session_language(&tinyasr_language);
            let Some(pack) = cloakiq_core::tinyasr::pack_for_language(&language) else {
                self.lock().error = Some(format!(
                    "TinyASR has no {language} model \u{2014} choose another language in Settings, or use Deepgram for it."
                ));
                return;
            };
            let dir = self.tinyasr_dir();
            if !cloakiq_core::tinyasr::is_ready(&dir, pack) {
                self.lock().error = Some(String::from(
                    "TinyASR model not downloaded \u{2014} download it in Settings (free, about 32 MB).",
                ));
                return;
            }
            match Speech::start_tinyasr(
                cloakiq_core::tinyasr::pack_path(&dir, pack),
                cloakiq_core::tinyasr::vad_path(&dir),
                language,
                Options::default(),
            ) {
                Ok(speech) => speech,
                Err(message) => {
                    self.lock().error = Some(message);
                    return;
                }
            }
        } else {
            if key.is_empty() {
                self.lock().error = Some(String::from(
                    "Deepgram API key missing \u{2014} add it in Settings.",
                ));
                return;
            }
            let config = StreamConfig {
                sample_rate: pcm::SAMPLE_RATE,
                language: (!language.is_empty()).then_some(language),
            };
            match Speech::start(
                self.inner.platform.connector(),
                config,
                &key,
                Options::default(),
            ) {
                Ok(speech) => speech,
                Err(message) => {
                    self.lock().error = Some(message);
                    return;
                }
            }
        };
        let audio = speech.audio();
        let shared = speech.shared();
        let stop = Arc::new(AtomicBool::new(false));
        if let Err(message) = self.inner.platform.capture(audio, Arc::clone(&stop)) {
            speech.stop();
            spawn("cloakiq-speech-join", move || speech.join());
            self.lock().error = Some(message);
            return;
        }
        let (manual, sends) = mpsc::channel();
        {
            let mut st = self.lock();
            st.error = None;
            st.pending = None;
            // A new call begins with nothing remembered.
            st.live = Live {
                active: true,
                started_at: now_ms(),
                by_meeting,
                ..Live::default()
            };
        }
        *lock(&self.inner.speech) = Some(speech);
        *lock(&self.inner.live_stop) = Some(Arc::clone(&stop));
        *lock(&self.inner.manual) = Some(manual);
        let app = self.clone();
        spawn("cloakiq-live", move || conduct(app, shared, stop, sends));
    }

    /// Stops listening. The transcript of the call stays; the words of the
    /// utterance that was being heard go, and so does the page that showed
    /// them while they were still a question.
    pub fn stop_live(&self) {
        let speech = lock(&self.inner.speech).take();
        let stop = lock(&self.inner.live_stop).take();
        *lock(&self.inner.manual) = None;
        if let Some(stop) = &stop {
            stop.store(true, Ordering::SeqCst);
        }
        {
            let mut st = self.lock();
            st.live = Live::default();
            if let Some(id) = st.pending.take() {
                st.pages.retain(|page| page.id != id);
            }
        }
        if let Some(speech) = speech {
            speech.stop();
            // The stream's thread ends on its own; nothing waits for it.
            spawn("cloakiq-speech-join", move || speech.join());
        }
    }

    /// Sends what has been said, whatever the question detector thought.
    /// The engine is asked to finalise what it has heard first, so the last
    /// words before the send are part of the question; when nothing is
    /// being said, what was set aside as context is sent instead.
    pub fn manual_send(&self) {
        if !self.lock().live.active {
            return;
        }
        let app = self.clone();
        spawn("cloakiq-send", move || {
            let answer = lock(&app.inner.speech).as_ref().map(Speech::finalize);
            let text = answer
                .and_then(|answer| answer.recv_timeout(FINALIZE_WAIT).ok())
                .unwrap_or_default();
            let manual = lock(&app.inner.manual).clone();
            if let Some(manual) = manual {
                let _ = manual.send(text);
            }
        });
    }
}

/// Watches what the speech engine says for as long as listening lasts, and
/// asks for an answer when a question is due.
fn conduct(app: App, shared: Arc<Mutex<Shared>>, stop: Arc<AtomicBool>, sends: Receiver<String>) {
    let mut tracker = TurnTracker::new(QuestionDetector);
    let mut seen = Seen {
        text: String::new(),
        end_of_speech: 0,
        speech_started: 0,
    };
    let mut begun = false;
    while !stop.load(Ordering::Relaxed) {
        thread::sleep(POLL);
        let now = now_ms();
        let heard = lock(&shared).clone();
        let mut sent = None;
        while let Ok(text) = sends.try_recv() {
            sent = Some(text);
        }

        let mut st = app.lock();
        if !st.live.active {
            break;
        }
        if let Some(reason) = &heard.stopped {
            // The stream gave up: nothing is listening any more.
            st.error = Some(reason.clone());
            drop(st);
            app.stop_live();
            break;
        }
        st.live.connected = heard.connected;
        st.live.reconnecting = heard.reconnecting;
        st.live.warning = heard.warning.clone();
        st.transcript = heard.transcript.segments.clone();
        st.live.text = heard.transcript.visible();
        st.live.partial = heard.transcript.partial().to_string();
        st.live.final_text = heard.transcript.final_text().to_string();
        st.live.confidence = heard
            .transcript
            .meta
            .confidence
            .map(|confidence| confidence as f32);
        if heard.reconnecting {
            // A dropped connection loses the words a pending question was
            // made of, so that page goes with them instead of waiting for
            // speech that may never be finalised.
            if let Some(id) = st.pending.take() {
                st.pages.retain(|page| page.id != id);
            }
        }

        let text = st.live.text.trim().to_string();
        let has_final = !st.live.final_text.trim().is_empty();
        if !begun {
            begun = true;
            tracker.start(now);
            seen.text = text.clone();
            seen.end_of_speech = heard.transcript.end_of_speech;
            seen.speech_started = heard.transcript.speech_started;
        }
        tracker.set_confidence(st.live.confidence);
        if text != seen.text {
            seen.text = text.clone();
            tracker.on_event(
                now,
                Event::Text {
                    text: &text,
                    has_final,
                },
            );
        }
        if heard.transcript.end_of_speech != seen.end_of_speech {
            seen.end_of_speech = heard.transcript.end_of_speech;
            tracker.on_event(now, Event::EndOfSpeech);
        }
        if heard.transcript.speech_started != seen.speech_started {
            seen.speech_started = heard.transcript.speech_started;
            tracker.on_event(now, Event::SpeechStarted);
        }
        // While an answer is being written the transcript is left alone;
        // with automatic answers switched off nothing is due either.
        let busy = st.streaming || !st.settings.auto_ai;
        tracker.set_busy(busy, now);

        // The moment the words look like a question, show them on a page
        // of their own ("forming question") and keep it up to date as they
        // arrive.
        if !busy && has_final && !text.is_empty() {
            let asking = tracker
                .current_verdict(now)
                .is_some_and(|verdict| verdict.is_question);
            let pending = st.pending.clone();
            match (pending.as_ref(), asking) {
                (None, true) => {
                    let id = new_id();
                    let on_newest = st.pages.len().saturating_sub(1) == st.page_index;
                    let jump = st.may_auto_jump(on_newest);
                    st.pages.push(Page {
                        id: id.clone(),
                        kind: Kind::Live,
                        question: text.clone(),
                        answer: String::new(),
                        streaming: true,
                        pending: true,
                        latency: None,
                        detected_at: now,
                    });
                    if jump {
                        st.page_index = st.pages.len() - 1;
                    }
                    st.pending = Some(id);
                }
                (Some(id), _) => {
                    if let Some(page) = st.page_mut(id) {
                        if page.question != text {
                            page.question = text.clone();
                        }
                    }
                }
                (None, false) => {}
            }
        }

        // What the detector makes of the words as they stand, for the log.
        let verdict = tracker.current_verdict(now);
        let outcome = match sent {
            Some(text) => tracker.on_event(now, Event::ManualSend { text: &text }),
            None => tracker.poll(now),
        };
        let Some(outcome) = outcome else {
            continue;
        };
        match outcome {
            Outcome::Ask {
                question,
                detected_at,
                manual,
                context,
            } => {
                // The words the question was made of go; the transcript of
                // the call stays.
                lock(&shared).transcript.reset_utterance();
                seen.text.clear();
                let reuse = st.pending.take();
                if st.settings.detector_log {
                    let verdict = verdict.unwrap_or_else(|| detect_question(&question, &context));
                    log(&mut st, now, question.clone(), verdict, context, manual);
                }
                drop(st);
                app.ask_live(question, manual, detected_at, reuse);
            }
            Outcome::Skip {
                text,
                verdict,
                context,
            } => {
                // It stopped looking like a question: take the page down.
                if let Some(id) = st.pending.take() {
                    st.pages.retain(|page| page.id != id);
                }
                if st.settings.detector_log {
                    log(&mut st, now, text, verdict, context, false);
                }
            }
            Outcome::Nothing => {}
        }
    }
}

/// Adds one line to the detector's log, newest last, and keeps the newest
/// [`DETECTOR_LOG_LIMIT`] lines.
fn log(st: &mut State, at: u64, text: String, verdict: Verdict, context: Context, manual: bool) {
    st.detector_log.push(DetectorEntry {
        at,
        text,
        verdict,
        context,
        manual,
    });
    let excess = st.detector_log.len().saturating_sub(DETECTOR_LOG_LIMIT);
    if excess > 0 {
        st.detector_log.drain(..excess);
    }
}

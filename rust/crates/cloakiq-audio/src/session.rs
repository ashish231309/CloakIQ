//! The conversation with the speech engine.
//!
//! `src/hooks/useInterviewAudio.ts` keeps a WebSocket open to Deepgram for as
//! long as a call lasts: audio frames go out as they are captured, a
//! keepalive goes out every ten seconds, a dropped connection is retried
//! with a growing delay, and the words the engine sends back are folded
//! into the transcript. [`Speech`] is that, on a thread of its own, written
//! against the [`Connector`] and [`Socket`] traits so the whole
//! conversation can be tested with no network.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use cloakiq_core::pcm;
use std::path::PathBuf;

use crate::socket::{Connector, Message, Socket, SocketError};
use crate::transcript::{Heard, Transcript};
use crate::StreamConfig;

const KEEPALIVE: &str = "{\"type\":\"KeepAlive\"}";
const FINALIZE: &str = "{\"type\":\"Finalize\"}";

/// How many log lines are kept.
const LOG_LIMIT: usize = 50;

/// A sample above this (of 32,767) is the first sign that the capture hears
/// anything at all.
const SIGNAL: u16 = 400;

/// How the session behaves. The defaults are the app's.
#[derive(Debug, Clone)]
pub struct Options {
    /// How many times a dropped connection is retried before the session
    /// gives up.
    pub max_attempts: u32,
    /// The delay before the first retry. It doubles with every attempt.
    pub base_delay: Duration,
    /// The longest delay between two attempts.
    pub max_delay: Duration,
    /// How often a keepalive goes out while the socket is open.
    pub keepalive: Duration,
    /// How long `finalize` waits for the engine's last words.
    pub finalize_wait: Duration,
    /// How long the capture may be silent before the user is told.
    pub silence_warning: Duration,
    /// How often the loop looks at the stop flag when nothing else wakes it.
    pub poll: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            max_attempts: 6,
            base_delay: Duration::from_secs(3),
            max_delay: Duration::from_secs(30),
            keepalive: Duration::from_secs(10),
            finalize_wait: Duration::from_millis(500),
            silence_warning: Duration::from_secs(12),
            poll: Duration::from_millis(20),
        }
    }
}

impl Options {
    /// The delay before `attempt` (1 is the first retry): 3 s, 6 s, 12 s,
    /// 24 s, 30 s, 30 s.
    pub fn backoff(&self, attempt: u32) -> Duration {
        let factor = 2u32.saturating_pow(attempt.saturating_sub(1));
        self.base_delay.saturating_mul(factor).min(self.max_delay)
    }
}

/// What the interface reads while a call is running.
#[derive(Debug, Clone, Default)]
pub struct Shared {
    /// The words of the current utterance and the transcript of the call.
    pub transcript: Transcript,
    /// The session is running: it is listening, or trying to.
    pub running: bool,
    /// The socket is open.
    pub connected: bool,
    /// The connection dropped and a retry is on its way.
    pub reconnecting: bool,
    /// Something the user should act on, such as silence on the capture.
    pub warning: Option<String>,
    /// Why the session stopped by itself.
    pub stopped: Option<String>,
    /// The last [`LOG_LIMIT`] lines, newest last.
    pub log: Vec<String>,
}

enum Command {
    /// Ask the engine to finalise what it has heard; the answer is the text
    /// to send.
    Finalize(Sender<String>),
    /// Open a new stream with another language.
    Language(Option<String>),
    Stop,
}

/// A running speech session. Audio frames go in through [`Speech::audio`],
/// the interface reads [`Speech::shared`], and [`Speech::stop`] ends it.
pub struct Speech {
    shared: Arc<Mutex<Shared>>,
    audio: Sender<Vec<i16>>,
    commands: Sender<Command>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

/// Turns the recognizer's events into `cloakiq-core`'s, word for word.
/// The Electron helper process shares this conversion, so both
/// engines' messages go through the one translator in the core.
pub fn tinyasr_events(events: Vec<tinyasr::Event>) -> Vec<cloakiq_core::tinyasr::Event> {
    use cloakiq_core::tinyasr::{Event as CoreEvent, Word as CoreWord};
    fn one(word: tinyasr::Word) -> CoreWord {
        CoreWord {
            text: word.text,
            join: word.join,
        }
    }
    fn list(words: Vec<tinyasr::Word>) -> Vec<CoreWord> {
        words.into_iter().map(one).collect()
    }
    events
        .into_iter()
        .map(|event| match event {
            tinyasr::Event::Commit(words) => CoreEvent::Commit(list(words)),
            tinyasr::Event::Replace(words) => CoreEvent::Replace(list(words)),
            tinyasr::Event::Partial { open, tail } => CoreEvent::Partial {
                open: list(open),
                tail: list(tail),
            },
            tinyasr::Event::Eou { at, p } => CoreEvent::Eou { at, p },
        })
        .collect()
}

impl Speech {
    /// Starts a session. `connector` opens the sockets; `api_key` is the
    /// Deepgram key, which the session refuses to start without.
    pub fn start(
        connector: Box<dyn Connector + Send>,
        config: StreamConfig,
        api_key: &str,
        options: Options,
    ) -> Result<Speech, String> {
        if api_key.is_empty() {
            return Err("Deepgram API Key missing. Add it in Settings.".to_string());
        }
        let shared = Arc::new(Mutex::new(Shared {
            running: true,
            ..Shared::default()
        }));
        let (audio, audio_rx) = mpsc::channel();
        let (commands, command_rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let session = Session {
            options,
            shared: Arc::clone(&shared),
            connector: Arc::new(Mutex::new(connector)),
            api_key: api_key.to_string(),
            url: config.listen_url(),
            config,
            socket: None,
            connecting: None,
            attempts: 0,
            retry: false,
            connect_at: Instant::now(),
            last_keepalive: Instant::now(),
            finalize: None,
            started: Instant::now(),
            heard: false,
            warned: false,
        };
        let flag = Arc::clone(&stop);
        let thread = thread::Builder::new()
            .name("cloakiq-speech".to_string())
            .spawn(move || session.run(audio_rx, command_rx, flag))
            .map_err(|error| format!("the speech stream could not be started: {error}"))?;
        Ok(Speech {
            shared,
            audio,
            commands,
            stop,
            thread: Some(thread),
        })
    }

    /// Starts an on-device TinyASR session from downloaded model files:
    /// `asr` is the pack's `.tzf`, `vad` the Silero voice-activity file,
    /// `language` the one language to recognise in. Refuses, like
    /// [`Speech::start`], before anything is spawned when the files are
    /// not there; a model that cannot be loaded stops the session with
    /// the reason in its shared state.
    pub fn start_tinyasr(
        asr: PathBuf,
        vad: PathBuf,
        language: String,
        options: Options,
    ) -> Result<Speech, String> {
        if !asr.is_file() || !vad.is_file() {
            return Err(
                "TinyASR model files are missing \u{2014} download the speech model in Settings."
                    .to_string(),
            );
        }
        let shared = Arc::new(Mutex::new(Shared {
            running: true,
            ..Shared::default()
        }));
        let (audio, audio_rx) = mpsc::channel();
        let (commands, command_rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let thread_shared = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name("cloakiq-speech".to_string())
            .spawn(move || {
                run_tinyasr(
                    thread_shared,
                    audio_rx,
                    command_rx,
                    flag,
                    asr,
                    vad,
                    language,
                    options,
                )
            })
            .map_err(|error| format!("the speech stream could not be started: {error}"))?;
        Ok(Speech {
            shared,
            audio,
            commands,
            stop,
            thread: Some(thread),
        })
    }

    /// A sender for captured frames. One frame is ten milliseconds of
    /// 16-bit mono audio at the stream's rate.
    pub fn audio(&self) -> Sender<Vec<i16>> {
        self.audio.clone()
    }

    /// What the session has heard and what it is doing.
    pub fn shared(&self) -> Arc<Mutex<Shared>> {
        Arc::clone(&self.shared)
    }

    /// Asks the engine to finalise what it has heard so far, so the last
    /// words before a manual send are included. The answer is the finalised
    /// words as soon as the engine sends them, or the words on screen after
    /// half a second at the latest.
    pub fn finalize(&self) -> Receiver<String> {
        let (reply, answer) = mpsc::channel();
        let _ = self.commands.send(Command::Finalize(reply));
        answer
    }

    /// Opens a new stream with another language. Audio keeps flowing and
    /// nothing already transcribed is lost.
    pub fn set_language(&self, language: Option<String>) {
        let _ = self.commands.send(Command::Language(language));
    }

    /// Asks the session to stop. [`Speech::join`] waits for it.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.commands.send(Command::Stop);
    }

    /// Waits for the session's thread to end.
    pub fn join(mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Speech {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn tinyasr_log(shared: &Arc<Mutex<Shared>>, message: impl Into<String>) {
    let message = message.into();
    if let Ok(mut state) = shared.lock() {
        state.log.push(message);
        if state.log.len() > LOG_LIMIT {
            let excess = state.log.len() - LOG_LIMIT;
            state.log.drain(..excess);
        }
    }
}

fn feed_tinyasr(
    shared: &Arc<Mutex<Shared>>,
    translator: &mut cloakiq_core::tinyasr::Translator,
    events: Vec<tinyasr::Event>,
) {
    for message in translator.events(&tinyasr_events(events)) {
        if let Ok(mut state) = shared.lock() {
            state.transcript.feed(&message, now_ms());
        }
    }
}

/// The on-device conversation: captured frames in, the recognizer's
/// events translated to Deepgram-shaped messages and folded into the
/// same transcript the socket session fills. No socket to keep alive
/// or reopen \u{2014} a language change starts a new recognizer session on
/// the same models, and `finalize` asks the recognizer for its last
/// words and then starts a fresh one, exactly as the Finalize message
/// does over the wire.
#[allow(clippy::too_many_arguments)]
fn run_tinyasr(
    shared: Arc<Mutex<Shared>>,
    audio_rx: Receiver<Vec<i16>>,
    command_rx: Receiver<Command>,
    stop: Arc<AtomicBool>,
    asr: PathBuf,
    vad: PathBuf,
    language: String,
    options: Options,
) {
    let stopped = |shared: &Arc<Mutex<Shared>>, reason: String| {
        tinyasr_log(shared, format!("[ERROR] {reason}"));
        if let Ok(mut state) = shared.lock() {
            state.running = false;
            state.connected = false;
            state.stopped = Some(reason);
        }
    };
    let mut models = match tinyasr::Models::load_file(&asr, &vad) {
        Ok(models) => models,
        Err(reason) => {
            stopped(
                &shared,
                format!("TinyASR could not load its model: {reason}"),
            );
            return;
        }
    };
    // The bigger steps of a pass split over the fast cores; the beam
    // search of a live session stays on this thread either way.
    let threads = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(4);
    models.set_threads(threads);
    let mut session = match tinyasr::Session::new(&models, &language, tinyasr::Options::default()) {
        Ok(session) => session,
        Err(reason) => {
            stopped(&shared, reason);
            return;
        }
    };
    let mut translator = cloakiq_core::tinyasr::Translator::new();
    tinyasr_log(&shared, "TinyASR listening \u{2714} (on-device)");
    if let Ok(mut state) = shared.lock() {
        state.connected = true;
    }
    let started = Instant::now();
    let mut heard = false;
    let mut warned = false;
    let mut current_language = language;
    'outer: loop {
        // Commands first: a finalize or a language change should not
        // wait behind a flood of audio frames.
        loop {
            match command_rx.try_recv() {
                Ok(Command::Finalize(reply)) => {
                    feed_tinyasr(&shared, &mut translator, session.finish());
                    let text = {
                        let state = shared.lock().expect("the state");
                        let finished = state.transcript.final_text().to_string();
                        if finished.is_empty() {
                            state.transcript.visible()
                        } else {
                            finished
                        }
                    };
                    let _ = reply.send(text);
                    // finish() ended this recognizer session; the next
                    // words start a new one.
                    match tinyasr::Session::new(
                        &models,
                        &current_language,
                        tinyasr::Options::default(),
                    ) {
                        Ok(next) => {
                            session = next;
                            translator.reset();
                        }
                        Err(reason) => {
                            stopped(&shared, reason);
                            break 'outer;
                        }
                    }
                }
                Ok(Command::Language(language)) => {
                    let next_language = cloakiq_core::tinyasr::session_language(
                        language.as_deref().unwrap_or_default(),
                    );
                    match tinyasr::Session::new(
                        &models,
                        &next_language,
                        tinyasr::Options::default(),
                    ) {
                        Ok(next) => {
                            session = next;
                            current_language = next_language.clone();
                            translator.reset();
                            tinyasr_log(
                                &shared,
                                format!(
                                    "Language changed to {next_language} \u{2014} TinyASR reopened"
                                ),
                            );
                        }
                        Err(reason) => {
                            tinyasr_log(
                                &shared,
                                format!(
                                    "[WARNING] TinyASR has no language {next_language} in this model. {reason}"
                                ),
                            );
                        }
                    }
                }
                Ok(Command::Stop) => break 'outer,
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }
        if stop.load(Ordering::SeqCst) {
            break;
        }
        match audio_rx.recv_timeout(options.poll) {
            Ok(frame) => {
                if !heard && frame_has_signal(&frame) {
                    heard = true;
                }
                let floats: Vec<f32> = frame.iter().map(|s| f32::from(*s) / 32768.0).collect();
                feed_tinyasr(&shared, &mut translator, session.push(&floats));
            }
            Err(RecvTimeoutError::Timeout) => {
                if !heard && !warned && started.elapsed() >= options.silence_warning {
                    warned = true;
                    let message = format!(
                        "No system audio detected for {}. If you're using headphones/a headset, open Windows Sound Settings and make sure it's set as your DEFAULT output device (not just default communication device) \u{2014} then press Start again.",
                        seconds(options.silence_warning)
                    );
                    tinyasr_log(&shared, format!("[WARNING] {message}"));
                    if let Ok(mut state) = shared.lock() {
                        state.warning = Some(message);
                    }
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    feed_tinyasr(&shared, &mut translator, session.finish());
    tinyasr_log(&shared, "Stopped.");
    if let Ok(mut state) = shared.lock() {
        state.connected = false;
        state.running = false;
    }
}

struct Session {
    options: Options,
    shared: Arc<Mutex<Shared>>,
    connector: Arc<Mutex<Box<dyn Connector + Send>>>,
    api_key: String,
    config: StreamConfig,
    url: String,
    socket: Option<Box<dyn Socket + Send>>,
    /// A connection attempt that is under way on a thread of its own, so
    /// that the loop keeps answering while the handshake is slow.
    connecting: Option<Receiver<Result<Box<dyn Socket + Send>, String>>>,
    /// Retries since the stream was last open.
    attempts: u32,
    /// The next connection is a reconnect, so it starts a clean utterance.
    retry: bool,
    connect_at: Instant,
    last_keepalive: Instant,
    /// A `finalize` that is waiting for the engine, and when it gives up.
    finalize: Option<(Sender<String>, Instant)>,
    started: Instant,
    heard: bool,
    warned: bool,
}

impl Session {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn log(&self, message: impl Into<String>) {
        let mut shared = self.lock();
        shared.log.push(message.into());
        if shared.log.len() > LOG_LIMIT {
            let excess = shared.log.len() - LOG_LIMIT;
            shared.log.drain(..excess);
        }
    }

    /// Handles one command. Returns `true` when the session should stop.
    fn command(&mut self, command: Command) -> bool {
        match command {
            Command::Stop => return true,
            Command::Finalize(reply) => {
                // A request that is still waiting gets the words on screen.
                self.settle(false);
                match self.socket.as_mut() {
                    Some(socket) => {
                        let sent = socket
                            .send(Message::Text(FINALIZE.to_string()))
                            .and_then(|()| socket.send(Message::Text(KEEPALIVE.to_string())));
                        if sent.is_ok() {
                            self.finalize =
                                Some((reply, Instant::now() + self.options.finalize_wait));
                        } else {
                            let _ = reply.send(self.lock().transcript.visible());
                        }
                    }
                    None => {
                        let _ = reply.send(self.lock().transcript.visible());
                    }
                }
            }
            Command::Language(language) => {
                self.config.language = language;
                self.url = self.config.listen_url();
                if let Some(mut socket) = self.socket.take() {
                    socket.close();
                }
                // An attempt that is still under way is given up; its
                // socket closes itself when it arrives.
                self.connecting = None;
                // This is not a dropped connection: nothing is reset, and
                // the new stream starts at once.
                self.attempts = 0;
                self.retry = false;
                self.connect_at = Instant::now();
                {
                    let mut shared = self.lock();
                    shared.connected = false;
                    shared.reconnecting = false;
                }
                let language = self.config.language.clone().unwrap_or_default();
                self.log(format!(
                    "Language changed to {} — reopening the transcription stream",
                    if language.is_empty() {
                        "English"
                    } else {
                        &language
                    }
                ));
            }
        }
        false
    }

    /// Answers a waiting `finalize`: with the finalised words when the
    /// engine sent them, with the words on screen otherwise.
    fn settle(&mut self, finalized: bool) {
        if let Some((reply, _)) = self.finalize.take() {
            let text = {
                let shared = self.lock();
                if finalized {
                    shared.transcript.final_text().to_string()
                } else {
                    shared.transcript.visible()
                }
            };
            let _ = reply.send(text);
        }
    }

    /// The connection is gone. Returns `true` when the session gives up.
    fn dropped(&mut self, reason: &str) -> bool {
        if let Some(mut socket) = self.socket.take() {
            socket.close();
        }
        self.lock().connected = false;
        self.attempts += 1;
        if self.attempts > self.options.max_attempts {
            let message = format!(
                "Deepgram connection lost after {} retries. Stopping — check your network/API key and press Start again.",
                self.options.max_attempts
            );
            self.log(format!("[ERROR] {message}"));
            {
                let mut shared = self.lock();
                shared.running = false;
                shared.reconnecting = false;
                shared.stopped = Some(message);
            }
            self.settle(false);
            return true;
        }
        self.retry = true;
        let delay = self.options.backoff(self.attempts);
        self.connect_at = Instant::now() + delay;
        self.lock().reconnecting = true;
        self.log(format!("[WARNING] Deepgram connection error: {reason}."));
        self.log(format!(
            "Deepgram WebSocket closed. Retrying in {} (attempt {}/{})...",
            seconds(delay),
            self.attempts,
            self.options.max_attempts
        ));
        false
    }

    /// Starts a connection attempt on a thread of its own.
    fn begin_connect(&mut self) -> Result<(), String> {
        let (done, waiting) = mpsc::channel();
        let connector = Arc::clone(&self.connector);
        let url = self.url.clone();
        let key = self.api_key.clone();
        thread::Builder::new()
            .name("cloakiq-speech-connect".to_string())
            .spawn(move || {
                let result = connector
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .connect(&url, &key);
                let _ = done.send(result);
            })
            .map(|_| self.connecting = Some(waiting))
            .map_err(|error| format!("the connection could not be started: {error}"))
    }

    /// The socket is open.
    fn opened(&mut self, open: Box<dyn Socket + Send>) {
        let retry = self.retry;
        self.socket = Some(open);
        self.attempts = 0;
        self.retry = false;
        self.last_keepalive = Instant::now();
        {
            let mut shared = self.lock();
            shared.connected = true;
            shared.reconnecting = false;
            if retry {
                // Audio buffered for the dead socket would be transcribed a
                // second time by the new one, and words already on screen
                // would be duplicated.
                shared.transcript.reset_utterance();
            }
        }
        self.log(if retry {
            "Deepgram WebSocket reconnected ✔"
        } else {
            "Deepgram WebSocket connected ✔"
        });
    }

    /// Audio that is not going to be sent is still listened to, for the
    /// silence check.
    fn drain(&mut self, audio: &Receiver<Vec<i16>>) {
        while let Ok(frame) = audio.try_recv() {
            self.heard |= frame_has_signal(&frame);
        }
    }

    /// Waits for a command. Returns `true` when the session should stop.
    fn wait_for_command(&mut self, commands: &Receiver<Command>, wait: Duration) -> bool {
        match commands.recv_timeout(wait) {
            Ok(command) => self.command(command),
            Err(RecvTimeoutError::Timeout) => false,
            // The owner is gone.
            Err(RecvTimeoutError::Disconnected) => true,
        }
    }

    fn run(
        mut self,
        audio: Receiver<Vec<i16>>,
        commands: Receiver<Command>,
        stop: Arc<AtomicBool>,
    ) {
        loop {
            if stop.load(Ordering::SeqCst) {
                break;
            }
            let now = Instant::now();

            let mut stopping = false;
            loop {
                match commands.try_recv() {
                    Ok(command) => stopping = self.command(command),
                    Err(TryRecvError::Empty) => break,
                    // The owner is gone.
                    Err(TryRecvError::Disconnected) => stopping = true,
                }
                if stopping {
                    break;
                }
            }
            if stopping {
                break;
            }

            // Nothing above a noise floor for a while means the capture is
            // very likely tapping a device the audio is not playing
            // through. The user is told instead of watching an empty
            // transcript.
            if !self.warned
                && !self.heard
                && now.duration_since(self.started) >= self.options.silence_warning
            {
                self.warned = true;
                let message = format!(
                    "No system audio detected for {}. If you're using headphones/a headset, open Windows Sound Settings and make sure it's set as your DEFAULT output device (not just default communication device) — then press Start again.",
                    seconds(self.options.silence_warning)
                );
                self.log(format!("[WARNING] {message}"));
                self.lock().warning = Some(message);
            }

            if self.socket.is_none() {
                if let Some(waiting) = self.connecting.take() {
                    match waiting.try_recv() {
                        Ok(Ok(open)) => self.opened(open),
                        Ok(Err(error)) => {
                            self.drain(&audio);
                            if self.dropped(&error) {
                                break;
                            }
                        }
                        Err(TryRecvError::Empty) => {
                            // Still connecting. Audio waits where it is,
                            // as it does in the app while the socket is
                            // CONNECTING, and goes out when it opens.
                            self.connecting = Some(waiting);
                            if self.wait_for_command(&commands, self.options.poll) {
                                break;
                            }
                        }
                        Err(TryRecvError::Disconnected) => {
                            self.drain(&audio);
                            if self.dropped("the connection attempt ended") {
                                break;
                            }
                        }
                    }
                    continue;
                }
                if now < self.connect_at {
                    // No connection: audio is not kept.
                    self.drain(&audio);
                    let wait = (self.connect_at - now).min(self.options.poll);
                    if self.wait_for_command(&commands, wait) {
                        break;
                    }
                    continue;
                }
                if let Err(error) = self.begin_connect() {
                    if self.dropped(&error) {
                        break;
                    }
                }
                continue;
            }

            // Everything the capture has produced is sent, as it is.
            let mut failure = None;
            loop {
                match audio.try_recv() {
                    Ok(frame) => {
                        self.heard |= frame_has_signal(&frame);
                        if let Some(socket) = self.socket.as_mut() {
                            if let Err(error) =
                                socket.send(Message::Binary(pcm::frame_to_bytes(&frame)))
                            {
                                failure = Some(describe(&error));
                                break;
                            }
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    // The capture has stopped.
                    Err(TryRecvError::Disconnected) => {
                        stopping = true;
                        break;
                    }
                }
            }
            if let Some(reason) = failure {
                if self.dropped(&reason) {
                    break;
                }
                continue;
            }
            if stopping {
                break;
            }

            let received = match self.socket.as_mut() {
                Some(socket) => socket.receive(self.options.poll),
                None => continue,
            };
            match received {
                Ok(Some(Message::Text(text))) => {
                    let heard = self.lock().transcript.feed(&text, now_ms());
                    if heard == Heard::Final {
                        self.settle(true);
                    }
                }
                Ok(Some(Message::Binary(_))) | Ok(None) => {}
                Err(error) => {
                    if self.dropped(&describe(&error)) {
                        break;
                    }
                    continue;
                }
            }

            let now = Instant::now();
            if now.duration_since(self.last_keepalive) >= self.options.keepalive {
                self.last_keepalive = now;
                let sent = match self.socket.as_mut() {
                    Some(socket) => socket.send(Message::Text(KEEPALIVE.to_string())),
                    None => Ok(()),
                };
                if let Err(error) = sent {
                    if self.dropped(&describe(&error)) {
                        break;
                    }
                    continue;
                }
            }
            let expired = matches!(&self.finalize, Some((_, deadline)) if now >= *deadline);
            if expired {
                self.settle(false);
            }
        }

        if let Some(mut socket) = self.socket.take() {
            socket.close();
        }
        self.settle(false);
        {
            let mut shared = self.lock();
            shared.transcript.stop();
            shared.running = false;
            shared.connected = false;
            shared.reconnecting = false;
            shared.warning = None;
        }
        self.log("Stopped.");
    }
}

fn describe(error: &SocketError) -> String {
    match error {
        SocketError::Closed(detail) | SocketError::Failed(detail) => detail.clone(),
    }
}

fn frame_has_signal(frame: &[i16]) -> bool {
    frame.iter().any(|sample| sample.unsigned_abs() > SIGNAL)
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_millis() as f64)
        .unwrap_or(0.0)
}

/// A length in the words the log uses: whole seconds, or milliseconds when
/// it is shorter than a second.
fn seconds(duration: Duration) -> String {
    if duration >= Duration::from_secs(1) {
        format!("{}s", (duration.as_millis() + 500) / 1000)
    } else {
        format!("{}ms", duration.as_millis())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// A socket whose messages the test scripts.
    struct FakeSocket {
        sent: Arc<Mutex<Vec<Message>>>,
        incoming: VecDeque<Message>,
        /// The engine closes the connection when it has nothing more to say.
        close_when_idle: bool,
        /// What the engine answers to a Finalize message.
        on_finalize: Option<String>,
        closed: Arc<AtomicBool>,
    }

    impl FakeSocket {
        fn new(incoming: &[&str]) -> FakeSocket {
            FakeSocket {
                sent: Arc::new(Mutex::new(Vec::new())),
                incoming: incoming
                    .iter()
                    .map(|text| Message::Text(text.to_string()))
                    .collect(),
                close_when_idle: false,
                on_finalize: None,
                closed: Arc::new(AtomicBool::new(false)),
            }
        }

        fn closing(mut self) -> FakeSocket {
            self.close_when_idle = true;
            self
        }

        fn answering(mut self, message: &str) -> FakeSocket {
            self.on_finalize = Some(message.to_string());
            self
        }

        fn sent(&self) -> Arc<Mutex<Vec<Message>>> {
            Arc::clone(&self.sent)
        }

        fn closed(&self) -> Arc<AtomicBool> {
            Arc::clone(&self.closed)
        }
    }

    impl Socket for FakeSocket {
        fn send(&mut self, message: Message) -> Result<(), SocketError> {
            if self.closed.load(Ordering::SeqCst) {
                return Err(SocketError::Closed("the socket is closed".to_string()));
            }
            if let Message::Text(text) = &message {
                if text.contains("Finalize") {
                    if let Some(answer) = self.on_finalize.take() {
                        self.incoming.push_back(Message::Text(answer));
                    }
                }
            }
            self.sent.lock().expect("the messages").push(message);
            Ok(())
        }

        fn receive(&mut self, timeout: Duration) -> Result<Option<Message>, SocketError> {
            if self.closed.load(Ordering::SeqCst) {
                return Err(SocketError::Closed("the socket is closed".to_string()));
            }
            if let Some(message) = self.incoming.pop_front() {
                return Ok(Some(message));
            }
            if self.close_when_idle {
                self.closed.store(true, Ordering::SeqCst);
                return Err(SocketError::Closed(
                    "the engine closed the stream".to_string(),
                ));
            }
            thread::sleep(timeout);
            Ok(None)
        }

        fn close(&mut self) {
            self.closed.store(true, Ordering::SeqCst);
        }
    }

    /// Hands out the sockets it was given, and remembers every address and
    /// key it was asked to connect with.
    struct Scripted {
        sockets: VecDeque<FakeSocket>,
        urls: Arc<Mutex<Vec<String>>>,
        keys: Arc<Mutex<Vec<String>>>,
        refuse: bool,
        /// The handshake does not finish until this is set.
        gate: Option<Arc<AtomicBool>>,
    }

    impl Scripted {
        fn new(sockets: Vec<FakeSocket>) -> Scripted {
            Scripted {
                sockets: sockets.into(),
                urls: Arc::new(Mutex::new(Vec::new())),
                keys: Arc::new(Mutex::new(Vec::new())),
                refuse: false,
                gate: None,
            }
        }

        fn refusing() -> Scripted {
            Scripted {
                sockets: VecDeque::new(),
                urls: Arc::new(Mutex::new(Vec::new())),
                keys: Arc::new(Mutex::new(Vec::new())),
                refuse: true,
                gate: None,
            }
        }

        fn gated(mut self, gate: Arc<AtomicBool>) -> Scripted {
            self.gate = Some(gate);
            self
        }
    }

    impl Connector for Scripted {
        fn connect(&mut self, url: &str, api_key: &str) -> Result<Box<dyn Socket + Send>, String> {
            self.urls
                .lock()
                .expect("the addresses")
                .push(url.to_string());
            self.keys
                .lock()
                .expect("the keys")
                .push(api_key.to_string());
            if let Some(gate) = &self.gate {
                let deadline = Instant::now() + Duration::from_secs(10);
                while !gate.load(Ordering::SeqCst) {
                    if Instant::now() >= deadline {
                        return Err("the handshake timed out".to_string());
                    }
                    thread::sleep(Duration::from_millis(1));
                }
            }
            if self.refuse {
                return Err("the host could not be reached".to_string());
            }
            self.sockets
                .pop_front()
                .map(|socket| Box::new(socket) as Box<dyn Socket + Send>)
                .ok_or_else(|| "no socket left".to_string())
        }
    }

    fn quick() -> Options {
        Options {
            max_attempts: 6,
            base_delay: Duration::from_millis(2),
            max_delay: Duration::from_millis(8),
            keepalive: Duration::from_secs(60),
            finalize_wait: Duration::from_millis(60),
            silence_warning: Duration::from_secs(60),
            poll: Duration::from_millis(2),
        }
    }

    fn result(transcript: &str, is_final: bool, speech_final: bool) -> String {
        format!(
            "{{\"channel\":{{\"alternatives\":[{{\"transcript\":\"{transcript}\"}}]}},\"is_final\":{is_final},\"speech_final\":{speech_final}}}"
        )
    }

    /// Waits for the shared state to satisfy `ready`.
    fn wait_for(shared: &Arc<Mutex<Shared>>, what: &str, ready: impl Fn(&Shared) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            {
                let state = shared.lock().expect("the state");
                if ready(&state) {
                    return;
                }
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            thread::sleep(Duration::from_millis(2));
        }
    }

    fn start(connector: Scripted, options: Options) -> (Speech, Arc<Mutex<Shared>>) {
        let speech = Speech::start(
            Box::new(connector),
            StreamConfig::default(),
            "k-deepgram",
            options,
        )
        .expect("the session starts");
        let shared = speech.shared();
        (speech, shared)
    }

    #[test]
    fn a_session_refuses_to_start_without_a_key() {
        let error = Speech::start(
            Box::new(Scripted::new(Vec::new())),
            StreamConfig::default(),
            "",
            quick(),
        )
        .err()
        .expect("no key, no session");
        assert_eq!(error, "Deepgram API Key missing. Add it in Settings.");
    }

    #[test]
    fn audio_goes_out_as_binary_frames_and_the_words_come_in() {
        let socket = FakeSocket::new(&[
            &result("hello", false, false),
            &result("hello there", true, true),
        ]);
        let sent = socket.sent();
        let connector = Scripted::new(vec![socket]);
        let urls = Arc::clone(&connector.urls);
        let keys = Arc::clone(&connector.keys);
        let (speech, shared) = start(connector, quick());

        speech.audio().send(vec![1, -1, 300]).expect("the frame");
        wait_for(&shared, "the frame", |_| {
            sent.lock().expect("the messages").len() == 1
        });
        assert_eq!(
            sent.lock().expect("the messages")[0],
            Message::Binary(vec![1, 0, 255, 255, 44, 1])
        );

        wait_for(&shared, "the final words", |state| {
            state.transcript.final_text() == "hello there"
        });
        let state = shared.lock().expect("the state").clone();
        assert_eq!(state.transcript.segments.len(), 1);
        assert!(state.transcript.segments[0].at > 0.0);
        assert_eq!(state.transcript.end_of_speech, 1);
        assert!(state.connected);
        assert!(state.running);
        assert!(!state.reconnecting);

        assert_eq!(urls.lock().expect("the addresses").len(), 1);
        let url = &urls.lock().expect("the addresses")[0];
        assert!(
            url.starts_with("wss://api.deepgram.com/v1/listen?"),
            "{url}"
        );
        assert!(url.contains("sample_rate=16000"), "{url}");
        assert_eq!(keys.lock().expect("the keys")[0], "k-deepgram");

        speech.stop();
        speech.join();
    }

    #[test]
    fn a_keepalive_goes_out_when_nothing_else_does() {
        let socket = FakeSocket::new(&[]);
        let sent = socket.sent();
        let (speech, _shared) = start(
            Scripted::new(vec![socket]),
            Options {
                keepalive: Duration::from_millis(20),
                ..quick()
            },
        );
        wait_for(&speech.shared(), "the keepalive", |_| {
            sent.lock().expect("the messages").len() >= 2
        });
        let messages = sent.lock().expect("the messages").clone();
        assert_eq!(messages[0], Message::Text(KEEPALIVE.to_string()));
        assert_eq!(messages[1], Message::Text(KEEPALIVE.to_string()));
        speech.stop();
        speech.join();
    }

    #[test]
    fn a_dropped_connection_is_retried_and_the_new_stream_starts_clean() {
        let first = FakeSocket::new(&[&result("first stream", true, false)]).closing();
        let first_closed = first.closed();
        let second = FakeSocket::new(&[&result("second stream", false, false)]);
        let connector = Scripted::new(vec![first, second]);
        let urls = Arc::clone(&connector.urls);
        let (speech, shared) = start(connector, quick());

        wait_for(&shared, "the first words", |state| {
            state.transcript.final_text() == "first stream"
        });
        wait_for(&shared, "the second stream", |state| {
            state.transcript.partial() == "second stream"
        });
        let state = shared.lock().expect("the state").clone();
        // The retry starts a new utterance, and the transcript of the
        // session keeps what the first stream heard.
        assert_eq!(state.transcript.final_text(), "");
        assert_eq!(state.transcript.segments.len(), 1);
        assert!(state.connected);
        assert!(!state.reconnecting);
        assert!(first_closed.load(Ordering::SeqCst));
        assert_eq!(urls.lock().expect("the addresses").len(), 2);
        let log = state.log.join("\n");
        assert!(log.contains("Retrying in 2ms (attempt 1/6)"), "{log}");
        assert!(log.contains("reconnected"), "{log}");

        speech.stop();
        speech.join();
    }

    #[test]
    fn the_delay_between_retries_grows_and_stops_at_the_maximum() {
        let options = Options::default();
        assert_eq!(options.backoff(1), Duration::from_secs(3));
        assert_eq!(options.backoff(2), Duration::from_secs(6));
        assert_eq!(options.backoff(3), Duration::from_secs(12));
        assert_eq!(options.backoff(4), Duration::from_secs(24));
        assert_eq!(options.backoff(5), Duration::from_secs(30));
        assert_eq!(options.backoff(6), Duration::from_secs(30));
        assert_eq!(options.backoff(99), Duration::from_secs(30));
    }

    #[test]
    fn the_retries_stop_after_the_last_attempt() {
        let connector = Scripted::refusing();
        let urls = Arc::clone(&connector.urls);
        let (speech, shared) = start(
            connector,
            Options {
                max_attempts: 2,
                ..quick()
            },
        );
        wait_for(&shared, "the session to give up", |state| !state.running);
        let state = shared.lock().expect("the state").clone();
        assert_eq!(urls.lock().expect("the addresses").len(), 3);
        let reason = state.stopped.expect("a reason");
        assert!(reason.contains("lost after 2 retries"), "{reason}");
        assert!(!state.reconnecting);
        assert!(state.log.join("\n").contains("[ERROR]"), "{:?}", state.log);
        speech.join();
    }

    #[test]
    fn finalize_waits_for_the_words_the_engine_finalises() {
        let socket = FakeSocket::new(&[&result("what is a", false, false)]).answering(&result(
            "what is a binary tree",
            true,
            false,
        ));
        let sent = socket.sent();
        let (speech, shared) = start(Scripted::new(vec![socket]), quick());
        wait_for(&shared, "the interim words", |state| {
            state.transcript.partial() == "what is a"
        });

        let answer = speech.finalize();
        let text = answer
            .recv_timeout(Duration::from_secs(10))
            .expect("the answer");
        assert_eq!(text, "what is a binary tree");
        let messages = sent.lock().expect("the messages").clone();
        assert_eq!(messages[0], Message::Text(FINALIZE.to_string()));
        assert_eq!(messages[1], Message::Text(KEEPALIVE.to_string()));
        speech.stop();
        speech.join();
    }

    #[test]
    fn finalize_falls_back_to_the_words_on_screen() {
        let socket = FakeSocket::new(&[
            &result("final words", true, false),
            &result("still speaking", false, false),
        ]);
        let (speech, shared) = start(Scripted::new(vec![socket]), quick());
        wait_for(&shared, "the interim words", |state| {
            state.transcript.partial() == "still speaking"
        });

        let started = Instant::now();
        let text = speech
            .finalize()
            .recv_timeout(Duration::from_secs(10))
            .expect("the answer");
        assert_eq!(text, "final words still speaking");
        assert!(
            started.elapsed() >= Duration::from_millis(50),
            "answered at once"
        );
        speech.stop();
        speech.join();
    }

    #[test]
    fn finalize_without_a_connection_answers_at_once() {
        let (speech, shared) = start(Scripted::refusing(), quick());
        wait_for(&shared, "the first attempt", |state| state.reconnecting);
        let text = speech
            .finalize()
            .recv_timeout(Duration::from_secs(10))
            .expect("the answer");
        assert_eq!(text, "");
        speech.stop();
        speech.join();
    }

    #[test]
    fn silence_is_reported_once() {
        let (speech, shared) = start(
            Scripted::new(vec![FakeSocket::new(&[])]),
            Options {
                silence_warning: Duration::from_millis(30),
                ..quick()
            },
        );
        wait_for(&shared, "the warning", |state| state.warning.is_some());
        thread::sleep(Duration::from_millis(30));
        let state = shared.lock().expect("the state").clone();
        let warning = state.warning.expect("a warning");
        assert!(
            warning.starts_with("No system audio detected for 30ms."),
            "{warning}"
        );
        assert!(warning.contains("DEFAULT output device"), "{warning}");
        assert_eq!(
            state
                .log
                .iter()
                .filter(|line| line.contains("No system audio detected"))
                .count(),
            1
        );
        speech.stop();
        speech.join();
    }

    #[test]
    fn a_frame_with_a_signal_stops_the_silence_warning() {
        let (speech, shared) = start(
            Scripted::new(vec![FakeSocket::new(&[])]),
            Options {
                silence_warning: Duration::from_millis(60),
                ..quick()
            },
        );
        // Below the noise floor.
        speech.audio().send(vec![0, 400, -400]).expect("the frame");
        thread::sleep(Duration::from_millis(20));
        speech.audio().send(vec![0, 401]).expect("the frame");
        thread::sleep(Duration::from_millis(90));
        assert!(shared.lock().expect("the state").warning.is_none());
        speech.stop();
        speech.join();
    }

    #[test]
    fn a_language_change_reopens_the_stream_with_the_new_address() {
        let first = FakeSocket::new(&[&result("kept", true, false)]);
        let first_closed = first.closed();
        let connector = Scripted::new(vec![first, FakeSocket::new(&[])]);
        let urls = Arc::clone(&connector.urls);
        let (speech, shared) = start(connector, quick());
        wait_for(&shared, "the first words", |state| {
            state.transcript.final_text() == "kept"
        });

        speech.set_language(Some("hi".to_string()));
        wait_for(&shared, "the new stream", |state| {
            state.connected && !state.reconnecting
        });
        wait_for(&shared, "the second address", |_| {
            urls.lock().expect("the addresses").len() == 2
        });
        assert!(urls.lock().expect("the addresses")[1].ends_with("&language=hi"));
        assert!(first_closed.load(Ordering::SeqCst));
        // This is not a dropped connection: the words stay.
        assert_eq!(
            shared.lock().expect("the state").transcript.final_text(),
            "kept"
        );
        speech.stop();
        speech.join();
    }

    #[test]
    fn stopping_closes_the_socket_and_takes_the_live_words_away() {
        let socket =
            FakeSocket::new(&[&result("said", true, false), "{\"type\":\"UtteranceEnd\"}"]);
        let closed = socket.closed();
        let (speech, shared) = start(Scripted::new(vec![socket]), quick());
        wait_for(&shared, "the words", |state| {
            state.transcript.end_of_speech == 1
        });

        speech.stop();
        speech.join();
        let state = shared.lock().expect("the state").clone();
        assert!(closed.load(Ordering::SeqCst));
        assert!(!state.running);
        assert!(!state.connected);
        assert_eq!(state.transcript.visible(), "");
        assert_eq!(state.transcript.end_of_speech, 0);
        // The transcript of the session stays.
        assert_eq!(state.transcript.segments.len(), 1);
        assert_eq!(state.log.last().map(String::as_str), Some("Stopped."));
    }

    #[test]
    fn audio_captured_while_connecting_goes_out_when_the_socket_opens() {
        let gate = Arc::new(AtomicBool::new(false));
        let socket = FakeSocket::new(&[]);
        let sent = socket.sent();
        let connector = Scripted::new(vec![socket]).gated(Arc::clone(&gate));
        let urls = Arc::clone(&connector.urls);
        let (speech, shared) = start(connector, quick());
        wait_for(&shared, "the handshake", |_| {
            urls.lock().expect("the addresses").len() == 1
        });

        // The socket is CONNECTING: the frame waits, and a finalize is
        // answered with the words on screen rather than waiting for a
        // connection that is not there.
        speech.audio().send(vec![7, 8]).expect("the frame");
        assert_eq!(
            speech
                .finalize()
                .recv_timeout(Duration::from_secs(10))
                .expect("the answer"),
            ""
        );
        thread::sleep(Duration::from_millis(10));
        assert!(sent.lock().expect("the messages").is_empty());
        assert!(!shared.lock().expect("the state").connected);

        gate.store(true, Ordering::SeqCst);
        wait_for(&shared, "the frame to go out", |_| {
            sent.lock().expect("the messages").len() == 1
        });
        assert_eq!(
            sent.lock().expect("the messages")[0],
            Message::Binary(vec![7, 0, 8, 0])
        );
        speech.stop();
        speech.join();
    }

    #[test]
    fn stopping_while_connecting_ends_the_session_at_once() {
        let gate = Arc::new(AtomicBool::new(false));
        let connector = Scripted::new(vec![FakeSocket::new(&[])]).gated(Arc::clone(&gate));
        let urls = Arc::clone(&connector.urls);
        let (speech, shared) = start(connector, quick());
        wait_for(&shared, "the handshake", |_| {
            urls.lock().expect("the addresses").len() == 1
        });

        let started = Instant::now();
        speech.stop();
        speech.join();
        assert!(started.elapsed() < Duration::from_secs(5));
        let state = shared.lock().expect("the state").clone();
        assert!(!state.running);
        assert!(!state.connected);
        // The handshake was never finished, so nothing is retried.
        gate.store(true, Ordering::SeqCst);
        thread::sleep(Duration::from_millis(20));
        assert_eq!(urls.lock().expect("the addresses").len(), 1);
    }

    #[test]
    fn a_session_that_is_dropped_stops_itself() {
        let socket = FakeSocket::new(&[]);
        let closed = socket.closed();
        let connector = Scripted::new(vec![socket]);
        let urls = Arc::clone(&connector.urls);
        let shared = {
            let speech = Speech::start(Box::new(connector), StreamConfig::default(), "k", quick())
                .expect("the session starts");
            let shared = speech.shared();
            wait_for(&shared, "the connection", |state| state.connected);
            shared
        };
        wait_for(&shared, "the session to stop", |state| !state.running);
        assert!(closed.load(Ordering::SeqCst));
        // The owner is gone, so it is not retried.
        thread::sleep(Duration::from_millis(20));
        assert_eq!(urls.lock().expect("the addresses").len(), 1);
    }

    #[test]
    fn tinyasr_refuses_to_start_without_model_files() {
        let dir =
            std::env::temp_dir().join(format!("cloakiq-tinyasr-missing-{}", std::process::id()));
        match Speech::start_tinyasr(
            dir.join("nope.tzf"),
            dir.join("silero_vad.onnx"),
            "en".to_string(),
            quick(),
        ) {
            Ok(_) => panic!("a session without model files must not start"),
            Err(message) => assert_eq!(
                message,
                "TinyASR model files are missing \u{2014} download the speech model in Settings."
            ),
        }
    }

    #[test]
    fn tinyasr_stops_with_the_reason_when_the_model_is_damaged() {
        let dir =
            std::env::temp_dir().join(format!("cloakiq-tinyasr-damaged-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("the scratch directory");
        let asr = dir.join("pack.tzf");
        let vad = dir.join("silero_vad.onnx");
        std::fs::write(&asr, b"not a model").expect("the recognizer file");
        std::fs::write(&vad, b"not vad either").expect("the vad file");
        let speech =
            Speech::start_tinyasr(asr, vad, "en".to_string(), quick()).expect("the session starts");
        let shared = speech.shared();
        wait_for(&shared, "the session to stop", |state| {
            state.stopped.is_some()
        });
        let state = shared.lock().expect("the state").clone();
        assert!(!state.running);
        assert!(!state.connected);
        let reason = state.stopped.unwrap_or_default();
        assert!(
            reason.contains("TinyASR could not load its model"),
            "{reason}"
        );
        speech.stop();
        speech.join();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

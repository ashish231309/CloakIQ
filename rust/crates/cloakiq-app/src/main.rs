//! The CloakIQ window.
//!
//! Two things live here and nothing else. One is the machine: the one
//! implementation of `cloakiq_flow::Platform`, which is where the app
//! reaches Windows. The other is the bridge between the app and the
//! interface in `ui/main.slint`: it copies what the app knows into the `Ui`
//! global a few times a second, and turns what the user does into calls on
//! the app. Nothing is decided here.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

slint::include_modules!();

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::language::ColorScheme;
use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel, Weak};

use cloakiq_audio::pump;
use cloakiq_audio::socket::Connector;
use cloakiq_core::catalog::Provider;
use cloakiq_core::export::{self, LocalTime, TranscriptExport};
use cloakiq_core::keys::KeyTarget;
use cloakiq_core::languages::{self, LANGUAGES};
use cloakiq_core::provider::Http;
use cloakiq_core::shortcuts::{format_accelerator, Action, Fixed, Shortcuts};
use cloakiq_core::store::{Mode, Protector, Settings, Solution, WindowSize};
use cloakiq_core::VERSION;
use cloakiq_flow::format;
use cloakiq_flow::state::{
    self, DetectorEntry, ImportStep, NotesStatus, PageTurn, ResumeImport, Screen, State, Tab,
    TinyAsrDownload,
};
use cloakiq_flow::{App, Platform};
use cloakiq_win::audio::Loopback;
use cloakiq_win::clock;
use cloakiq_win::dpapi::{Crypt32, Dpapi};
use cloakiq_win::hotkeys::{self, Hotkey, Hotkeys};
use cloakiq_win::http::WinHttp;
use cloakiq_win::screen;
use cloakiq_win::socket::WinHttpConnector;
use cloakiq_win::window::{self, Inactive};
use cloakiq_win::{Stealth, Win32Affinity};

/// How often the interface is brought up to date.
const PAINT: Duration = Duration::from_millis(40);
/// How often the slower chores are done: the size of the window is
/// remembered, what was typed into the setup screen is written to disk, and
/// the capture exclusion is read back.
const CHORES: Duration = Duration::from_secs(1);
/// How long a screenshot waits for the window to be out of the way.
const HIDE_WAIT: Duration = Duration::from_millis(150);
/// How long a capture may take to open before it is given up on.
const CAPTURE_START: Duration = Duration::from_secs(5);
/// How long the window gets to say that it is hidden.
const HIDE_ANSWER: Duration = Duration::from_secs(1);
/// How many looks the window is given to exist before its being left off
/// the taskbar and out of captures is given up on.
const DRESS_LOOKS: u32 = 25;
/// The lines of a transcript the panel draws. The app keeps more for the
/// export and for the notes.
const VISIBLE_LINES: usize = 120;
/// The smallest window, in logical pixels, as `ui/main.slint` asks for it.
const MIN_WIDTH: f32 = 460.0;
const MIN_HEIGHT: f32 = 360.0;
/// The size a first run starts with.
const START_WIDTH: f32 = 700.0;
const START_HEIGHT: f32 = 600.0;
/// How far from the top of the work area a window is put when it opens.
const TOP_GAP: f32 = 80.0;

/// The resume fields, in the order the setup screen lists them: the key
/// they are stored under, the label, and whether they take more than a line.
const PROFILE_FIELDS: [(&str, &str, bool); 12] = [
    ("fullName", "Name", false),
    ("phone", "Phone", false),
    ("email", "Email", false),
    ("location", "Location", false),
    ("summary", "Summary", true),
    ("skills", "Skills", true),
    ("experience", "Experience", true),
    ("projects", "Projects", true),
    ("education", "Education", true),
    ("certifications", "Certifications", true),
    ("github", "GitHub", false),
    ("linkedin", "LinkedIn", false),
];

/// A lock that is taken even when the thread that held it panicked.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A folder the environment names, when it does.
fn folder(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Runs what may wait on a thread of its own, so that the window never
/// stops drawing while a sound card or a disk is slow.
fn off_thread(name: &str, work: impl FnOnce() + Send + 'static) {
    if let Err(error) = thread::Builder::new().name(name.to_string()).spawn(work) {
        eprintln!("[CloakIQ] {name} could not be started: {error}");
    }
}

/// A number that changes when the bytes it is given change, so that a list
/// is only built again when what it shows has changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Digest(u64);

impl Digest {
    fn new() -> Digest {
        Digest(0xcbf2_9ce4_8422_2325)
    }

    fn bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn number(&mut self, value: u64) {
        self.bytes(&value.to_le_bytes());
    }

    fn text(&mut self, text: &str) {
        self.bytes(text.as_bytes());
        // The end of the text, so that two texts that run into each other
        // are not taken for one.
        self.bytes(&[0xff]);
    }
}

// ── The machine ─────────────────────────────────────────────────────────────

/// What a press of a shortcut calls, from the thread that listens for them.
type HotkeyHandler = Arc<dyn Fn(Hotkey) + Send + Sync>;

/// This machine.
struct Windows {
    /// One client for every provider request the app makes.
    http: Arc<WinHttp>,
    /// The shortcuts that work while another window has the focus.
    hotkeys: Mutex<Option<Hotkeys>>,
    handler: Mutex<Option<HotkeyHandler>>,
    /// The window, for the things only it can do: hide and show.
    window: Mutex<Weak<MainWindow>>,
}

impl Windows {
    fn new() -> Result<Windows, String> {
        let http = WinHttp::new()
            .map_err(|error| format!("the HTTP client could not be opened: {error:?}"))?;
        Ok(Windows {
            http: Arc::new(http),
            hotkeys: Mutex::new(None),
            handler: Mutex::new(None),
            window: Mutex::new(Weak::default()),
        })
    }

    fn set_window(&self, window: Weak<MainWindow>) {
        *lock(&self.window) = window;
    }

    fn set_handler(&self, handler: HotkeyHandler) {
        *lock(&self.handler) = Some(handler);
    }

    /// Gives every shortcut back.
    fn stop_hotkeys(&self) {
        *lock(&self.hotkeys) = None;
    }
}

impl Platform for Windows {
    fn http(&self) -> Arc<dyn Http + Send + Sync> {
        Arc::clone(&self.http) as Arc<dyn Http + Send + Sync>
    }

    fn connector(&self) -> Box<dyn Connector + Send> {
        Box::new(WinHttpConnector::new())
    }

    fn protector(&self) -> Arc<dyn Protector + Send + Sync> {
        Arc::new(Dpapi::new(Crypt32))
    }

    fn app_data(&self) -> PathBuf {
        folder("APPDATA").unwrap_or_else(|| PathBuf::from("."))
    }

    fn downloads(&self) -> PathBuf {
        folder("USERPROFILE")
            .map(|home| home.join("Downloads"))
            .unwrap_or_else(|| self.app_data())
    }

    /// Takes the window out of the picture, as the Electron app does before
    /// every capture, and puts it back without giving it the focus.
    fn screenshot(&self) -> Result<String, String> {
        let weak = lock(&self.window).clone();
        let was_visible = hide_for_capture(&weak);
        thread::sleep(HIDE_WAIT);
        let shot = screen::capture()
            .map_err(|error| error.to_string())
            .and_then(|frame| frame.to_data_url().map_err(|error| error.to_string()));
        if was_visible {
            show_inactive(&weak);
        }
        shot
    }

    /// Opens the loopback capture of the default playback device on a thread
    /// of its own and sends what it reads to `audio`. Opening is waited for,
    /// so that a sound card that is not there is reported as a failure to
    /// start rather than as silence. A capture that takes too long to open
    /// is told to stop as soon as it has.
    fn capture(&self, audio: Sender<Vec<i16>>, stop: Arc<AtomicBool>) -> Result<(), String> {
        let (opened, started) = mpsc::channel::<Result<(), String>>();
        let cancel = Arc::clone(&stop);
        thread::Builder::new()
            .name(String::from("cloakiq-capture"))
            .spawn(move || {
                let mut loopback = match Loopback::open() {
                    Ok(loopback) => {
                        let _ = opened.send(Ok(()));
                        loopback
                    }
                    Err(error) => {
                        let _ = opened.send(Err(error.to_string()));
                        return;
                    }
                };
                let rate = loopback.format().sample_rate;
                if let Err(error) = pump::run(rate, |wait| loopback.read(wait), &audio, &stop) {
                    eprintln!("[CloakIQ] the audio capture stopped: {error}");
                }
            })
            .map_err(|error| format!("the audio capture could not be started: {error}"))?;
        match started.recv_timeout(CAPTURE_START) {
            Ok(Ok(())) => Ok(()),
            Ok(Err(reason)) => Err(format!(
                "Couldn't start listening — check Windows Sound Settings for a working default \
                 playback device, then try again. ({reason})"
            )),
            Err(_) => {
                cancel.store(true, Ordering::SeqCst);
                Err(String::from(
                    "Couldn't start listening — the audio capture did not start.",
                ))
            }
        }
    }

    fn local_time(&self, ts: f64) -> LocalTime {
        clock::local_time(ts)
    }

    fn apply_shortcuts(&self, bindings: &Shortcuts) -> Result<Vec<String>, String> {
        let handler = lock(&self.handler)
            .clone()
            .ok_or_else(|| String::from("the shortcut handler is not set"))?;
        let mut slot = lock(&self.hotkeys);
        let failed = match slot.as_mut() {
            Some(hotkeys) => hotkeys.update(bindings)?.failed_actions(),
            None => {
                let hotkeys = Hotkeys::start_entries(hotkeys::entries(bindings), handler)?;
                let failed = hotkeys.report().failed_actions();
                *slot = Some(hotkeys);
                failed
            }
        };
        Ok(failed
            .into_iter()
            .map(|action| action.label().to_string())
            .collect())
    }
}

// ── The window ──────────────────────────────────────────────────────────────

/// The window handle Windows gave the window, once there is one.
fn hwnd(window: &MainWindow) -> Option<isize> {
    let outer = window.window().window_handle();
    let handle = outer.window_handle().ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(win32) => Some(win32.hwnd.get()),
        _ => None,
    }
}

/// Shows the window without giving it the keyboard focus.
fn show_quietly(window: &MainWindow) {
    let shown = match hwnd(window) {
        Some(handle) => {
            // Off the taskbar before the window is shown: a window first
            // shown as an ordinary window gets a taskbar button, and the
            // shell does not always take it away again.
            if !window::is_tool_window(handle) {
                window::hide_from_taskbar(handle);
            }
            let _inactive = Inactive::begin(handle);
            window.show()
        }
        None => window.show(),
    };
    if let Err(error) = shown {
        eprintln!("[CloakIQ] the window could not be shown: {error}");
    } else {
        // A fresh show — above all one right after the capture exclusion
        // went on — can be left by the compositor showing a blank frame
        // until the next repaint; ask for one now rather than wait for
        // something to change on screen.
        window.window().request_redraw();
    }
}

/// Shows the window from any thread.
fn show_inactive(weak: &Weak<MainWindow>) {
    let _ = weak.upgrade_in_event_loop(|window| show_quietly(&window));
}

/// Hides the window for a moment, and says whether it was showing.
fn hide_for_capture(weak: &Weak<MainWindow>) -> bool {
    // On the window's own thread nothing has to be handed over, and nothing
    // may be waited for: the loop that would answer is this one.
    if let Some(window) = weak.upgrade() {
        let was_visible = window.window().is_visible();
        if was_visible {
            let _ = window.hide();
        }
        return was_visible;
    }
    let (hidden, was_visible) = mpsc::channel();
    let asked = weak.upgrade_in_event_loop(move |window| {
        let was_visible = window.window().is_visible();
        if was_visible {
            let _ = window.hide();
        }
        let _ = hidden.send(was_visible);
    });
    if asked.is_err() {
        return false;
    }
    was_visible.recv_timeout(HIDE_ANSWER).unwrap_or(false)
}

/// Makes the window a tool window and leaves it out of captures, once, as
/// soon as Windows has made it. Windows gives a window that is showing a
/// taskbar button, and takes it away only when the window is not showing,
/// so the window is put away for as long as this takes. The answer says
/// whether it is done.
fn dress(
    window: &MainWindow,
    stealth: &RefCell<Stealth<Win32Affinity>>,
    done: &Cell<bool>,
) -> bool {
    if done.get() {
        return true;
    }
    let Some(handle) = hwnd(window) else {
        return false;
    };
    done.set(true);
    let was_visible = window.window().is_visible();
    let _ = window.hide();
    let off_taskbar = window::hide_from_taskbar(handle);
    let applied = stealth.borrow_mut().apply(handle);
    eprintln!("[CloakIQ] capture exclusion: {applied:?}");
    if off_taskbar {
        startup_note("window dressed: off the taskbar and out of captures");
    } else {
        startup_note("the window would not come off the taskbar");
        eprintln!("[CloakIQ] the window would not come off the taskbar");
    }
    if was_visible {
        show_quietly(window);
    }
    true
}

/// Puts the window where it was left, or in the middle of the top of the
/// screen on a first run.
fn place(app: &App, window: &MainWindow) {
    let saved = app.lock().window_size;
    let handle = window.window();
    // The window has not been made yet, so it cannot say how it is scaled;
    // the display it is put on says.
    let scale = screen::primary_scale_factor().max(0.1);
    let (width, height) = saved.map_or((START_WIDTH, START_HEIGHT), |size| {
        (size.width as f32, size.height as f32)
    });
    let wanted = (
        (width * scale).round() as i32,
        (height * scale).round() as i32,
    );
    let smallest = (
        (MIN_WIDTH * scale).round() as i32,
        (MIN_HEIGHT * scale).round() as i32,
    );
    let (x, y, width, height) = match screen::primary_work_area() {
        Some(area) => {
            let x = area.left + (area.width() - wanted.0) / 2;
            let y = area.top + (TOP_GAP * scale).round() as i32;
            screen::fit(area, x, y, wanted.0, wanted.1, smallest.0, smallest.1)
        }
        None => (0, 0, wanted.0.max(smallest.0), wanted.1.max(smallest.1)),
    };
    handle.set_size(slint::PhysicalSize::new(width as u32, height as u32));
    handle.set_position(slint::PhysicalPosition::new(x, y));
}

/// Moves or resizes the window by one press of a fixed shortcut.
fn nudge(window: &MainWindow, fixed: Fixed) {
    let handle = window.window();
    let scale = handle.scale_factor().max(0.1);
    let (dx, dy) = fixed.step();
    let dx = (dx as f32 * scale).round() as i32;
    let dy = (dy as f32 * scale).round() as i32;
    let position = handle.position();
    match fixed {
        Fixed::MoveUp | Fixed::MoveDown | Fixed::MoveLeft | Fixed::MoveRight => {
            handle.set_position(slint::PhysicalPosition::new(
                position.x + dx,
                position.y + dy,
            ));
        }
        _ => {
            let size = handle.size();
            let smallest = (
                (MIN_WIDTH * scale).round() as i32,
                (MIN_HEIGHT * scale).round() as i32,
            );
            let wanted = (size.width as i32 + dx, size.height as i32 + dy);
            let (x, y, width, height) = match hwnd(window).and_then(screen::work_area) {
                Some(area) => screen::fit(
                    area, position.x, position.y, wanted.0, wanted.1, smallest.0, smallest.1,
                ),
                None => (
                    position.x,
                    position.y,
                    wanted.0.max(smallest.0),
                    wanted.1.max(smallest.1),
                ),
            };
            handle.set_size(slint::PhysicalSize::new(width as u32, height as u32));
            if x != position.x || y != position.y {
                handle.set_position(slint::PhysicalPosition::new(x, y));
            }
        }
    }
}

/// What a press of a shortcut does. It runs on the shortcut thread, which
/// cannot listen while it is running, so nothing here waits.
fn on_action(app: &App, weak: &Weak<MainWindow>, action: Action) {
    match action {
        Action::CaptureAndSolve => {
            let app = app.clone();
            off_thread("cloakiq-capture", move || app.capture_and_solve());
        }
        Action::Solve => {
            show_inactive(weak);
            app.solve();
        }
        Action::ToggleVisibility => {
            let _ = weak.upgrade_in_event_loop(|window| {
                if window.window().is_visible() {
                    let _ = window.hide();
                } else {
                    show_quietly(&window);
                }
            });
        }
        // Start Over keeps the interview screen: the call is saved, its
        // notes are written, and the next one starts clean. Saving waits on
        // the disk, so it is not this thread that does it.
        Action::StartOver => {
            let app = app.clone();
            off_thread("cloakiq-session", move || app.finish_session(false));
        }
        Action::NextQuestion => app.turn_page(PageTurn::Newest),
        Action::ManualSend => app.manual_send(),
        Action::PrevQuestion => app.turn_page(PageTurn::Prev),
        Action::NextQuestionPage => app.turn_page(PageTurn::Next),
    }
}

/// The handler the shortcut thread calls. A press is not the user touching
/// the window: it does not hold back an automatic answer.
fn hotkey_handler(app: App, weak: Weak<MainWindow>) -> HotkeyHandler {
    Arc::new(move |hotkey| match hotkey {
        Hotkey::Action(action) | Hotkey::Legacy(action) => on_action(&app, &weak, action),
        Hotkey::Fixed(fixed) => {
            let _ = weak.upgrade_in_event_loop(move |window| nudge(&window, fixed));
        }
    })
}

/// Writes down what was typed, stops everything that runs in the background
/// and ends the event loop.
fn quit(app: &App, bridge: &Rc<RefCell<Bridge>>) {
    flush_keys(app, bridge);
    keep_setup(app, bridge);
    app.shutdown();
    let _ = slint::quit_event_loop();
}

// ── What the interface is told ──────────────────────────────────────────────

/// A list the interface draws, kept in step with what the app holds.
struct List<T> {
    model: Rc<VecModel<T>>,
    /// What the list shows, row for row.
    shown: Vec<T>,
}

impl<T: Clone + PartialEq + 'static> List<T> {
    fn new() -> List<T> {
        List {
            model: Rc::new(VecModel::default()),
            shown: Vec::new(),
        }
    }

    /// Makes the list show `next`. Rows that are the same are left alone,
    /// so that what the user is typing into is not taken away; rows added
    /// at the end are added; anything else makes the list again when
    /// `rebuild` is asked for, and is patched in place otherwise.
    fn sync(&mut self, next: Vec<T>, rebuild: bool) {
        if next == self.shown {
            return;
        }
        let kept = next.len() >= self.shown.len() && next[..self.shown.len()] == self.shown[..];
        if kept && !rebuild {
            for row in &next[self.shown.len()..] {
                self.model.push(row.clone());
            }
        } else if next.len() == self.shown.len() && !rebuild {
            for (index, row) in next.iter().enumerate() {
                if *row != self.shown[index] {
                    self.model.set_row_data(index, row.clone());
                }
            }
        } else {
            self.model.set_vec(next.clone());
        }
        self.shown = next;
    }
}

/// The lists the interface draws.
struct Lists {
    transcript: List<Line>,
    answer: List<Block>,
    chat: List<ChatLine>,
    keys: List<KeyRow>,
    shortcuts: List<ShortcutRow>,
    history: List<HistoryRow>,
    history_lines: List<HistoryLine>,
    session_fields: List<Field>,
    profile_fields: List<Field>,
    sheet_items: List<SharedString>,
}

impl Lists {
    fn new() -> Lists {
        Lists {
            transcript: List::new(),
            answer: List::new(),
            chat: List::new(),
            keys: List::new(),
            shortcuts: List::new(),
            history: List::new(),
            history_lines: List::new(),
            session_fields: List::new(),
            profile_fields: List::new(),
            sheet_items: List::new(),
        }
    }

    /// Hands every list to the interface, which keeps it.
    fn attach(&self, ui: &Ui) {
        ui.set_transcript(ModelRc::from(Rc::clone(&self.transcript.model)));
        ui.set_answer(ModelRc::from(Rc::clone(&self.answer.model)));
        ui.set_chat(ModelRc::from(Rc::clone(&self.chat.model)));
        ui.set_keys(ModelRc::from(Rc::clone(&self.keys.model)));
        ui.set_shortcuts(ModelRc::from(Rc::clone(&self.shortcuts.model)));
        ui.set_history(ModelRc::from(Rc::clone(&self.history.model)));
        ui.set_history_lines(ModelRc::from(Rc::clone(&self.history_lines.model)));
        ui.set_session_fields(ModelRc::from(Rc::clone(&self.session_fields.model)));
        ui.set_profile_fields(ModelRc::from(Rc::clone(&self.profile_fields.model)));
        ui.set_sheet_items(ModelRc::from(Rc::clone(&self.sheet_items.model)));
    }
}

/// What the user set up for the session, until the session starts.
#[derive(Debug, Clone, Default)]
struct Form {
    mode: Mode,
    company: String,
    position: String,
    instructions: String,
}

impl Form {
    /// Takes what was typed into a field of the session form.
    fn set(&mut self, id: &str, text: &str) {
        match id {
            "company" => self.company = text.to_string(),
            "position" => self.position = text.to_string(),
            "instructions" => self.instructions = text.to_string(),
            _ => {}
        }
    }

    /// A job interview needs to know where and for what.
    fn ready(&self) -> bool {
        self.mode == Mode::Call
            || (!self.company.trim().is_empty() && !self.position.trim().is_empty())
    }
}

/// What a row of the list that opens over the window stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Choice {
    Language(&'static str),
    Provider(&'static str),
    Model(&'static str),
    /// The speech engine: "deepgram" or "tinyasr".
    Engine(&'static str),
    Font(u32),
    /// A row of the file list: a file to read, or a folder to open.
    File {
        name: String,
        dir: bool,
    },
    /// A place to jump to from the file list: the user's own folders, an
    /// empty path for "This PC" (the drives), or a drive itself.
    Place {
        name: String,
        path: PathBuf,
    },
}

/// Which feature a file picked from the list is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pick {
    Resume,
    Chat,
}

/// The list that opens over the window.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Sheet {
    kind: &'static str,
    title: String,
    choices: Vec<Choice>,
    /// The row that is in use. Files have no row in use: the largest
    /// possible index keeps every row unhighlighted.
    current: usize,
    /// The folder the file list shows, while it is open.
    dir: Option<PathBuf>,
    /// Who a picked file is for.
    pick: Option<Pick>,
}

/// The lists that have to be made again on the next look whatever changed:
/// a row the user typed into has stopped following the app, and only a new
/// row shows what the app holds.
#[derive(Debug, Clone, Copy, Default)]
struct Rebuild {
    fields: bool,
    keys: bool,
    shortcuts: bool,
}

/// What the window is keeping an eye on: the size it has now, and for how
/// many looks it has had it.
struct SizeWatch {
    seen: Option<(u32, u32)>,
    still: u32,
}

/// Everything the bridge keeps between two looks at the app.
struct Bridge {
    form: Form,
    /// The user typed into the setup screen: it is written to disk when the
    /// screen is left, and a second later at the latest.
    setup_typed: bool,
    /// What the user last typed into a key, by key, that the app has not
    /// been given yet.
    pending_keys: BTreeMap<String, String>,
    sheet: Option<Sheet>,
    /// The resume error last written to the startup log, so each failure
    /// is recorded once, with the reason the card shows.
    resume_error_seen: String,
    /// The shortcut being recorded: the action's key, and the channel the
    /// recording thread answers on — the combination it heard, or nothing
    /// when the press was cancelled with Esc.
    recording: Option<String>,
    record_rx: Option<std::sync::mpsc::Receiver<Option<String>>>,
    /// What the user last typed into a row that follows the app, by row.
    /// Slint stops following the app for a row once it has been typed into,
    /// so the text is remembered here and the row is made again when the
    /// app comes to hold something else.
    edited: BTreeMap<String, String>,
    force: Rebuild,
    lists: Lists,
    last_live: String,
    live_rev: i32,
    /// The meeting that was last detected, for when it has ended.
    meeting_name: String,
    /// What the lists that are not rebuilt on every look were last built
    /// from.
    transcript_seen: Option<(usize, Digest)>,
    answer_seen: Option<(String, Digest)>,
    chat_seen: Option<(usize, Digest)>,
    history_seen: Option<Digest>,
    detector_seen: Option<(usize, u64, u64)>,
    size: SizeWatch,
}

impl Bridge {
    fn new(ui: &Ui, st: &State) -> Bridge {
        let lists = Lists::new();
        lists.attach(ui);
        ui.set_version(VERSION.into());
        let first_name = st
            .profile
            .as_ref()
            .and_then(|profile| profile.full_name.split_whitespace().next())
            .filter(|name| !name.is_empty());
        ui.set_greeting(match first_name {
            Some(name) => format!("Welcome back, {name}").into(),
            None => "Ready when you are".into(),
        });
        Bridge {
            form: Form {
                instructions: st.settings.custom_instructions.clone(),
                ..Form::default()
            },
            setup_typed: false,
            pending_keys: BTreeMap::new(),
            sheet: None,
            resume_error_seen: String::new(),
            recording: None,
            record_rx: None,
            edited: BTreeMap::new(),
            force: Rebuild::default(),
            lists,
            last_live: String::new(),
            live_rev: 0,
            meeting_name: String::new(),
            transcript_seen: None,
            answer_seen: None,
            chat_seen: None,
            history_seen: None,
            detector_seen: None,
            size: SizeWatch {
                seen: None,
                still: 0,
            },
        }
    }
}

/// What a row that follows the app shows: what the user last typed, while
/// that is what the app holds, and the app's own value otherwise. The
/// second answer says the row has to be made again.
fn typed(edited: &mut BTreeMap<String, String>, row: String, value: &str) -> (String, bool) {
    match edited.get(&row) {
        Some(text) if text.trim() == value.trim() => (text.trim().to_string(), false),
        Some(_) => {
            edited.remove(&row);
            (value.to_string(), true)
        }
        None => (value.to_string(), false),
    }
}

/// The name of a model, with how long it took to answer when that has been
/// measured.
fn model_label(provider: Provider, id: &str, settings: &Settings) -> String {
    let name = provider
        .models()
        .iter()
        .find(|model| model.id == id)
        .map_or(id, |model| model.name);
    let speed = settings
        .model_speed
        .get(&format!("{}:{}", provider.name(), id));
    match speed {
        Some(ms) => format!("{name} · {}", state::format_seconds(Some(*ms))),
        None => name.to_string(),
    }
}

/// What a row of the list over the window says.
fn choice_label(choice: &Choice, st: &State) -> SharedString {
    match choice {
        Choice::Language(code) => languages::language_name(code).into(),
        Choice::Provider(name) => Provider::from_name(name)
            .map_or(*name, Provider::label)
            .into(),
        Choice::Model(id) => {
            let provider =
                Provider::from_name(&st.settings.active_provider).unwrap_or(Provider::Groq);
            model_label(provider, id, &st.settings).into()
        }
        Choice::Engine(code) => {
            if *code == "tinyasr" {
                "TinyASR (this computer)".into()
            } else {
                "Deepgram (online)".into()
            }
        }
        Choice::Font(size) => format!("{size} px").into(),
        Choice::File { name, dir } => if *dir {
            format!("{name}/")
        } else {
            name.clone()
        }
        .into(),
        Choice::Place { name, .. } => name.clone().into(),
    }
}

/// Whether listening can start: a Deepgram key for the cloud engine,
/// or the downloaded model for the chosen language on-device.
fn speech_ready(settings: &Settings, dir: &std::path::Path) -> bool {
    if settings.transcription_engine.trim() == "tinyasr" {
        let language = cloakiq_core::tinyasr::session_language(&settings.tinyasr_language);
        cloakiq_core::tinyasr::pack_for_language(&language)
            .is_some_and(|pack| cloakiq_core::tinyasr::is_ready(dir, pack))
    } else {
        !settings.deepgram_api_key.trim().is_empty()
    }
}

/// The TinyASR card's words: whether the model for the chosen
/// language is here, how big the models are, and how a download is
/// going. (ready, status, downloading, download status)
fn tinyasr_status(
    dir: &std::path::Path,
    settings: &Settings,
    download: Option<&TinyAsrDownload>,
) -> (bool, String, bool, String) {
    use cloakiq_core::tinyasr;
    let language = tinyasr::session_language(&settings.tinyasr_language);
    let pack = tinyasr::pack_for_language(&language);
    let ready = pack.is_some_and(|pack| tinyasr::is_ready(dir, pack));
    let downloading = download.is_some_and(|download| !download.done);
    let status = if ready {
        let label = tinyasr::pack_label(pack.expect("a ready model has a pack"));
        format!(
            "The {label} model is downloaded ({} MB) and recognizes speech on this computer.",
            tinyasr::model_bytes(dir) / 1_000_000
        )
    } else if let Some(pack) = pack {
        let label = tinyasr::pack_label(pack);
        match tinyasr::downloaded_packs(dir).first() {
            Some(other) => format!(
                "A {} model is downloaded, but this language uses the {label} pack.",
                tinyasr::pack_label(other)
            ),
            None => format!("No model downloaded yet. The {label} pack is free, about 32 MB."),
        }
    } else {
        "TinyASR has no model for this language. Deepgram covers it.".to_string()
    };
    let download_status = match download {
        Some(download) if downloading => format!(
            "Downloading… {:.1} MB received",
            download.received as f64 / 1_000_000.0
        ),
        Some(download) => match &download.error {
            Some(error) => format!("Download failed: {error}"),
            None if ready => "Download complete.".to_string(),
            None => String::new(),
        },
        None => String::new(),
    };
    (ready, status, downloading, download_status)
}

/// The rows of the history list.
fn history_rows(entries: &[Solution], clock: &dyn export::Clock) -> Vec<HistoryRow> {
    entries
        .iter()
        .map(|entry| {
            let when = clock.local_time(entry.timestamp);
            let mut when = format!(
                "{:04}-{:02}-{:02} {:02}:{:02}",
                when.year, when.month, when.day, when.hour, when.minute
            );
            if entry.duration_seconds.is_some_and(|seconds| seconds > 0.0) {
                when.push_str(" · ");
                when.push_str(&export::format_duration(entry.duration_seconds));
            }
            let title = entry
                .company_name
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .unwrap_or("Interview Session");
            let mut detail = Vec::new();
            if let Some(position) = entry
                .position
                .as_deref()
                .map(str::trim)
                .filter(|position| !position.is_empty())
            {
                detail.push(position.to_string());
            }
            detail.push(match entry.qa_history.len() {
                0 => String::from("no answers"),
                1 => String::from("1 answer"),
                answers => format!("{answers} answers"),
            });
            if entry.notes.is_some() {
                detail.push(String::from("notes"));
            }
            HistoryRow {
                id: entry.id.clone().into(),
                initial: title
                    .chars()
                    .next()
                    .map(|letter| letter.to_ascii_uppercase().to_string())
                    .unwrap_or_default()
                    .into(),
                title: title.into(),
                when: when.into(),
                detail: detail.join(" · ").into(),
            }
        })
        .collect()
}

/// A saved session as the history screen shows it: the heading, and one
/// row per spoken line with who said it, so the interviewer's questions
/// and the answers are told apart at a glance.
struct HistoryDetail {
    title: String,
    sub: String,
    meta: String,
    notes: String,
    lines: Vec<HistoryLine>,
}

fn history_detail(entry: &Solution, clock: &dyn export::Clock) -> HistoryDetail {
    let input = TranscriptExport {
        started_at: entry.timestamp,
        duration_seconds: entry.duration_seconds,
        company_name: entry.company_name.clone(),
        position: entry.position.clone(),
        transcript: entry.transcript.clone(),
        qa: entry.qa_history.clone(),
        mode: entry.mode.unwrap_or_default(),
    };
    let text = export::build_transcript_text(&input, clock);
    let mut lines: Vec<HistoryLine> = Vec::new();
    for raw in text.lines() {
        let spoken = raw.strip_prefix('[').and_then(|rest| {
            let (when, rest) = rest.split_once("] ")?;
            let (speaker, body) = rest.split_once(": ")?;
            Some((when, speaker, body))
        });
        match spoken {
            Some((when, speaker, body)) => {
                let kind = match speaker {
                    "Interviewer" => "interviewer",
                    "AI" => "ai",
                    "You" => "you",
                    _ => "other",
                };
                lines.push(HistoryLine {
                    when: when.into(),
                    speaker: speaker.into(),
                    body: body.into(),
                    kind: kind.into(),
                });
            }
            // A line of a multi-line answer: it belongs to the line above.
            _ => {
                if let Some(last) = lines.last_mut() {
                    if !raw.is_empty() {
                        last.body = format!("{}\n{raw}", last.body).into();
                    }
                }
            }
        }
    }
    let when = clock.local_time(entry.timestamp);
    let mut meta = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        when.year, when.month, when.day, when.hour, when.minute
    );
    if entry.duration_seconds.is_some_and(|seconds| seconds > 0.0) {
        meta.push_str(" \u{00b7} ");
        meta.push_str(&export::format_duration(entry.duration_seconds));
    }
    let answers = match entry.qa_history.len() {
        0 => String::from("no answers"),
        1 => String::from("1 answer"),
        count => format!("{count} answers"),
    };
    meta.push_str(" \u{00b7} ");
    meta.push_str(&answers);
    HistoryDetail {
        title: entry
            .company_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or("Interview Session")
            .to_string(),
        sub: entry
            .position
            .as_deref()
            .map(str::trim)
            .filter(|position| !position.is_empty())
            .unwrap_or_default()
            .to_string(),
        meta,
        notes: entry.notes.clone().unwrap_or_default(),
        lines,
    }
}

/// The detector's log as the settings screen shows it: one line a verdict,
/// as `formatDetectorLog` in `src/lib/detectorLog.ts` writes it.
fn detector_log_text(entries: &[DetectorEntry], clock: &dyn export::Clock) -> String {
    entries
        .iter()
        .map(|entry| {
            let time = clock.local_time(entry.at as f64);
            let verdict = if entry.verdict.is_question {
                "ASK"
            } else {
                "skip"
            };
            let mut flags = vec![
                entry.verdict.reason.as_str().to_string(),
                format!("{}%", (entry.verdict.confidence * 100.0).round()),
                String::from(if entry.verdict.complete {
                    "finished"
                } else {
                    "fragment"
                }),
            ];
            if entry.context.after_answer {
                flags.push(String::from("after-answer"));
            }
            if entry.context.early_in_call {
                flags.push(String::from("early"));
            }
            if let Some(confidence) = entry.context.confidence {
                flags.push(format!("asr {}%", (confidence * 100.0).round()));
            }
            if entry.manual {
                flags.push(String::from("CTRL+0"));
            }
            format!(
                "{:02}:{:02}:{:02}  {}  [{}]  {}",
                time.hour,
                time.minute,
                (entry.at / 1000) % 60,
                verdict,
                flags.join(" | "),
                entry.text
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Everything the interface is told, read from the app in one go so that
/// the lock on the app is held for as short a time as possible. The lists
/// are `None` when what they show has not changed since the last look.
struct View {
    screen: &'static str,
    back: &'static str,
    clock: String,
    error: String,
    notice: String,
    conflict: String,
    store_error: String,
    providers_ready: i32,
    speech_ready: bool,
    transcription_engine: String,
    tinyasr_ready: bool,
    tinyasr_status: String,
    tinyasr_downloading: bool,
    tinyasr_download_status: String,
    notes_status: &'static str,
    notes_text: String,
    notes_error: String,
    history_count: i32,
    history: Option<Vec<HistoryRow>>,
    history_selected: String,
    history_detail: Option<HistoryDetail>,
    mode: &'static str,
    session_ready: bool,
    session_fields: Vec<Field>,
    profile_fields: Vec<Field>,
    rebuild_fields: bool,
    keys: Vec<KeyRow>,
    rebuild_keys: bool,
    provider_label: String,
    model_label: String,
    language_name: String,
    language_short: String,
    auto_ai: bool,
    auto_switch: bool,
    hedge: bool,
    auto_jump: bool,
    auto_scroll: bool,
    auto_start_meetings: bool,
    detector_log: bool,
    font_size: i32,
    opacity: f32,
    shortcuts: Vec<ShortcutRow>,
    rebuild_shortcuts: bool,
    detector_log_text: Option<String>,
    import_status: String,
    audio_status: String,
    tab: &'static str,
    settings_open: bool,
    speaker: &'static str,
    live_active: bool,
    live_state: &'static str,
    reconnecting: bool,
    live_warning: String,
    live_text: String,
    transcript: Option<Vec<Line>>,
    question: String,
    page_id: String,
    answer: Option<Vec<Block>>,
    answer_length: i32,
    page_pending: bool,
    page_streaming: bool,
    latency: String,
    page_number: i32,
    page_count: i32,
    newer: i32,
    chat: Option<Vec<ChatLine>>,
    chat_streaming: bool,
    chat_length: i32,
    export_status: String,
    /// The resume card: which state it shows and what it holds.
    resume_state: &'static str,
    resume_step: &'static str,
    resume_file: String,
    resume_provider: String,
    resume_note: String,
    resume_error: String,
    resume_retryable: bool,
    /// The files waiting to go with the next chat message.
    attachments: Vec<Chip>,
    attach_error: String,
    attachments_truncated: bool,
    meeting_open: bool,
    meeting_name: String,
    meeting_ended: bool,
    /// What the list over the window shows: its kind, its title, the row in
    /// use and its rows.
    sheet: Option<(&'static str, String, i32, Vec<SharedString>)>,
}

impl View {
    fn of(
        st: &State,
        bridge: &mut Bridge,
        clock: &dyn export::Clock,
        tinyasr_dir: &std::path::Path,
    ) -> View {
        let Bridge {
            form,
            sheet,
            edited,
            force,
            pending_keys,
            transcript_seen,
            answer_seen,
            chat_seen,
            history_seen,
            detector_seen,
            meeting_name: last_meeting,
            ..
        } = bridge;
        let force = std::mem::take(force);
        let settings = &st.settings;
        let now = state::now_ms();
        let (tinyasr_ready, tinyasr_status, tinyasr_downloading, tinyasr_download_status) =
            tinyasr_status(tinyasr_dir, settings, st.tinyasr_download.as_ref());
        // The language the pickers name is the one the engine in use
        // listens for.
        let shown_language = if settings.transcription_engine.trim() == "tinyasr" {
            &settings.tinyasr_language
        } else {
            &settings.deepgram_language
        };

        let mut digest = Digest::new();
        digest.number(st.history.len() as u64);
        for entry in &st.history {
            digest.number(entry.timestamp.to_bits());
            digest.number(entry.qa_history.len() as u64);
            digest.number(entry.transcript.len() as u64);
            digest.number(entry.notes.as_ref().map_or(0, |notes| notes.len() as u64));
        }
        digest.text(st.history_selected.as_deref().unwrap_or(""));
        let (history, history_detail) = if Some(digest) == *history_seen {
            (None, None)
        } else {
            *history_seen = Some(digest);
            let selected = st
                .history
                .iter()
                .find(|entry| st.history_selected.as_deref() == Some(entry.id.as_str()));
            (
                Some(history_rows(&st.history, clock)),
                selected.map(|entry| history_detail(entry, clock)),
            )
        };

        let detector_key = (
            st.detector_log.len(),
            st.detector_log.first().map_or(0, |entry| entry.at),
            st.detector_log.last().map_or(0, |entry| entry.at),
        );
        let detector_log_text = if Some(detector_key) == *detector_seen {
            None
        } else {
            *detector_seen = Some(detector_key);
            Some(detector_log_text(&st.detector_log, clock))
        };

        let call = form.mode == Mode::Call;
        let mut rebuild_fields = force.fields;
        let mut field = |id: &str, label: &str, value: &str, multiline: bool| -> Field {
            let (value, rebuild) = typed(edited, format!("field:{id}"), value);
            rebuild_fields |= rebuild;
            Field {
                id: id.into(),
                label: label.into(),
                value: value.into(),
                multiline,
            }
        };
        let session_fields = vec![
            field(
                "company",
                if call { "With (optional)" } else { "Company *" },
                &form.company,
                false,
            ),
            field(
                "position",
                if call {
                    "About (optional)"
                } else {
                    "Position *"
                },
                &form.position,
                false,
            ),
            field(
                "instructions",
                "Custom Instructions",
                &form.instructions,
                true,
            ),
        ];
        let profile = st.profile.as_ref();
        let profile_fields = PROFILE_FIELDS
            .iter()
            .map(|(id, label, multiline)| {
                field(
                    id,
                    label,
                    profile.map_or("", |profile| profile.field(id)),
                    *multiline,
                )
            })
            .collect();

        let mut rebuild_keys = force.keys;
        let keys = KeyTarget::ALL
            .into_iter()
            .map(|target| {
                let id = target.id();
                let (stored, enabled) = match target {
                    KeyTarget::Deepgram => (settings.deepgram_api_key.as_str(), true),
                    KeyTarget::Ai(provider) => (
                        settings.api_key(provider),
                        !settings.is_disabled(provider.name()),
                    ),
                };
                // What was typed a moment ago is what the row shows until
                // the app has been given it.
                let stored = pending_keys.get(id).map_or(stored, String::as_str);
                let (key, rebuild) = typed(edited, format!("key:{id}"), stored);
                rebuild_keys |= rebuild;
                let test = st.key_tests.get(id);
                KeyRow {
                    id: id.into(),
                    label: if stored.trim().is_empty() {
                        target.label().into()
                    } else {
                        format!("{} ✓", target.label()).into()
                    },
                    key: key.into(),
                    status: test
                        .map(|test| test.message.as_str())
                        .unwrap_or_default()
                        .into(),
                    ok: test.is_some_and(|test| test.ok),
                    testing: test.is_some_and(|test| test.testing),
                    enabled,
                    speech: target == KeyTarget::Deepgram,
                }
            })
            .collect();

        let rebuild_shortcuts = force.shortcuts;
        let shortcuts = Action::ALL
            .into_iter()
            .map(|action| ShortcutRow {
                id: action.key().into(),
                label: action.label().into(),
                keys: format_accelerator(st.shortcuts.get(action)).into(),
                taken: st
                    .hotkey_conflicts
                    .iter()
                    .any(|label| label.as_str() == action.label()),
            })
            .collect();

        let provider = Provider::from_name(&settings.active_provider).unwrap_or(Provider::Groq);
        let page = st.page();
        let answer = match page {
            Some(page) => {
                let mut digest = Digest::new();
                digest.text(&page.answer);
                let key = (page.id.clone(), digest);
                if Some(&key) == answer_seen.as_ref() {
                    None
                } else {
                    *answer_seen = Some(key);
                    Some(
                        format::blocks(&page.answer)
                            .into_iter()
                            .map(|block| Block {
                                code: block.code,
                                text: block.text.into(),
                            })
                            .collect(),
                    )
                }
            }
            None => answer_seen.take().map(|_| Vec::new()),
        };

        // The transcript only grows, and is cleared when a call ends.
        let mut digest = Digest::new();
        if let Some(last) = st.transcript.last() {
            digest.number(last.at.to_bits());
            digest.text(&last.text);
        }
        let transcript_key = (st.transcript.len(), digest);
        let transcript = if Some(transcript_key) == *transcript_seen {
            None
        } else {
            *transcript_seen = Some(transcript_key);
            Some(
                st.transcript
                    .iter()
                    .rev()
                    .take(VISIBLE_LINES)
                    .rev()
                    .map(|segment| Line {
                        at: export::clock_time(segment.at, clock).into(),
                        text: segment.text.clone().into(),
                    })
                    .collect(),
            )
        };

        // The chat only grows, and the last message is the one being
        // written.
        let mut digest = Digest::new();
        let mut chat_length = 0;
        for message in &st.chat {
            chat_length += message.text.len();
        }
        if let Some(last) = st.chat.last() {
            digest.number(u64::from(last.from_user));
            digest.text(&last.text);
        }
        let chat_key = (st.chat.len(), digest);
        let chat = if Some(chat_key) == *chat_seen {
            None
        } else {
            *chat_seen = Some(chat_key);
            Some(
                st.chat
                    .iter()
                    .map(|message| ChatLine {
                        from_user: message.from_user,
                        text: message.text.clone().into(),
                        files: ModelRc::from(Rc::new(VecModel::from(
                            message
                                .files
                                .iter()
                                .map(|file| SharedString::from(file.as_str()))
                                .collect::<Vec<_>>(),
                        ))),
                    })
                    .collect(),
            )
        };

        if let Some(meeting) = &st.meeting {
            last_meeting.clone_from(&meeting.name);
        }

        let resume = match &st.resume_import {
            ResumeImport::Idle => (
                if st.configured_providers() == 0 {
                    "locked"
                } else {
                    "idle"
                },
                "",
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                false,
            ),
            ResumeImport::Working {
                step,
                file_name,
                provider,
                note,
                ..
            } => (
                "working",
                match step {
                    ImportStep::Reading => "reading",
                    ImportStep::Analyzing => "analyzing",
                    ImportStep::Filling => "filling",
                },
                file_name.clone(),
                provider.clone(),
                note.clone(),
                String::new(),
                false,
            ),
            ResumeImport::Done {
                file_name,
                provider,
            } => (
                "done",
                "",
                file_name.clone(),
                provider.clone(),
                String::new(),
                String::new(),
                false,
            ),
            ResumeImport::Error {
                message, retryable, ..
            } => (
                "error",
                "",
                String::new(),
                String::new(),
                String::new(),
                message.clone(),
                *retryable,
            ),
        };
        let attachment_rows: Vec<Chip> = st
            .attachments
            .iter()
            .map(|attachment| Chip {
                id: attachment.id.clone().into(),
                label: format!(
                    "{} · {}",
                    attachment.name,
                    cloakiq_core::attachments::format_bytes(attachment.size)
                )
                .into(),
            })
            .collect();
        let attachments_truncated = st.attachments.iter().any(|attachment| attachment.truncated);
        View {
            screen: st.screen.name(),
            back: match st.screen {
                Screen::ApiSetup | Screen::AudioSetup => "interview-setup",
                _ => "home",
            },
            clock: state::elapsed(st.call.started_at, now),
            error: st.error.clone().unwrap_or_default(),
            notice: st
                .notice
                .clone()
                .filter(|_| now < st.notice_until)
                .unwrap_or_default(),
            conflict: if st.hotkey_conflicts.is_empty() {
                String::new()
            } else {
                format!(
                    "These shortcuts are not active: {}. The same keys are held elsewhere — \
                     change them in Settings.",
                    st.hotkey_conflicts.join(", ")
                )
            },
            store_error: st.store_error.clone().unwrap_or_default(),
            providers_ready: st.configured_providers() as i32,
            speech_ready: speech_ready(settings, tinyasr_dir),
            transcription_engine: settings.transcription_engine.clone(),
            tinyasr_ready,
            tinyasr_status,
            tinyasr_downloading,
            tinyasr_download_status,
            notes_status: match st.notes.status {
                NotesStatus::Idle => "idle",
                NotesStatus::Generating => "generating",
                NotesStatus::Ready => "ready",
                NotesStatus::Skipped => "skipped",
                NotesStatus::Failed => "failed",
            },
            notes_text: st.notes.text.clone(),
            notes_error: st.notes.error.clone(),
            history_count: st.history.len() as i32,
            history,
            history_selected: st.history_selected.clone().unwrap_or_default(),
            history_detail,
            mode: if call { "call" } else { "interview" },
            session_ready: form.ready(),
            session_fields,
            profile_fields,
            rebuild_fields,
            keys,
            rebuild_keys,
            provider_label: provider.label().to_string(),
            model_label: model_label(provider, &settings.active_model, settings),
            language_name: languages::language_name(shown_language).to_string(),
            language_short: languages::language_short(shown_language),
            auto_ai: settings.auto_ai,
            auto_switch: settings.auto_switch_provider,
            hedge: settings.hedge_answers,
            auto_jump: settings.auto_jump_answers,
            auto_scroll: settings.auto_scroll,
            auto_start_meetings: settings.auto_start_meetings,
            detector_log: settings.detector_log,
            font_size: settings.answer_font_size as i32,
            opacity: settings.opacity as f32,
            shortcuts,
            rebuild_shortcuts,
            detector_log_text,
            import_status: st.import_status.clone().unwrap_or_default(),
            audio_status: st.audio_test.clone().unwrap_or_default(),
            tab: match st.tab {
                Tab::Answers => "ai",
                Tab::Chat => "chat",
            },
            settings_open: st.settings_open,
            speaker: match st.interview.mode {
                Mode::Call => "Caller",
                Mode::Interview => "Interviewer",
            },
            live_active: st.live.active,
            live_state: st.status(),
            reconnecting: st.live.reconnecting,
            live_warning: st.live.warning.clone().unwrap_or_default(),
            // The words of the utterance being heard; what is finished with
            // is a line of the transcript.
            live_text: st.live.text.clone(),
            transcript,
            question: page.map_or(String::new(), |page| page.question.clone()),
            page_id: page.map_or(String::new(), |page| page.id.clone()),
            answer,
            answer_length: page.map_or(0, |page| page.answer.len()) as i32,
            page_pending: page.is_some_and(|page| page.pending),
            page_streaming: page.is_some_and(|page| page.streaming),
            latency: state::latency_footer(page.and_then(|page| page.latency.as_ref())),
            page_number: if st.pages.is_empty() {
                0
            } else {
                (st.page_index + 1) as i32
            },
            page_count: st.pages.len() as i32,
            newer: st.newer() as i32,
            chat,
            chat_streaming: st.chat_streaming,
            chat_length: chat_length as i32,
            export_status: match (&st.export_path, &st.export_error) {
                (Some(path), _) => format!("Saved to {path}"),
                (None, Some(error)) => format!("Could not save the transcript: {error}"),
                (None, None) => String::new(),
            },
            resume_state: resume.0,
            resume_step: resume.1,
            resume_file: resume.2,
            resume_provider: resume.3,
            resume_note: resume.4,
            resume_error: resume.5,
            resume_retryable: resume.6,
            attachments: attachment_rows,
            attach_error: st.attachment_error.clone().unwrap_or_default(),
            attachments_truncated,
            meeting_open: st.meeting.is_some() || st.meeting_ended,
            meeting_name: last_meeting.clone(),
            meeting_ended: st.meeting_ended,
            sheet: sheet.as_ref().map(|sheet| {
                (
                    sheet.kind,
                    sheet.title.clone(),
                    sheet.current as i32,
                    sheet
                        .choices
                        .iter()
                        .map(|choice| choice_label(choice, st))
                        .collect(),
                )
            }),
        }
    }
}

impl Bridge {
    /// Hands the interface what the app holds. The properties that are the
    /// same as last time are left alone, so nothing is redrawn for nothing.
    fn apply(&mut self, ui: &Ui, view: View) {
        ui.set_screen(view.screen.into());
        ui.set_back(view.back.into());
        ui.set_clock(view.clock.into());
        ui.set_error(view.error.into());
        ui.set_notice(view.notice.into());
        ui.set_conflict(view.conflict.into());
        ui.set_store_error(view.store_error.into());
        ui.set_providers_ready(view.providers_ready);
        ui.set_speech_ready(view.speech_ready);
        ui.set_transcription_engine(view.transcription_engine.into());
        ui.set_tinyasr_ready(view.tinyasr_ready);
        ui.set_tinyasr_status(view.tinyasr_status.into());
        ui.set_tinyasr_downloading(view.tinyasr_downloading);
        ui.set_tinyasr_download_status(view.tinyasr_download_status.into());
        ui.set_notes_status(view.notes_status.into());
        ui.set_notes_text(view.notes_text.into());
        ui.set_notes_error(view.notes_error.into());
        ui.set_history_count(view.history_count);
        if let Some(rows) = view.history {
            self.lists.history.sync(rows, true);
        }
        ui.set_history_selected(view.history_selected.into());
        if let Some(detail) = view.history_detail {
            ui.set_history_title(detail.title.into());
            ui.set_history_sub(detail.sub.into());
            ui.set_history_meta(detail.meta.into());
            ui.set_history_notes(detail.notes.into());
            self.lists.history_lines.sync(detail.lines, true);
        }
        ui.set_mode(view.mode.into());
        ui.set_session_ready(view.session_ready);
        self.lists
            .session_fields
            .sync(view.session_fields, view.rebuild_fields);
        self.lists
            .profile_fields
            .sync(view.profile_fields, view.rebuild_fields);
        self.lists.keys.sync(view.keys, view.rebuild_keys);
        ui.set_provider_label(view.provider_label.into());
        ui.set_model_label(view.model_label.into());
        ui.set_language_name(view.language_name.into());
        ui.set_language_short(view.language_short.into());
        ui.set_auto_ai(view.auto_ai);
        ui.set_auto_switch(view.auto_switch);
        ui.set_hedge(view.hedge);
        ui.set_auto_jump(view.auto_jump);
        ui.set_auto_scroll(view.auto_scroll);
        ui.set_auto_start_meetings(view.auto_start_meetings);
        ui.set_detector_log(view.detector_log);
        ui.set_font_size(view.font_size);
        ui.set_opacity(view.opacity);
        self.lists
            .shortcuts
            .sync(view.shortcuts, view.rebuild_shortcuts);
        if let Some(text) = view.detector_log_text {
            ui.set_detector_log_text(text.into());
        }
        ui.set_import_status(view.import_status.into());
        ui.set_audio_status(view.audio_status.into());
        ui.set_tab(view.tab.into());
        ui.set_settings_open(view.settings_open);
        ui.set_speaker(view.speaker.into());
        ui.set_live_active(view.live_active);
        ui.set_live_state(view.live_state.into());
        ui.set_reconnecting(view.reconnecting);
        ui.set_live_warning(view.live_warning.into());
        if view.live_text != self.last_live {
            self.last_live.clone_from(&view.live_text);
            self.live_rev = self.live_rev.wrapping_add(1);
        }
        ui.set_live_text(view.live_text.into());
        ui.set_live_rev(self.live_rev);
        if let Some(lines) = view.transcript {
            self.lists.transcript.sync(lines, false);
        }
        ui.set_question(view.question.into());
        ui.set_page_id(view.page_id.into());
        if let Some(blocks) = view.answer {
            self.lists.answer.sync(blocks, false);
        }
        ui.set_answer_length(view.answer_length);
        ui.set_page_pending(view.page_pending);
        ui.set_page_streaming(view.page_streaming);
        ui.set_latency(view.latency.into());
        ui.set_page_number(view.page_number);
        ui.set_page_count(view.page_count);
        ui.set_newer(view.newer);
        if let Some(lines) = view.chat {
            self.lists.chat.sync(lines, false);
        }
        ui.set_chat_streaming(view.chat_streaming);
        ui.set_chat_length(view.chat_length);
        ui.set_export_status(view.export_status.into());
        ui.set_resume_state(view.resume_state.into());
        ui.set_resume_step(view.resume_step.into());
        ui.set_resume_file(view.resume_file.into());
        ui.set_resume_provider(view.resume_provider.into());
        ui.set_resume_note(view.resume_note.into());
        if view.resume_state == "error"
            && !view.resume_error.is_empty()
            && self.resume_error_seen != view.resume_error
        {
            self.resume_error_seen = view.resume_error.clone();
            startup_note(&format!("resume import failed: {}", view.resume_error));
        }
        ui.set_resume_error(view.resume_error.into());
        ui.set_resume_retryable(view.resume_retryable);
        ui.set_attachments(ModelRc::from(Rc::new(VecModel::from(view.attachments))));
        ui.set_attach_error(view.attach_error.into());
        ui.set_attachments_truncated(view.attachments_truncated);
        ui.set_meeting_open(view.meeting_open);
        ui.set_meeting_name(view.meeting_name.into());
        ui.set_meeting_ended(view.meeting_ended);
        match view.sheet {
            Some((kind, title, index, items)) => {
                ui.set_sheet_kind(kind.into());
                ui.set_sheet_title(title.into());
                ui.set_sheet_index(index);
                self.lists.sheet_items.sync(items, false);
            }
            None => ui.set_sheet_kind("".into()),
        }
    }
}

/// Brings the interface up to date with the app.
fn sync(app: &App, platform: &Windows, bridge: &Rc<RefCell<Bridge>>, window: &MainWindow) {
    let clock = |ts: f64| platform.local_time(ts);
    let tinyasr_dir = app.tinyasr_dir();
    let view = {
        let st = app.lock();
        let mut bridge = bridge.borrow_mut();
        View::of(&st, &mut bridge, &clock, &tinyasr_dir)
    };
    bridge.borrow_mut().apply(&window.global::<Ui>(), view);
}

/// The size of the window in logical pixels, once it has been the same for
/// two looks.
fn settled_size(bridge: &mut Bridge, window: &MainWindow) -> Option<WindowSize> {
    hwnd(window)?;
    let handle = window.window();
    let scale = handle.scale_factor().max(0.1);
    let size = handle.size();
    let now = (
        (size.width as f32 / scale).round() as u32,
        (size.height as f32 / scale).round() as u32,
    );
    if bridge.size.seen != Some(now) {
        bridge.size.seen = Some(now);
        bridge.size.still = 0;
        return None;
    }
    if bridge.size.still < 2 {
        bridge.size.still += 1;
    }
    (bridge.size.still == 2).then_some(WindowSize {
        width: now.0,
        height: now.1,
    })
}

/// Remembers the size of the window once it has stopped changing.
fn remember_size(app: &App, bridge: &Rc<RefCell<Bridge>>, window: &MainWindow) {
    let Some(wanted) = settled_size(&mut bridge.borrow_mut(), window) else {
        return;
    };
    if app.lock().window_size == Some(wanted) {
        return;
    }
    app.set_window_size(wanted.width, wanted.height);
    app.save();
}

// ── What the user does ──────────────────────────────────────────────────────

/// Writes down what was typed into the setup screen.
fn keep_setup(app: &App, bridge: &Rc<RefCell<Bridge>>) {
    let (instructions, typed) = {
        let bridge = bridge.borrow();
        (bridge.form.instructions.clone(), bridge.setup_typed)
    };
    if !typed {
        return;
    }
    bridge.borrow_mut().setup_typed = false;
    app.update_settings(|settings| settings.custom_instructions = instructions);
    app.save();
}

/// Gives the app the keys that were typed a moment ago.
fn flush_keys(app: &App, bridge: &Rc<RefCell<Bridge>>) {
    let pending = std::mem::take(&mut bridge.borrow_mut().pending_keys);
    for (id, key) in pending {
        app.set_key(&id, &key);
    }
}

/// Shows another screen.
fn go(app: &App, bridge: &Rc<RefCell<Bridge>>, name: &str) {
    let Some(screen) = Screen::from_name(name) else {
        return;
    };
    flush_keys(app, bridge);
    if app.lock().screen == Screen::InterviewSetup {
        keep_setup(app, bridge);
    }
    app.go(screen);
}

/// Starts the session that was set up.
fn start(app: &App, bridge: &Rc<RefCell<Bridge>>) {
    let form = bridge.borrow().form.clone();
    if !form.ready() {
        return;
    }
    flush_keys(app, bridge);
    let profile = app.lock().profile.clone().unwrap_or_default();
    app.update_settings(|settings| settings.custom_instructions = form.instructions.clone());
    app.start_session(
        form.mode,
        &form.company,
        &form.position,
        &form.instructions,
        profile,
    );
    // What was typed is the session's now; the next setup starts clean.
    let mut bridge = bridge.borrow_mut();
    bridge.form.company.clear();
    bridge.form.position.clear();
    bridge.form.mode = Mode::Interview;
    bridge.edited.remove("field:company");
    bridge.edited.remove("field:position");
    bridge.force.fields = true;
    bridge.setup_typed = false;
}

/// Tries the key of a provider, or of the speech engine, with the model
/// that would answer for it.
fn test_key(app: &App, bridge: &Rc<RefCell<Bridge>>, id: &str) {
    flush_keys(app, bridge);
    let (key, model) = {
        let st = app.lock();
        match KeyTarget::from_id(id) {
            Some(KeyTarget::Deepgram) => (st.settings.deepgram_api_key.clone(), None),
            Some(KeyTarget::Ai(provider)) => {
                let model = if st.settings.active_provider == provider.name() {
                    st.settings.active_model.clone()
                } else {
                    provider.default_model().to_string()
                };
                (st.settings.api_key(provider).to_string(), Some(model))
            }
            None => return,
        }
    };
    app.test_key(id.to_string(), key, model);
}

/// Puts a banner away.
fn dismiss(app: &App, what: &str) {
    match what {
        "error" => app.clear_error(),
        "notice" => app.clear_notice(),
        "conflict" => app.clear_conflicts(),
        "store-error" => app.clear_store_error(),
        _ => {}
    }
}

/// One look at the recording thread: a combination heard becomes the
/// shortcut, a cancellation (Esc, or fifteen seconds passing) leaves it.
fn poll_recording(app: &App, bridge: &Rc<RefCell<Bridge>>, window: &MainWindow) {
    let outcome = {
        let bridge = bridge.borrow();
        let Some(rx) = bridge.record_rx.as_ref() else {
            return;
        };
        match rx.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => None,
        }
    };
    let id = {
        let mut bridge = bridge.borrow_mut();
        bridge.record_rx = None;
        bridge.recording.take()
    };
    window
        .global::<Ui>()
        .set_recording_shortcut(String::new().into());
    if let (Some(id), Some(accelerator)) = (id, outcome) {
        if let Some(action) = Action::from_key(&id) {
            app.set_shortcut(action, &accelerator);
        }
    }
}

/// Reads a file the picker handed over. A just-downloaded file is often
/// held for a moment by the antivirus scanner or a preview, which Windows
/// reports as a sharing error; a failed first read is retried a few times
/// before the file is called unreadable.
fn read_picked_file(path: &std::path::Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read as _;
    let mut last: Option<std::io::Error> = None;
    for attempt in 0..8 {
        match std::fs::File::open(path).and_then(|mut file| {
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).map(|_| bytes)
        }) {
            Ok(bytes) => return Ok(bytes),
            Err(error) => {
                last = Some(error);
                if attempt < 7 {
                    std::thread::sleep(Duration::from_millis(120));
                }
            }
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("could not read the file")))
}

/// Turns a setting on or off.
fn toggle(app: &App, name: &str) {
    app.update_settings(|settings| match name {
        "auto-ai" => settings.auto_ai = !settings.auto_ai,
        "auto-switch" => settings.auto_switch_provider = !settings.auto_switch_provider,
        "hedge" => settings.hedge_answers = !settings.hedge_answers,
        "auto-jump" => settings.auto_jump_answers = !settings.auto_jump_answers,
        "auto-scroll" => settings.auto_scroll = !settings.auto_scroll,
        "auto-start-meetings" => settings.auto_start_meetings = !settings.auto_start_meetings,
        "detector-log" => settings.detector_log = !settings.detector_log,
        _ => {}
    });
    app.save();
}

/// Whether a file is one the picker is for: a resume reads documents, a
/// chat attachment also takes pictures. Folders are always shown.
fn pickable(name: &str, pick: Pick) -> bool {
    let ext = name
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    match pick {
        Pick::Resume => matches!(ext.as_str(), "pdf" | "docx" | "txt" | "md"),
        Pick::Chat => matches!(
            ext.as_str(),
            "pdf" | "docx" | "txt" | "md" | "png" | "jpg" | "jpeg" | "webp"
        ),
    }
}

/// Where a person keeps files, for the top of every folder's list: the
/// usual folders, and "This PC" for the drives.
fn places() -> Vec<Choice> {
    let mut at_top = Vec::new();
    if let Some(home) = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
    {
        for (name, folder) in [
            ("Downloads", "Downloads"),
            ("Documents", "Documents"),
            ("Desktop", "Desktop"),
            ("Pictures", "Pictures"),
        ] {
            let path = home.join(folder);
            if path.is_dir() {
                at_top.push(Choice::Place {
                    name: String::from(name),
                    path,
                });
            }
        }
        at_top.push(Choice::Place {
            name: String::from("Home"),
            path: home,
        });
    }
    at_top.push(Choice::Place {
        name: String::from("This PC"),
        path: PathBuf::new(),
    });
    at_top
}

/// The drives of this machine, as the file list shows them from "This PC".
fn drives_sheet(pick: Pick) -> Sheet {
    let mut choices = Vec::new();
    for letter in b'A'..=b'Z' {
        let root = format!("{}:\\", letter as char);
        if std::path::Path::new(&root).is_dir() {
            choices.push(Choice::Place {
                name: root.clone(),
                path: PathBuf::from(root),
            });
        }
    }
    Sheet {
        kind: "file",
        title: String::from("This PC"),
        choices,
        current: usize::MAX,
        dir: Some(PathBuf::new()),
        pick: Some(pick),
    }
}

/// The file list for one folder: ".." when there is a parent, the places
/// to jump to, then the folders, then the readable files — what a native
/// picker shows.
fn file_sheet(dir: PathBuf, pick: Pick) -> Sheet {
    let mut choices = Vec::new();
    if dir.parent().is_some() {
        choices.push(Choice::File {
            name: String::from(".."),
            dir: true,
        });
    }
    choices.extend(places());
    let mut entries: Vec<(String, bool)> = Vec::new();
    if let Ok(read) = std::fs::read_dir(&dir) {
        for entry in read.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            // Followed, so a junction or symlink to a folder lists as a
            // folder to open, not as a file that cannot be read.
            let is_dir = entry.path().is_dir();
            if !is_dir && !pickable(&name, pick) {
                continue;
            }
            entries.push((name, is_dir));
        }
    }
    entries.sort_by(|left, right| {
        right
            .1
            .cmp(&left.1)
            .then_with(|| left.0.to_lowercase().cmp(&right.0.to_lowercase()))
    });
    choices.extend(
        entries
            .into_iter()
            .map(|(name, dir)| Choice::File { name, dir }),
    );
    Sheet {
        kind: "file",
        title: dir.display().to_string(),
        choices,
        current: usize::MAX,
        dir: Some(dir),
        pick: Some(pick),
    }
}

/// Opens the file list over the window, starting at the user's home
/// folder, for whichever feature asked for it. No native dialog: the
/// window itself shows the folders and the files.
fn open_file_picker(bridge: &Rc<RefCell<Bridge>>, pick: Pick) {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    // Resumes are usually in Downloads; the list's own shortcuts — and
    // "This PC" for the drives — reach everywhere else.
    let downloads = home.join("Downloads");
    let start = if downloads.is_dir() { downloads } else { home };
    bridge.borrow_mut().sheet = Some(file_sheet(start, pick));
}

/// Opens the list over the window: the languages, the providers, the models
/// of the provider in use, the sizes of the answer text, or the files.
fn open_sheet(app: &App, bridge: &Rc<RefCell<Bridge>>, kind: &str) {
    let sheet = {
        let st = app.lock();
        let settings = &st.settings;
        match kind {
            "language" => Sheet {
                kind: "language",
                title: "Language".to_string(),
                choices: LANGUAGES
                    .iter()
                    .map(|language| Choice::Language(language.code))
                    .collect(),
                current: LANGUAGES
                    .iter()
                    .position(|language| {
                        language.code.eq_ignore_ascii_case(
                            if settings.transcription_engine.trim() == "tinyasr" {
                                &settings.tinyasr_language
                            } else {
                                &settings.deepgram_language
                            },
                        )
                    })
                    .unwrap_or(0),
                dir: None,
                pick: None,
            },
            "provider" => Sheet {
                kind: "provider",
                title: "Provider".to_string(),
                choices: Provider::ALL
                    .iter()
                    .map(|provider| Choice::Provider(provider.name()))
                    .collect(),
                current: Provider::ALL
                    .iter()
                    .position(|provider| provider.name() == settings.active_provider.as_str())
                    .unwrap_or(0),
                dir: None,
                pick: None,
            },
            "model" => {
                let provider =
                    Provider::from_name(&settings.active_provider).unwrap_or(Provider::Groq);
                Sheet {
                    kind: "model",
                    title: "Model".to_string(),
                    choices: provider
                        .models()
                        .iter()
                        .map(|model| Choice::Model(model.id))
                        .collect(),
                    current: provider
                        .models()
                        .iter()
                        .position(|model| model.id == settings.active_model)
                        .unwrap_or(0),
                    dir: None,
                    pick: None,
                }
            }
            "font" => {
                const SIZES: [u32; 4] = [12, 16, 20, 24];
                Sheet {
                    kind: "font",
                    title: "Text size".to_string(),
                    choices: SIZES.iter().map(|size| Choice::Font(*size)).collect(),
                    current: SIZES
                        .iter()
                        .position(|size| *size == settings.answer_font_size)
                        .unwrap_or(1),
                    dir: None,
                    pick: None,
                }
            }
            "engine" => Sheet {
                kind: "engine",
                title: "Listening".to_string(),
                choices: vec![Choice::Engine("deepgram"), Choice::Engine("tinyasr")],
                current: if settings.transcription_engine.trim() == "tinyasr" {
                    1
                } else {
                    0
                },
                dir: None,
                pick: None,
            },
            _ => return,
        }
    };
    bridge.borrow_mut().sheet = Some(sheet);
}

/// Takes a row of the list over the window.
fn choose(app: &App, bridge: &Rc<RefCell<Bridge>>, index: i32) {
    let taken = bridge.borrow_mut().sheet.take();
    let Some(sheet) = taken else {
        return;
    };
    let Some(choice) = usize::try_from(index)
        .ok()
        .and_then(|index| sheet.choices.get(index).cloned())
    else {
        return;
    };
    // The file list stays open while folders are walked, and closes on a
    // file, which is then read for whoever asked for it.
    if sheet.kind == "file" {
        match choice {
            Choice::File { name, dir: true } => {
                let base = sheet.dir.clone().unwrap_or_else(|| PathBuf::from("."));
                let next = if name == ".." {
                    base.parent()
                        .map(PathBuf::from)
                        .unwrap_or_else(|| base.clone())
                } else {
                    base.join(name)
                };
                bridge.borrow_mut().sheet =
                    Some(file_sheet(next, sheet.pick.unwrap_or(Pick::Chat)));
            }
            Choice::File { name, dir: false } => {
                let (Some(dir), Some(pick)) = (sheet.dir.clone(), sheet.pick) else {
                    return;
                };
                let path = dir.join(&name);
                // A folder link can be listed among the files (a junction
                // reports as a file to a directory listing that does not
                // follow it): open it as a folder, never as a read error.
                if path.is_dir() {
                    bridge.borrow_mut().sheet = Some(file_sheet(path, pick));
                    return;
                }
                match read_picked_file(&path) {
                    Ok(bytes) => match pick {
                        Pick::Resume => app.start_resume_import(bytes, name, String::new()),
                        Pick::Chat => app.attach_file(bytes, name, String::new()),
                    },
                    Err(error) => {
                        startup_note(&format!(
                            "could not read picked file {}: {error}",
                            path.display()
                        ));
                        let message = format!("We couldn't read that file ({error}).");
                        let mut st = app.lock();
                        match pick {
                            Pick::Resume => {
                                st.resume_import = ResumeImport::Error {
                                    file_name: name,
                                    code: String::from("corrupt"),
                                    message,
                                    retryable: true,
                                };
                            }
                            Pick::Chat => {
                                st.attachment_error = Some(message);
                            }
                        }
                    }
                }
            }
            Choice::Place { path, .. } => {
                let pick = sheet.pick.unwrap_or(Pick::Chat);
                let next = if path.as_os_str().is_empty() {
                    drives_sheet(pick)
                } else {
                    file_sheet(path, pick)
                };
                bridge.borrow_mut().sheet = Some(next);
            }
            _ => {}
        }
        return;
    }
    match choice {
        Choice::Language(code) => app.set_language(code),
        Choice::Engine(code) => {
            app.set_speech_engine(code);
            // Choosing the local model sets it up: the download starts
            // itself, so listening only waits on it.
            if code == "tinyasr" && app.tinyasr_language_known() && !app.speech_ready() {
                app.download_tinyasr_model();
            }
        }
        // A provider that is not the one in use brings its own first model;
        // `set_active` puts a model that is not the provider's right.
        Choice::Provider(name) => app.set_active(name, ""),
        Choice::Model(id) => {
            let provider = app.lock().settings.active_provider.clone();
            app.set_active(&provider, id);
        }
        Choice::Font(size) => {
            app.update_settings(|settings| settings.answer_font_size = size);
            app.save();
        }
        // The file list returns above; a stray row changes nothing.
        Choice::File { .. } | Choice::Place { .. } => {}
    }
}

/// What every callback of the interface is given.
#[derive(Clone)]
struct Ctx {
    app: App,
    bridge: Rc<RefCell<Bridge>>,
    weak: Weak<MainWindow>,
}

/// Wires the callbacks of the `Ui` global. Each one notes that the user did
/// something, and then does it. The body of a callback is a function of the
/// context and of what the interface passes, which keeps every callback
/// free of anything captured.
macro_rules! wire {
    ($ui:expr, $ctx:expr; $($method:ident($($arg:ident: $ty:ty),*) => $body:expr),+ $(,)?) => {
        $(
            {
                let ctx = ::std::clone::Clone::clone(&$ctx);
                $ui.$method(move |$($arg: $ty),*| {
                    let handle: fn(&Ctx, $($ty),*) = $body;
                    ctx.app.touch();
                    handle(&ctx, $($arg),*)
                });
            }
        )+
    };
}

/// Wires everything the user can do.
fn wire(window: &MainWindow, app: &App, bridge: &Rc<RefCell<Bridge>>) {
    let ui = window.global::<Ui>();
    let ctx = Ctx {
        app: app.clone(),
        bridge: Rc::clone(bridge),
        weak: window.as_weak(),
    };
    wire!(ui, ctx;
        on_go(name: SharedString) => |ctx, name| go(&ctx.app, &ctx.bridge, name.as_str()),
        on_quit() => |ctx| quit(&ctx.app, &ctx.bridge),
        on_hide() => |ctx| {
            if let Some(window) = ctx.weak.upgrade() {
                let _ = window.hide();
            }
        },
        on_dismiss(what: SharedString) => |ctx, what| dismiss(&ctx.app, what.as_str()),
        on_set_mode(mode: SharedString) => |ctx, mode| {
            ctx.bridge.borrow_mut().form.mode = if mode == "call" {
                Mode::Call
            } else {
                Mode::Interview
            };
        },
        on_field_edited(id: SharedString, text: SharedString) => |ctx, id, text| {
            let id = id.as_str();
            if PROFILE_FIELDS.iter().any(|(key, _, _)| *key == id) {
                ctx.app.set_profile_field(id, text.as_str());
            }
            let mut bridge = ctx.bridge.borrow_mut();
            bridge.edited.insert(format!("field:{id}"), text.to_string());
            bridge.form.set(id, text.as_str());
            bridge.setup_typed = true;
        },
        on_start_session() => |ctx| start(&ctx.app, &ctx.bridge),
        on_key_edited(id: SharedString, text: SharedString) => |ctx, id, text| {
            let mut bridge = ctx.bridge.borrow_mut();
            bridge.edited.insert(format!("key:{id}"), text.to_string());
            // A key is given to the app, and written to disk, once a second
            // at most: every keystroke would be a write.
            bridge.pending_keys.insert(id.to_string(), text.to_string());
        },
        on_key_test(id: SharedString) => |ctx, id| test_key(&ctx.app, &ctx.bridge, id.as_str()),
        on_provider_toggled(id: SharedString) => |ctx, id| ctx.app.toggle_provider(id.as_str()),
        on_open_sheet(kind: SharedString) => |ctx, kind| {
            open_sheet(&ctx.app, &ctx.bridge, kind.as_str());
        },
        on_close_sheet() => |ctx| ctx.bridge.borrow_mut().sheet = None,
        on_sheet_chosen(index: i32) => |ctx, index| choose(&ctx.app, &ctx.bridge, index),
        on_toggle_setting(name: SharedString) => |ctx, name| toggle(&ctx.app, name.as_str()),
        on_download_tinyasr() => |ctx| ctx.app.download_tinyasr_model(),
        on_delete_tinyasr() => |ctx| ctx.app.delete_tinyasr_model(),
        on_opacity_changed(percent: i32) => |ctx, percent| {
            let opacity = f64::from(percent.clamp(20, 100)) / 100.0;
            ctx.app.update_settings(|settings| {
                if (settings.opacity - opacity).abs() > f64::EPSILON {
                    settings.opacity = opacity;
                }
            });
        },
        on_opacity_released() => |ctx| ctx.app.save(),
        on_shortcut_record(id: SharedString) => |ctx, id| {
            let mut bridge = ctx.bridge.borrow_mut();
            if bridge.recording.is_none() {
                let (done, heard) = std::sync::mpsc::channel();
                hotkeys::record_next(done);
                bridge.recording = Some(id.to_string());
                bridge.record_rx = Some(heard);
                drop(bridge);
                if let Some(window) = ctx.weak.upgrade() {
                    window.global::<Ui>().set_recording_shortcut(id);
                }
            }
        },
        on_shortcuts_reset() => |ctx| {
            ctx.bridge.borrow_mut().force.shortcuts = true;
            ctx.app.reset_shortcuts();
        },
        on_import_electron() => |ctx| {
            ctx.app.import_electron();
            let instructions = ctx.app.lock().settings.custom_instructions.clone();
            let mut bridge = ctx.bridge.borrow_mut();
            bridge.form.instructions = instructions;
            // What was typed is not what the app holds any more.
            bridge.pending_keys.clear();
            bridge.edited.clear();
            bridge.setup_typed = false;
            bridge.force = Rebuild {
                fields: true,
                keys: true,
                shortcuts: true,
            };
        },
        on_audio_test() => |ctx| off_thread("cloakiq-audio-test", {
            let app = ctx.app.clone();
            move || app.test_capture()
        }),
        on_toggle_live() => |ctx| {
            flush_keys(&ctx.app, &ctx.bridge);
            off_thread("cloakiq-live", {
                let app = ctx.app.clone();
                move || app.toggle_live()
            })
        },
        on_screen_analysis() => |ctx| ctx.app.screen_analysis(),
        on_manual_send() => |ctx| ctx.app.manual_send(),
        on_follow_up(text: SharedString) => |ctx, text| ctx.app.ask_follow_up(text.as_str()),
        on_chat_send(text: SharedString) => |ctx, text| ctx.app.chat_send(text.as_str()),
        on_resume_choose() => |ctx| open_file_picker(&ctx.bridge, Pick::Resume),
        on_resume_cancel() => |ctx| ctx.app.cancel_resume_import(),
        on_resume_retry() => |ctx| ctx.app.retry_resume_import(),
        on_resume_undo() => |ctx| ctx.app.resume_undo(),
        on_resume_remove() => |ctx| ctx.app.resume_remove(),
        on_attach_choose() => |ctx| open_file_picker(&ctx.bridge, Pick::Chat),
        on_attach_remove(id: SharedString) => |ctx, id| ctx.app.remove_attachment(id.as_str()),
        on_end_call() => |ctx| ctx.app.finish_session(true),
        on_start_over() => |ctx| ctx.app.finish_session(false),
        on_page_prev() => |ctx| ctx.app.turn_page(PageTurn::Prev),
        on_page_next() => |ctx| ctx.app.turn_page(PageTurn::Next),
        on_page_newest() => |ctx| ctx.app.turn_page(PageTurn::Newest),
        on_open_settings(open: bool) => |ctx, open| ctx.app.set_settings_open(open),
        on_tab_chosen(name: SharedString) => |ctx, name| {
            ctx.app
                .set_tab(if name == "chat" { Tab::Chat } else { Tab::Answers });
        },
        on_export_transcript() => |ctx| ctx.app.export_transcript(),
        on_regenerate_notes() => |ctx| ctx.app.regenerate_notes(),
        on_clear_notes() => |ctx| ctx.app.clear_notes(),
        on_history_select(id: SharedString) => |ctx, id| {
            ctx.app.select_history((!id.is_empty()).then(|| id.to_string()));
        },
        on_history_delete(id: SharedString) => |ctx, id| ctx.app.delete_history(id.as_str()),
        on_history_clear() => |ctx| ctx.app.clear_history(),
        on_meeting_start() => |ctx| {
            flush_keys(&ctx.app, &ctx.bridge);
            off_thread("cloakiq-live", {
                let app = ctx.app.clone();
                move || app.meeting_start()
            })
        },
        on_meeting_dismiss() => |ctx| ctx.app.meeting_dismiss(),
        on_meeting_keep() => |ctx| ctx.app.meeting_keep_listening(),
        // The meeting ended and the user chose to stop: the call is saved,
        // its notes are written, and the app goes back to the home screen.
        on_meeting_end() => |ctx| ctx.app.meeting_end(),
    );
}

// ── Starting ────────────────────────────────────────────────────────────────

/// Where the run that could not start says why: a log file, because a
/// windowed program has no console to be read from. It is made again at
/// every start, so it holds one run and nothing older.
fn startup_log_path() -> Option<PathBuf> {
    folder("APPDATA").map(|dir| dir.join("CloakIQ").join("startup.log"))
}

/// One line of that log. Failing to record a failure is not a failure,
/// so every step here is best-effort.
fn startup_note(text: &str) {
    let Some(path) = startup_log_path() else {
        return;
    };
    if let Some(dir) = path.parent() {
        if std::fs::create_dir_all(dir).is_err() {
            return;
        }
    }
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(file, "{text}");
    }
}

/// Starts the log of this run: the version, the renderer backend asked
/// for and the arguments, written over whatever the last run left.
fn startup_begin(args: &[String]) {
    let Some(path) = startup_log_path() else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let backend = std::env::var("SLINT_BACKEND").unwrap_or_else(|_| String::from("default"));
    let _ = std::fs::write(
        &path,
        format!(
            "CloakIQ {VERSION} starting: backend={backend}, args={}\n",
            args.join(" ")
        ),
    );
}

/// The end of the run when something the interface needs is not there:
/// into the log always, and onto the console when there happens to be one.
fn fail(message: &str) -> ! {
    startup_note(&format!("failed: {message}"));
    eprintln!("[CloakIQ] {message}");
    std::process::exit(1);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        startup_note(&format!("panic: {info}"));
        hook(info);
    }));
    if args.iter().any(|arg| arg == "--version" || arg == "-V") {
        println!("cloakiq-app {VERSION}");
        return;
    }
    startup_begin(&args);
    let selftest = args.iter().any(|arg| arg == "--selftest");

    // Windows refuses this once a window exists, so it comes first.
    screen::set_dpi_awareness();

    let platform = match Windows::new() {
        Ok(platform) => Arc::new(platform),
        Err(message) => fail(&message),
    };
    startup_note("platform ready");
    let app = App::new(Arc::clone(&platform) as Arc<dyn Platform>);

    let window = match MainWindow::new() {
        Ok(window) => window,
        Err(error) => fail(&format!("the window could not be created: {error}")),
    };
    startup_note("window created");
    let tray = match Tray::new() {
        Ok(tray) => tray,
        Err(error) => fail(&format!("the tray icon could not be created: {error}")),
    };
    startup_note("tray created");
    tray.set_tray_tooltip("CloakIQ".into());
    if let Err(error) = tray.show() {
        startup_note(&format!("the tray icon could not be shown: {error}"));
        eprintln!("[CloakIQ] the tray icon could not be shown: {error}");
    }

    // The interface is dark whatever the system says.
    window
        .global::<Palette>()
        .set_color_scheme(ColorScheme::Dark);

    let bridge = Rc::new(RefCell::new(Bridge::new(
        &window.global::<Ui>(),
        &app.lock(),
    )));
    wire(&window, &app, &bridge);

    platform.set_window(window.as_weak());
    place(&app, &window);

    // Closing the window puts it away; the tray icon is what is left.
    let weak = window.as_weak();
    window.window().on_close_requested(move || {
        if let Some(window) = weak.upgrade() {
            let _ = window.hide();
        }
        slint::CloseRequestResponse::KeepWindowShown
    });

    let weak = window.as_weak();
    tray.on_show_window(move || show_inactive(&weak));
    let app_for_tray = app.clone();
    let bridge_for_tray = Rc::clone(&bridge);
    tray.on_quit(move || quit(&app_for_tray, &bridge_for_tray));

    platform.set_handler(hotkey_handler(app.clone(), window.as_weak()));
    if !selftest {
        app.start_shortcuts();
    }

    // The window is asked for now and made by Windows when the loop starts.
    // It is put away for as long as it takes to make it a tool window that
    // is left out of captures, on the first look at it that finds it.
    if let Err(error) = window.show() {
        startup_note(&format!("the window could not be shown: {error}"));
        eprintln!("[CloakIQ] the window could not be shown: {error}");
    }
    startup_note("interface running");
    let stealth = Rc::new(RefCell::new(Stealth::new(Win32Affinity)));
    let dressed = Rc::new(Cell::new(false));
    let looks = Rc::new(Cell::new(0u32));
    let paint = Timer::default();
    {
        let app = app.clone();
        let platform = Arc::clone(&platform);
        let bridge = Rc::clone(&bridge);
        let weak = window.as_weak();
        let stealth = Rc::clone(&stealth);
        let dressed = Rc::clone(&dressed);
        let looks = Rc::clone(&looks);
        let was_shown = Cell::new(false);
        let repaints = Cell::new(0u32);
        paint.start(TimerMode::Repeated, PAINT, move || {
            let Some(window) = weak.upgrade() else {
                return;
            };
            // The repaint safeguard: the ticks just after the window is
            // dressed, and just after it comes back from being put away,
            // each ask for a fresh frame. That is when Windows can be
            // left holding a blank (black) frame for this window — after
            // the display affinity changes, and around a hide/show —
            // and a redrawn frame is what clears it.
            let shown = window.window().is_visible();
            if shown && !was_shown.get() {
                repaints.set(repaints.get().max(5));
            }
            was_shown.set(shown);
            if repaints.get() > 0 {
                window.window().request_redraw();
                repaints.set(repaints.get() - 1);
            }
            if !dressed.get() {
                let found = dress(&window, &stealth, &dressed);
                if found {
                    repaints.set(repaints.get().max(5));
                }
                if found && !selftest {
                    // The user has just started the app: its window is the
                    // one they are working with.
                    if let Some(handle) = hwnd(&window) {
                        window::focus(handle);
                    }
                }
                if !found {
                    looks.set(looks.get() + 1);
                    if looks.get() == DRESS_LOOKS {
                        eprintln!(
                            "[CloakIQ] the window has no handle yet; it stays an ordinary window"
                        );
                    }
                }
            }
            poll_recording(&app, &bridge, &window);
            sync(&app, &platform, &bridge, &window);
        });
    }
    let chores = Timer::default();
    {
        let app = app.clone();
        let bridge = Rc::clone(&bridge);
        let weak = window.as_weak();
        let stealth = Rc::clone(&stealth);
        let dressed = Rc::clone(&dressed);
        let warned = Rc::new(RefCell::new(false));
        chores.start(TimerMode::Repeated, CHORES, move || {
            let Some(window) = weak.upgrade() else {
                return;
            };
            remember_size(&app, &bridge, &window);
            flush_keys(&app, &bridge);
            keep_setup(&app, &bridge);
            dress(&window, &stealth, &dressed);
            if let Some(handle) = hwnd(&window) {
                if !window::is_tool_window(handle) {
                    window::hide_from_taskbar(handle);
                }
            }
            if let Some(handle) = hwnd(&window) {
                let status = stealth.borrow_mut().verify(handle, state::now_ms());
                let mut warned = warned.borrow_mut();
                if status.verified {
                    *warned = false;
                } else if !*warned {
                    *warned = true;
                    eprintln!("[CloakIQ] capture exclusion: {}", status.detail);
                }
            }
        });
    }

    if selftest {
        run_selftest(&window, &app, &platform, &bridge);
    } else {
        app.start_meetings();
    }

    // The loop ends when the user quits, and not when the window is put
    // away: the tray icon and the shortcuts are what is left of the app.
    let stopped = slint::run_event_loop_until_quit();
    platform.stop_hotkeys();
    flush_keys(&app, &bridge);
    keep_setup(&app, &bridge);
    app.shutdown();
    if let Err(error) = stopped {
        let message = error.to_string();
        let backend = std::env::var("SLINT_BACKEND").unwrap_or_default();
        // Some machines cannot make an OpenGL context at all. The same
        // interface is then drawn by the software renderer: the process
        // starts again with the backend asked for in the environment.
        // The selftest keeps its failure so CI still reports one.
        if !selftest && message.contains("OpenGL") && backend != "software" {
            startup_note("no OpenGL context; starting again with the software renderer");
            if let Ok(exe) = std::env::current_exe() {
                if std::process::Command::new(exe)
                    .env("SLINT_BACKEND", "software")
                    .spawn()
                    .is_ok()
                {
                    return;
                }
            }
        }
        fail(&format!("the interface stopped: {message}"));
    }
}

/// Starts the interface, checks that the window exists and that Windows
/// accepts the capture exclusion, tries the shortcuts, the store's seal, the
/// screenshot and the audio capture, then quits. Used by the CI job.
fn run_selftest(
    window: &MainWindow,
    app: &App,
    platform: &Arc<Windows>,
    bridge: &Rc<RefCell<Bridge>>,
) {
    println!("selftest: version {VERSION}");
    println!(
        "selftest: backend {}",
        std::env::var("SLINT_BACKEND").unwrap_or_else(|_| String::from("default"))
    );
    let weak = window.as_weak();
    let app = app.clone();
    let platform = Arc::clone(platform);
    let bridge = Rc::clone(bridge);
    let timer = Timer::default();
    timer.start(
        TimerMode::SingleShot,
        Duration::from_millis(600),
        move || {
            let Some(window) = weak.upgrade() else {
                return;
            };
            sync(&app, &platform, &bridge, &window);
            let size = window.window().size();
            println!(
                "selftest: window {}x{} scale {}",
                size.width,
                size.height,
                window.window().scale_factor()
            );
            match hwnd(&window) {
                Some(handle) => {
                    println!("selftest: hwnd {handle}");
                    let mut stealth = Stealth::new(Win32Affinity);
                    let applied = stealth.apply(handle);
                    let status = stealth.verify(handle, 0);
                    println!(
                        "selftest: stealth {applied:?} verified={} {}",
                        status.verified, status.detail
                    );
                }
                None => println!("selftest: no window handle"),
            }
            match window.window().take_snapshot() {
                Ok(buffer) => println!("selftest: snapshot {}x{}", buffer.width(), buffer.height()),
                Err(error) => println!("selftest: snapshot failed: {error}"),
            }
            match platform.apply_shortcuts(&Shortcuts::default()) {
                Ok(conflicts) if conflicts.is_empty() => {
                    println!("selftest: every shortcut is registered")
                }
                Ok(conflicts) => {
                    println!("selftest: shortcuts not active: {}", conflicts.join(", "))
                }
                Err(message) => println!("selftest: shortcuts failed: {message}"),
            }
            platform.stop_hotkeys();
            let protector = platform.protector();
            match protector
                .protect(b"cloakiq selftest")
                .and_then(|sealed| protector.unprotect(&sealed))
            {
                Ok(opened) if opened.as_slice() == b"cloakiq selftest" => {
                    println!("selftest: the store's seal round trips")
                }
                Ok(_) => println!("selftest: the store's seal opened to something else"),
                Err(message) => println!("selftest: the store's seal failed: {message}"),
            }
            match screen::capture()
                .map_err(|error| error.to_string())
                .and_then(|frame| frame.to_data_url().map_err(|error| error.to_string()))
            {
                Ok(url) => println!("selftest: screenshot of {} bytes", url.len()),
                Err(message) => println!("selftest: screenshot failed: {message}"),
            }
            match Loopback::open() {
                Ok(loopback) => println!(
                    "selftest: audio {} Hz, {} channel(s)",
                    loopback.format().sample_rate,
                    loopback.format().channels
                ),
                Err(error) => println!("selftest: audio unavailable: {error}"),
            }
            let time = platform.local_time(1_796_293_800_000.0);
            println!(
                "selftest: clock {:04}-{:02}-{:02} {:02}:{:02}",
                time.year, time.month, time.day, time.hour, time.minute
            );
            let _ = slint::quit_event_loop();
        },
    );
    std::mem::forget(timer);
}

//! The keyboard shortcuts that work while another window has the focus.
//!
//! Ported from `electron/hotkeys.ts`. The eight actions can be rebound; the
//! keys that move and resize the window, and three older aliases, cannot.
//!
//! Windows gives a hot key to the thread that registered it, as a
//! `WM_HOTKEY` message, and not to a window. The keys are registered by a
//! thread of their own, which is also the thread that listens for them: the
//! window and its interface are not involved, so a key pressed while a
//! fullscreen browser has the focus arrives all the same, and a busy
//! interface can neither delay nor lose a press.
//!
//! Which keys there are, and which of them could be registered, is plain
//! data and is tested on any machine. The calls into Windows are compiled
//! on Windows only.

use std::collections::HashSet;

use cloakiq_core::shortcuts::{Accelerator, Action, Fixed, Shortcuts, LEGACY_ALIASES};

/// Holding a key down counts once, as it does in the Electron app.
pub const MOD_NOREPEAT: u32 = 0x4000;

/// What a key does when it is pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Hotkey {
    /// One of the eight actions the user can rebind.
    Action(Action),
    /// Moving or resizing the window.
    Fixed(Fixed),
    /// An older shortcut that still does what its action does.
    Legacy(Action),
}

/// One key of the registration plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// What `RegisterHotKey` is given: 1 for the first key, and so on.
    pub id: u32,
    pub hotkey: Hotkey,
    /// The accelerator as the settings write it.
    pub accelerator: String,
}

/// Every key, in the order the Electron app registers them: the actions,
/// then the older aliases, then the keys that move and resize the window.
pub fn entries(bindings: &Shortcuts) -> Vec<Entry> {
    let mut plan: Vec<(Hotkey, String)> = Vec::with_capacity(19);
    for action in Action::ALL {
        plan.push((Hotkey::Action(action), bindings.get(action).to_string()));
    }
    for (accelerator, action) in LEGACY_ALIASES {
        plan.push((Hotkey::Legacy(action), accelerator.to_string()));
    }
    for fixed in Fixed::ALL {
        plan.push((Hotkey::Fixed(fixed), fixed.accelerator().to_string()));
    }
    plan.into_iter()
        .enumerate()
        .map(|(index, (hotkey, accelerator))| Entry {
            id: index as u32 + 1,
            hotkey,
            accelerator,
        })
        .collect()
}

/// The two `user32.dll` calls, behind a seam the tests replace.
pub trait Registrar {
    /// Registers a key for the calling thread: `Ok(())`, or the Windows
    /// error code. 1409 means that another thread or program has the same
    /// combination.
    fn register(&mut self, id: u32, modifiers: u32, virtual_key: u16) -> Result<(), u32>;
    /// Gives a key back.
    fn unregister(&mut self, id: u32);
}

/// Why a key is not registered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The accelerator is not one that can be registered.
    NotAKey,
    /// An earlier key of this app has the same combination.
    Duplicate,
    /// Windows refused; the number is what `GetLastError` returned.
    Windows(u32),
}

/// A key that is not registered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub hotkey: Hotkey,
    pub accelerator: String,
    pub refusal: Refusal,
}

/// What registering the keys did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// The keys that are not registered, in the order they were tried.
    pub failures: Vec<Failure>,
}

impl Report {
    /// The rebindable actions that could not be registered: what the
    /// Electron app reports to the interface, and all it reports.
    pub fn failed_actions(&self) -> Vec<Action> {
        self.failures
            .iter()
            .filter_map(|failure| match failure.hotkey {
                Hotkey::Action(action) => Some(action),
                Hotkey::Fixed(_) | Hotkey::Legacy(_) => None,
            })
            .collect()
    }

    /// Whether every rebindable action is registered.
    pub fn ok(&self) -> bool {
        self.failed_actions().is_empty()
    }
}

/// The keys a registrar holds for the app.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Registry {
    keys: Vec<(u32, Hotkey)>,
}

impl Registry {
    /// What the key with this id does, for the thread that listens.
    pub fn hotkey(&self, id: u32) -> Option<Hotkey> {
        self.keys
            .iter()
            .find(|(held, _)| *held == id)
            .map(|(_, hotkey)| *hotkey)
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }
}

/// Registers every key of the plan. A key that cannot be registered is
/// left out and reported; the others are registered all the same.
pub fn register_all<R: Registrar>(registrar: &mut R, plan: &[Entry]) -> (Report, Registry) {
    let mut report = Report::default();
    let mut registry = Registry::default();
    let mut taken: HashSet<(u32, u16)> = HashSet::new();
    for entry in plan {
        let refusal = match Accelerator::parse(&entry.accelerator) {
            None => Some(Refusal::NotAKey),
            Some(accelerator) => {
                let combination = (accelerator.win32_modifiers(), accelerator.key.virtual_key());
                if !taken.insert(combination) {
                    Some(Refusal::Duplicate)
                } else {
                    match registrar.register(entry.id, combination.0 | MOD_NOREPEAT, combination.1)
                    {
                        Ok(()) => {
                            registry.keys.push((entry.id, entry.hotkey));
                            None
                        }
                        Err(code) => Some(Refusal::Windows(code)),
                    }
                }
            }
        };
        if let Some(refusal) = refusal {
            report.failures.push(Failure {
                hotkey: entry.hotkey,
                accelerator: entry.accelerator.clone(),
                refusal,
            });
        }
    }
    (report, registry)
}

/// Gives every key of the registry back.
pub fn unregister_all<R: Registrar>(registrar: &mut R, registry: &Registry) {
    for (id, _) in &registry.keys {
        registrar.unregister(*id);
    }
}

#[cfg(windows)]
pub use win32::Hotkeys;

#[cfg(windows)]
mod win32 {
    use std::ffi::c_void;
    use std::ptr::null_mut;
    use std::sync::mpsc::{channel, Sender};
    use std::sync::Arc;
    use std::thread::{self, JoinHandle};

    use cloakiq_core::shortcuts::Shortcuts;

    use super::{entries, register_all, unregister_all, Entry, Hotkey, Registrar, Report};

    type Handle = *mut c_void;

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    /// What `GetMessageW` fills in.
    #[repr(C)]
    struct Message {
        window: Handle,
        message: u32,
        w_param: usize,
        l_param: isize,
        time: u32,
        point: Point,
    }

    const WM_QUIT: u32 = 0x0012;
    const WM_HOTKEY: u32 = 0x0312;

    #[link(name = "user32")]
    extern "system" {
        fn RegisterHotKey(window: Handle, id: i32, modifiers: u32, virtual_key: u32) -> i32;
        fn UnregisterHotKey(window: Handle, id: i32) -> i32;
        fn GetMessageW(message: *mut Message, window: Handle, first: u32, last: u32) -> i32;
        fn PostThreadMessageW(thread: u32, message: u32, w_param: usize, l_param: isize) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
        fn GetLastError() -> u32;
    }

    /// The real calls. A key is registered for the thread that asks, and
    /// for no window, which is what lets the listening be a thread of its
    /// own.
    struct ThreadKeys;

    impl Registrar for ThreadKeys {
        fn register(&mut self, id: u32, modifiers: u32, virtual_key: u16) -> Result<(), u32> {
            // SAFETY: a null window, two numbers, and nothing borrowed. The
            // key belongs to this thread until this thread gives it back.
            let registered =
                unsafe { RegisterHotKey(null_mut(), id as i32, modifiers, u32::from(virtual_key)) };
            if registered != 0 {
                Ok(())
            } else {
                // SAFETY: no arguments, and nothing has been called in
                // between that could have set the last error.
                Err(unsafe { GetLastError() })
            }
        }

        fn unregister(&mut self, id: u32) {
            // SAFETY: as for `register`.
            unsafe {
                UnregisterHotKey(null_mut(), id as i32);
            }
        }
    }

    /// What a press calls. It runs on the hotkey thread, which cannot
    /// listen while it is running, so it has to return quickly.
    pub type Handler = Arc<dyn Fn(Hotkey) + Send + Sync>;

    /// The keys, and the thread that listens for them.
    pub struct Hotkeys {
        thread: Option<JoinHandle<()>>,
        /// The thread that has the keys, which `WM_QUIT` is posted to.
        thread_id: u32,
        report: Report,
        handler: Handler,
    }

    impl Hotkeys {
        /// Registers every key for these bindings and starts listening.
        /// A key another program holds is left out and named in the report;
        /// that is not an error.
        pub fn start(
            bindings: &Shortcuts,
            handler: impl Fn(Hotkey) + Send + Sync + 'static,
        ) -> Result<Hotkeys, String> {
            Hotkeys::start_entries(entries(bindings), Arc::new(handler))
        }

        /// The same for a plan of one's own.
        pub fn start_entries(plan: Vec<Entry>, handler: Handler) -> Result<Hotkeys, String> {
            let (ready, started) = channel();
            let listening = Arc::clone(&handler);
            let thread = thread::Builder::new()
                .name(String::from("cloakiq-hotkeys"))
                .spawn(move || listen(plan, listening, ready))
                .map_err(|error| format!("the hotkey thread could not be started: {error}"))?;
            let (thread_id, report) = started.recv().map_err(|_| {
                String::from("the hotkey thread stopped before it had registered its keys")
            })?;
            Ok(Hotkeys {
                thread: Some(thread),
                thread_id,
                report,
                handler,
            })
        }

        /// What registering the keys did.
        pub fn report(&self) -> &Report {
            &self.report
        }

        /// Stops listening and gives every key back. The thread gives the
        /// keys back itself: they are its own.
        pub fn stop(&mut self) {
            if let Some(thread) = self.thread.take() {
                // SAFETY: a thread id and three numbers. A thread that has
                // already stopped makes the call fail, which is all.
                unsafe {
                    PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0);
                }
                let _ = thread.join();
            }
        }

        /// Registers these bindings in place of the current ones, as the
        /// Electron app does when a shortcut is remapped.
        pub fn update(&mut self, bindings: &Shortcuts) -> Result<&Report, String> {
            let handler = Arc::clone(&self.handler);
            self.stop();
            *self = Hotkeys::start_entries(entries(bindings), handler)?;
            Ok(&self.report)
        }
    }

    impl Drop for Hotkeys {
        fn drop(&mut self) {
            self.stop();
        }
    }

    /// The hotkey thread: registers the keys, tells the caller what
    /// happened, and then listens until it is told to quit.
    fn listen(plan: Vec<Entry>, handler: Handler, ready: Sender<(u32, Report)>) {
        let mut registrar = ThreadKeys;
        let (report, registry) = register_all(&mut registrar, &plan);
        // SAFETY: no arguments, and nothing to borrow.
        let thread_id = unsafe { GetCurrentThreadId() };
        if ready.send((thread_id, report)).is_err() {
            // Nobody is waiting for the keys any more.
            unregister_all(&mut registrar, &registry);
            return;
        }
        // SAFETY: `message` is a value on this stack frame, which no call
        // below outlives, and every call only writes into it. The keys are
        // this thread's own, so the messages they bring are for this thread.
        unsafe {
            let mut message = Message {
                window: null_mut(),
                message: 0,
                w_param: 0,
                l_param: 0,
                time: 0,
                point: Point { x: 0, y: 0 },
            };
            // A message, or 0 for `WM_QUIT`, or -1 for an error: the loop
            // ends for all three.
            while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                if message.message == WM_HOTKEY {
                    if let Some(hotkey) = registry.hotkey(message.w_param as u32) {
                        handler(hotkey);
                    }
                }
            }
        }
        unregister_all(&mut registrar, &registry);
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use cloakiq_core::shortcuts::Action;
        use std::sync::mpsc::RecvTimeoutError;
        use std::time::Duration;

        /// The combination no other program on a build machine is likely to
        /// hold: Ctrl + Alt + Shift + F24.
        const RARE: &str = "CommandOrControl+Alt+Shift+F24";
        const RARE_MODIFIERS: u32 = 0x0002 | 0x0001 | 0x0004 | super::super::MOD_NOREPEAT;
        const RARE_KEY: u16 = 0x87;

        #[test]
        fn a_press_reaches_the_handler_and_the_key_is_given_back() {
            let plan = vec![Entry {
                id: 1,
                hotkey: Hotkey::Action(Action::CaptureAndSolve),
                accelerator: RARE.to_string(),
            }];
            let (pressed, heard) = channel();
            let mut hotkeys = Hotkeys::start_entries(
                plan,
                Arc::new(move |hotkey| {
                    let _ = pressed.send(hotkey);
                }),
            )
            .expect("the hotkeys");
            assert!(hotkeys.report().ok(), "{:?}", hotkeys.report().failures);

            // While the app holds the key, nothing else can have it.
            let mut other = ThreadKeys;
            assert_eq!(other.register(1, RARE_MODIFIERS, RARE_KEY), Err(1409));

            // Windows brings a press to the thread that registered the key
            // as a `WM_HOTKEY` message whose wParam is the key's id. The
            // press itself is Windows' business; this is the message it
            // sends, which is the part this crate handles.
            // SAFETY: the thread id of a running thread, and three numbers.
            let posted = unsafe { PostThreadMessageW(hotkeys.thread_id, WM_HOTKEY, 1, 0) };
            assert_ne!(posted, 0, "the message could not be posted");
            assert_eq!(
                heard.recv_timeout(Duration::from_secs(10)),
                Ok(Hotkey::Action(Action::CaptureAndSolve))
            );

            hotkeys.stop();
            // Once the thread has stopped, the key is free again.
            assert_eq!(other.register(1, RARE_MODIFIERS, RARE_KEY), Ok(()));
            other.unregister(1);
        }

        #[test]
        fn the_default_keys_and_a_remap_register() {
            let (pressed, heard) = channel();
            let mut hotkeys = Hotkeys::start(&Shortcuts::default(), move |hotkey| {
                let _ = pressed.send(hotkey);
            })
            .expect("the hotkeys");
            // Ctrl+E, Ctrl+Return and the rest are not taken on a build
            // machine; a key that is taken is reported, not fatal.
            let failed = hotkeys.report().failed_actions();
            assert!(failed.len() <= 2, "{:?}", hotkeys.report().failures);

            let mut remapped = Shortcuts::default();
            remapped.set(Action::CaptureAndSolve, RARE);
            let report = hotkeys.update(&remapped).expect("the remapped keys");
            assert!(report.ok(), "{:?}", report.failures);
            // SAFETY: as above.
            let posted = unsafe { PostThreadMessageW(hotkeys.thread_id, WM_HOTKEY, 1, 0) };
            assert_ne!(posted, 0, "the message could not be posted");
            assert_eq!(
                heard.recv_timeout(Duration::from_secs(10)),
                Ok(Hotkey::Action(Action::CaptureAndSolve))
            );
            // Nothing arrives for a key that is not registered.
            // SAFETY: as above.
            unsafe {
                PostThreadMessageW(hotkeys.thread_id, WM_HOTKEY, 99, 0);
                PostThreadMessageW(hotkeys.thread_id, WM_HOTKEY, 1, 0);
            }
            assert_eq!(
                heard.recv_timeout(Duration::from_secs(10)),
                Ok(Hotkey::Action(Action::CaptureAndSolve))
            );
            assert_eq!(
                heard.recv_timeout(Duration::from_millis(300)),
                Err(RecvTimeoutError::Timeout)
            );
        }
    }
}

// ── Recording the next combination ─────────────────────────────────────────
//
// The settings screen binds a shortcut by pressing it, not by typing its
// name: a low-level keyboard hook on a thread of its own hears the next
// combination (Esc, or fifteen seconds passing, hears nothing), sends it
// back as an accelerator such as `Control+Alt+E`, and is taken down. The
// caller decides what to do with it; nothing here is registered.

/// The other end of [`record_next`]: the combination that was pressed, or
/// `None` when the recording was cancelled.
pub type Recorded = std::sync::mpsc::Sender<Option<String>>;

/// Hears the next key combination on a thread of its own and sends it (or
/// the cancellation) to `done`. Only one recording should be asked for at
/// a time; the caller keeps the sending end's pair until it answers.
pub fn record_next(done: Recorded) {
    #[cfg(windows)]
    {
        record::record_next(done);
    }
    #[cfg(not(windows))]
    {
        let _ = done.send(None);
    }
}

#[cfg(windows)]
mod record {
    use std::ffi::c_void;
    use std::ptr::null_mut;
    use std::sync::mpsc::Sender;
    use std::sync::Mutex;
    use std::thread;

    type Handle = *mut c_void;
    type HookProc = unsafe extern "system" fn(i32, usize, isize) -> isize;

    #[repr(C)]
    #[allow(dead_code)]
    struct Kbd {
        vk_code: u32,
        scan_code: u32,
        flags: u32,
        time: u32,
        extra_info: usize,
    }

    #[repr(C)]
    #[allow(dead_code)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    #[allow(dead_code)]
    struct Message {
        window: Handle,
        message: u32,
        w_param: usize,
        l_param: isize,
        time: u32,
        point: Point,
    }

    const WH_KEYBOARD_LL: i32 = 13;
    const WM_KEYDOWN: u32 = 0x0100;
    const WM_SYSKEYDOWN: u32 = 0x0104;
    const WM_TIMER: u32 = 0x0113;
    const TIMER_ID: usize = 1;
    const RECORD_MS: u32 = 15_000;
    const VK_ESCAPE: u32 = 0x001B;
    const VK_SHIFT: i32 = 0x10;
    const VK_CONTROL: i32 = 0x11;
    const VK_MENU: i32 = 0x12;
    const VK_LWIN: i32 = 0x5B;
    const VK_RWIN: i32 = 0x5C;

    #[link(name = "user32")]
    extern "system" {
        fn SetWindowsHookExW(kind: i32, proc: HookProc, module: Handle, thread: u32) -> Handle;
        fn UnhookWindowsHookEx(hook: Handle) -> i32;
        fn GetMessageW(message: *mut Message, window: Handle, first: u32, last: u32) -> i32;
        fn TranslateMessage(message: *const Message) -> i32;
        fn DispatchMessageW(message: *const Message) -> isize;
        fn PostQuitMessage(code: i32);
        fn GetAsyncKeyState(vk: i32) -> i16;
        fn SetTimer(window: Handle, id: usize, millis: u32, proc: *mut c_void) -> usize;
        fn KillTimer(window: Handle, id: usize) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> Handle;
    }

    /// Where the outcome goes, while a recording is running. The hook
    /// reads it on this thread, which is the thread that installed it.
    static DONE: Mutex<Option<Sender<Option<String>>>> = Mutex::new(None);

    /// Whether a modifier key is held right now.
    fn held(vk: i32) -> bool {
        // SAFETY: a virtual-key code; nothing is borrowed.
        unsafe { GetAsyncKeyState(vk) as u16 & 0x8000 != 0 }
    }

    /// The accelerator name of a virtual-key code, as
    /// `Accelerator::parse` reads it. Modifiers themselves have none.
    fn key_name(vk: u32) -> Option<String> {
        let name = match vk {
            0x41..=0x5A | 0x30..=0x39 => (vk as u8 as char).to_string(),
            0x70..=0x87 => format!("F{}", vk - 0x6F),
            0x60..=0x69 => format!("num{}", vk - 0x60),
            0x6A => String::from("nummult"),
            0x6B => String::from("numadd"),
            0x6D => String::from("numsub"),
            0x6E => String::from("numdec"),
            0x6F => String::from("numdiv"),
            0x0D => String::from("Return"),
            0x20 => String::from("Space"),
            0x09 => String::from("Tab"),
            0x14 => String::from("Capslock"),
            0x90 => String::from("Numlock"),
            0x91 => String::from("Scrolllock"),
            0x08 => String::from("Backspace"),
            0x2E => String::from("Delete"),
            0x2D => String::from("Insert"),
            0x24 => String::from("Home"),
            0x23 => String::from("End"),
            0x21 => String::from("PageUp"),
            0x22 => String::from("PageDown"),
            0x25 => String::from("Left"),
            0x27 => String::from("Right"),
            0x26 => String::from("Up"),
            0x28 => String::from("Down"),
            0xBB => String::from("Plus"),
            0x2C => String::from("PrintScreen"),
            _ => return None,
        };
        Some(name)
    }

    /// Sends the outcome and ends this thread's message loop.
    fn finish(outcome: Option<String>) {
        if let Ok(mut done) = DONE.lock() {
            if let Some(done) = done.take() {
                let _ = done.send(outcome);
            }
        }
        // SAFETY: ends the loop below; nothing is borrowed.
        unsafe {
            PostQuitMessage(0);
        }
    }

    /// Hears one combination. Runs on the recording thread, which is the
    /// thread the hook is installed on, as Windows requires.
    unsafe extern "system" fn hear(code: i32, w_param: usize, l_param: isize) -> isize {
        if code >= 0 && (w_param as u32 == WM_KEYDOWN || w_param as u32 == WM_SYSKEYDOWN) {
            // SAFETY: a key message's l_param is a KBDLLHOOKSTRUCT.
            let vk = unsafe { (*(l_param as *const Kbd)).vk_code };
            if vk == VK_ESCAPE {
                finish(None);
                return 1;
            }
            if let Some(key) = key_name(vk) {
                let control = held(VK_CONTROL);
                let alt = held(VK_MENU);
                let shift = held(VK_SHIFT);
                let command = held(VK_LWIN) || held(VK_RWIN);
                if control || alt || shift || command {
                    let mut parts: Vec<&str> = Vec::new();
                    if control {
                        parts.push("Control");
                    }
                    if alt {
                        parts.push("Alt");
                    }
                    if shift {
                        parts.push("Shift");
                    }
                    if command {
                        parts.push("Command");
                    }
                    parts.push(&key);
                    finish(Some(parts.join("+")));
                    // Swallowed: the combination belongs to the recording,
                    // not to whatever has the focus.
                    return 1;
                }
            }
        }
        0
    }

    pub(super) fn record_next(done: Sender<Option<String>>) {
        let _ = thread::Builder::new()
            .name(String::from("cloakiq-record"))
            .spawn(move || {
                if let Ok(mut slot) = DONE.lock() {
                    *slot = Some(done);
                }
                // SAFETY: a hook procedure, this process as its module, and a
                // thread with no window: a low-level keyboard hook needs
                // exactly that, and a message loop to be heard on.
                unsafe {
                    let hook =
                        SetWindowsHookExW(WH_KEYBOARD_LL, hear, GetModuleHandleW(null_mut()), 0);
                    if hook.is_null() {
                        finish(None);
                        return;
                    }
                    SetTimer(null_mut(), TIMER_ID, RECORD_MS, null_mut());
                    let mut message = Message {
                        window: null_mut(),
                        message: 0,
                        w_param: 0,
                        l_param: 0,
                        time: 0,
                        point: Point { x: 0, y: 0 },
                    };
                    loop {
                        let got = GetMessageW(&mut message, null_mut(), 0, 0);
                        if got <= 0 {
                            break;
                        }
                        if message.message == WM_TIMER {
                            finish(None);
                            break;
                        }
                        TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                    KillTimer(null_mut(), TIMER_ID);
                    UnhookWindowsHookEx(hook);
                }
                if let Ok(mut slot) = DONE.lock() {
                    slot.take();
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Holds what it is given, and refuses what it is told another program
    /// has, as Windows does with error 1409.
    #[derive(Default)]
    struct Fake {
        held: Vec<(u32, u32, u16)>,
        taken: Vec<(u32, u16)>,
        given_back: Vec<u32>,
    }

    impl Registrar for Fake {
        fn register(&mut self, id: u32, modifiers: u32, virtual_key: u16) -> Result<(), u32> {
            if self
                .taken
                .contains(&(modifiers & !MOD_NOREPEAT, virtual_key))
            {
                return Err(1409);
            }
            self.held.push((id, modifiers, virtual_key));
            Ok(())
        }

        fn unregister(&mut self, id: u32) {
            self.held.retain(|(held, ..)| *held != id);
            self.given_back.push(id);
        }
    }

    fn shortcuts_with(action: Action, accelerator: &str) -> Shortcuts {
        let mut shortcuts = Shortcuts::default();
        shortcuts.set(action, accelerator);
        shortcuts
    }

    #[test]
    fn the_plan_is_the_actions_then_the_aliases_then_the_window_keys() {
        let mut bindings = Shortcuts::default();
        bindings.set(Action::Solve, "CommandOrControl+Shift+A");
        let plan = entries(&bindings);
        assert_eq!(plan.len(), 19);
        assert_eq!(
            plan.iter().map(|entry| entry.id).collect::<Vec<_>>(),
            (1..=19).collect::<Vec<_>>()
        );

        let first: Vec<(Hotkey, &str)> = plan[..8]
            .iter()
            .map(|entry| (entry.hotkey, entry.accelerator.as_str()))
            .collect();
        assert_eq!(
            first,
            vec![
                (
                    Hotkey::Action(Action::CaptureAndSolve),
                    "CommandOrControl+E"
                ),
                (Hotkey::Action(Action::Solve), "CommandOrControl+Shift+A"),
                (
                    Hotkey::Action(Action::ToggleVisibility),
                    "CommandOrControl+B"
                ),
                (Hotkey::Action(Action::StartOver), "CommandOrControl+G"),
                (Hotkey::Action(Action::NextQuestion), "CommandOrControl+N"),
                (Hotkey::Action(Action::ManualSend), "CommandOrControl+0"),
                (Hotkey::Action(Action::PrevQuestion), "CommandOrControl+8"),
                (
                    Hotkey::Action(Action::NextQuestionPage),
                    "CommandOrControl+2"
                ),
            ]
        );
        let rest: Vec<(Hotkey, &str)> = plan[8..]
            .iter()
            .map(|entry| (entry.hotkey, entry.accelerator.as_str()))
            .collect();
        assert_eq!(
            rest,
            vec![
                (
                    Hotkey::Legacy(Action::CaptureAndSolve),
                    "CommandOrControl+Shift+S"
                ),
                (
                    Hotkey::Legacy(Action::CaptureAndSolve),
                    "CommandOrControl+Shift+Return"
                ),
                (
                    Hotkey::Legacy(Action::ToggleVisibility),
                    "CommandOrControl+Shift+H"
                ),
                (Hotkey::Fixed(Fixed::MoveUp), "CommandOrControl+Up"),
                (Hotkey::Fixed(Fixed::MoveDown), "CommandOrControl+Down"),
                (Hotkey::Fixed(Fixed::MoveLeft), "CommandOrControl+Left"),
                (Hotkey::Fixed(Fixed::MoveRight), "CommandOrControl+Right"),
                (Hotkey::Fixed(Fixed::ResizeUp), "CommandOrControl+Shift+Up"),
                (
                    Hotkey::Fixed(Fixed::ResizeDown),
                    "CommandOrControl+Shift+Down"
                ),
                (
                    Hotkey::Fixed(Fixed::ResizeLeft),
                    "CommandOrControl+Shift+Left"
                ),
                (
                    Hotkey::Fixed(Fixed::ResizeRight),
                    "CommandOrControl+Shift+Right"
                ),
            ]
        );
    }

    #[test]
    fn every_default_key_is_registered_once_without_repeating() {
        let mut registrar = Fake::default();
        let (report, registry) = register_all(&mut registrar, &entries(&Shortcuts::default()));
        assert_eq!(report, Report::default());
        assert!(report.ok());
        assert!(report.failed_actions().is_empty());
        assert_eq!(registry.len(), 19);
        assert_eq!(registrar.held.len(), 19);

        // The first key is Ctrl + E, and holding it down counts once.
        assert_eq!(registrar.held[0], (1, 0x0002 | MOD_NOREPEAT, 0x45));
        // Ctrl + Shift + Up resizes.
        assert_eq!(
            registrar.held[15],
            (16, 0x0002 | 0x0004 | MOD_NOREPEAT, 0x26)
        );
        assert_eq!(
            registry.hotkey(1),
            Some(Hotkey::Action(Action::CaptureAndSolve))
        );
        assert_eq!(
            registry.hotkey(9),
            Some(Hotkey::Legacy(Action::CaptureAndSolve))
        );
        assert_eq!(registry.hotkey(16), Some(Hotkey::Fixed(Fixed::ResizeUp)));
        // A message for anything else is not a key of this app.
        assert_eq!(registry.hotkey(0), None);
        assert_eq!(registry.hotkey(20), None);

        unregister_all(&mut registrar, &registry);
        assert!(registrar.held.is_empty());
        assert_eq!(registrar.given_back, (1..=19).collect::<Vec<_>>());
    }

    #[test]
    fn a_key_another_program_holds_is_reported_and_the_rest_are_registered() {
        // Ctrl + E is taken, and so is Ctrl + Shift + Up (a fixed key).
        let mut registrar = Fake {
            taken: vec![(0x0002, 0x45), (0x0002 | 0x0004, 0x26)],
            ..Fake::default()
        };
        let (report, registry) = register_all(&mut registrar, &entries(&Shortcuts::default()));
        assert!(!report.ok());
        assert_eq!(report.failed_actions(), vec![Action::CaptureAndSolve]);
        assert_eq!(
            report.failures,
            vec![
                Failure {
                    hotkey: Hotkey::Action(Action::CaptureAndSolve),
                    accelerator: "CommandOrControl+E".to_string(),
                    refusal: Refusal::Windows(1409),
                },
                Failure {
                    hotkey: Hotkey::Fixed(Fixed::ResizeUp),
                    accelerator: "CommandOrControl+Shift+Up".to_string(),
                    refusal: Refusal::Windows(1409),
                },
            ]
        );
        // A fixed key that is taken is not an action the user rebinds, so
        // it does not make the report not ok.
        assert_eq!(registry.len(), 17);
        assert_eq!(registry.hotkey(1), None);
        assert_eq!(registry.hotkey(2), Some(Hotkey::Action(Action::Solve)));
    }

    #[test]
    fn two_actions_on_the_same_keys_leave_the_second_unregistered() {
        let bindings = shortcuts_with(Action::Solve, "CommandOrControl+E");
        let mut registrar = Fake::default();
        let (report, registry) = register_all(&mut registrar, &entries(&bindings));
        assert_eq!(
            report.failures,
            vec![Failure {
                hotkey: Hotkey::Action(Action::Solve),
                accelerator: "CommandOrControl+E".to_string(),
                refusal: Refusal::Duplicate,
            }]
        );
        assert_eq!(report.failed_actions(), vec![Action::Solve]);
        assert_eq!(registry.len(), 18);
        assert_eq!(
            registry.hotkey(1),
            Some(Hotkey::Action(Action::CaptureAndSolve))
        );
        assert_eq!(registry.hotkey(2), None);
        // The same combination written another way is the same combination.
        // The action has it, because actions are registered first; the
        // fixed key that comes later is the one left out, which is not
        // something the user is asked to fix.
        let bindings = shortcuts_with(Action::StartOver, "Ctrl+Shift+Up");
        let (report, registry) = register_all(&mut Fake::default(), &entries(&bindings));
        assert_eq!(report.failures.len(), 1);
        assert_eq!(report.failures[0].hotkey, Hotkey::Fixed(Fixed::ResizeUp));
        assert_eq!(report.failures[0].refusal, Refusal::Duplicate);
        assert!(report.ok());
        assert_eq!(registry.hotkey(4), Some(Hotkey::Action(Action::StartOver)));
    }

    #[test]
    fn a_binding_that_is_not_an_accelerator_is_reported() {
        for text in ["Hyper+X", "E", "", "CommandOrControl+"] {
            let bindings = shortcuts_with(Action::NextQuestion, text);
            let mut registrar = Fake::default();
            let (report, registry) = register_all(&mut registrar, &entries(&bindings));
            assert_eq!(
                report.failures,
                vec![Failure {
                    hotkey: Hotkey::Action(Action::NextQuestion),
                    accelerator: text.to_string(),
                    refusal: Refusal::NotAKey,
                }],
                "{text:?}"
            );
            assert_eq!(registry.len(), 18, "{text:?}");
            // Nothing was asked of Windows for it.
            assert_eq!(registrar.held.len(), 18, "{text:?}");
        }
    }

    #[test]
    fn a_remap_registers_what_it_says_and_nothing_else() {
        let bindings = shortcuts_with(Action::ManualSend, "CommandOrControl+Alt+Shift+F24");
        let mut registrar = Fake::default();
        let (report, registry) = register_all(&mut registrar, &entries(&bindings));
        assert!(report.ok(), "{:?}", report.failures);
        assert_eq!(registry.len(), 19);
        // Ctrl + 0 is gone, and the new key is there.
        assert!(!registrar
            .held
            .iter()
            .any(|(_, modifiers, key)| *modifiers == 0x0002 | MOD_NOREPEAT && *key == 0x30));
        assert!(registrar.held.iter().any(|(_, modifiers, key)| *modifiers
            == 0x0002 | 0x0001 | 0x0004 | MOD_NOREPEAT
            && *key == 0x87));
        // The older aliases and the window keys are not rebound.
        assert_eq!(
            registry.hotkey(9),
            Some(Hotkey::Legacy(Action::CaptureAndSolve))
        );
        assert_eq!(registry.hotkey(12), Some(Hotkey::Fixed(Fixed::MoveUp)));
    }
}

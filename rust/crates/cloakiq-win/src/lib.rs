//! The Windows calls the overlay depends on.
//!
//! Today that is capture exclusion: `SetWindowDisplayAffinity` with the
//! strongest flag the running Windows accepts, and a read-back that tells the
//! app what Windows actually has on the window instead of assuming the call
//! worked. The policy is the one in `electron/stealth.ts`; the calls
//! themselves are compiled on Windows only, so the policy can be tested on
//! any machine.
//!
//! It is also HTTP, in the `http` module: the transport the AI providers of
//! `cloakiq-core` send their requests over, on `winhttp.dll`. And it is the
//! seal of the settings store, in the `dpapi` module: the Data Protection
//! API, behind a trait, so what is added around the two calls can be tested
//! on any machine.
//!
//! Two more are for the speech stream: `audio` captures what the computer is
//! playing (WASAPI loopback), and `socket` is the WebSocket the stream runs
//! on. Their Windows calls are compiled on Windows only; what can be tested
//! on any machine is.
//!
//! And `screen` takes the screenshot: the display nearest the cursor, as the
//! Electron app does, which `cloakiq-core` then scales and encodes.
//!
//! Three more are about what the app notices and is told: `hotkeys` holds
//! the shortcuts that work while another window has the focus, `tasklist`
//! is the process listing the meeting detector reads, and `meetings` in
//! `cloakiq-core` is the detector itself.
//!
//! And two are about the window and the clock: `window` is the styles that
//! keep the overlay off the taskbar and from taking the keyboard focus when
//! it is shown, and `clock` reads the local date and time.

use std::collections::{HashMap, HashSet};

pub mod audio;
pub mod clock;
pub mod dpapi;

#[cfg(windows)]
pub mod http;

#[cfg(windows)]
pub mod socket;

pub mod screen;

pub mod hotkeys;

pub mod tasklist;

#[cfg(windows)]
pub mod window;

/// No exclusion.
pub const WDA_NONE: u32 = 0x0000_0000;
/// The window is black in captures that use the older APIs.
pub const WDA_MONITOR: u32 = 0x0000_0001;
/// The window is left out of captures entirely (Windows 10, version 2004).
pub const WDA_EXCLUDEFROMCAPTURE: u32 = 0x0000_0011;

/// How long after the exclusion was lifted on purpose a read-back that
/// reports no flag is not treated as a failure.
pub const REMOVED_GRACE_MS: u64 = 5_000;

/// The two `user32.dll` calls, behind a seam the tests replace.
pub trait DisplayAffinity {
    /// Applies a flag. Returns whether Windows accepted it.
    fn set(&self, hwnd: isize, affinity: u32) -> bool;
    /// What Windows reports for the window, or None when it cannot say.
    fn get(&self, hwnd: isize) -> Option<u32>;
}

/// What applying the exclusion did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    /// The window is left out of captures entirely.
    Excluded,
    /// Only the older flag was accepted.
    Monitor,
    /// Windows accepted neither flag.
    Failed,
    /// It had already been applied to this window.
    AlreadyApplied,
}

/// What the read-back says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Verified,
    Unverified,
    Unreadable,
}

/// The read-back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// The flag Windows reports, when it reports one.
    pub affinity: Option<u32>,
    /// The window is excluded from capture right now.
    pub verified: bool,
    pub state: State,
    pub detail: String,
}

struct Read {
    ok: bool,
    affinity: u32,
    excluded: bool,
}

/// Applies and reads back the capture exclusion, once per window.
pub struct Stealth<A> {
    api: A,
    applied: HashSet<isize>,
    reapplied: HashSet<isize>,
    removed_at: HashMap<isize, u64>,
}

impl<A: DisplayAffinity> Stealth<A> {
    pub fn new(api: A) -> Self {
        Stealth {
            api,
            applied: HashSet::new(),
            reapplied: HashSet::new(),
            removed_at: HashMap::new(),
        }
    }

    /// Applies the strongest flag Windows accepts. The flag lasts as long as
    /// the window does, and repeating the call is what used to glitch the
    /// compositor, so it is issued once per window handle.
    pub fn apply(&mut self, hwnd: isize) -> Applied {
        self.apply_with(hwnd, false)
    }

    fn apply_with(&mut self, hwnd: isize, force: bool) -> Applied {
        if !force && self.applied.contains(&hwnd) {
            return Applied::AlreadyApplied;
        }
        self.applied.remove(&hwnd);
        if self.api.set(hwnd, WDA_EXCLUDEFROMCAPTURE) {
            self.applied.insert(hwnd);
            return Applied::Excluded;
        }
        if self.api.set(hwnd, WDA_MONITOR) {
            self.applied.insert(hwnd);
            return Applied::Monitor;
        }
        Applied::Failed
    }

    /// Lifts the exclusion, for the one-time screen-source warm-up.
    pub fn remove(&mut self, hwnd: isize, now: u64) {
        self.api.set(hwnd, WDA_NONE);
        self.applied.remove(&hwnd);
        self.removed_at.insert(hwnd, now);
    }

    /// Reads the flag back. A read-back that disagrees gets the flag applied
    /// once more, at most once per window handle and never in a loop; a
    /// read-back that fails is not a disagreement, so nothing is re-applied.
    pub fn verify(&mut self, hwnd: isize, now: u64) -> Status {
        let first = Self::read_back(&self.api, hwnd);
        let affinity = first.affinity;
        if first.excluded {
            let detail = format!("Windows reports 0x{affinity:02x}: excluded.");
            return Self::report(Some(affinity), State::Verified, detail);
        }
        if !first.ok {
            let detail = String::from("Windows did not report a flag for this window.");
            return Self::report(None, State::Unreadable, detail);
        }
        let recently_removed = match self.removed_at.get(&hwnd) {
            Some(at) => now.saturating_sub(*at) < REMOVED_GRACE_MS,
            None => false,
        };
        if recently_removed {
            let detail = String::from("The flag is being restored after the warm-up.");
            return Self::report(Some(affinity), State::Unverified, detail);
        }
        if self.reapplied.contains(&hwnd) {
            let detail = format!("Windows reports 0x{affinity:02x}; re-applying did not help.");
            return Self::report(Some(affinity), State::Unverified, detail);
        }

        // One re-apply per handle, then read back once more.
        self.reapplied.insert(hwnd);
        self.apply_with(hwnd, true);
        let second = Self::read_back(&self.api, hwnd);
        let affinity = second.affinity;
        if second.excluded {
            let detail = format!("Windows reports 0x{affinity:02x} after re-applying.");
            return Self::report(Some(affinity), State::Verified, detail);
        }
        let detail = format!("Windows reports 0x{affinity:02x} even after re-applying.");
        Self::report(Some(affinity), State::Unverified, detail)
    }

    fn read_back(api: &A, hwnd: isize) -> Read {
        match api.get(hwnd) {
            Some(affinity) => Read {
                ok: true,
                affinity,
                excluded: affinity == WDA_EXCLUDEFROMCAPTURE || affinity == WDA_MONITOR,
            },
            None => Read {
                ok: false,
                affinity: WDA_NONE,
                excluded: false,
            },
        }
    }

    fn report(affinity: Option<u32>, state: State, detail: String) -> Status {
        Status {
            affinity,
            verified: state == State::Verified,
            state,
            detail,
        }
    }
}

/// The real `user32.dll` calls.
#[cfg(windows)]
mod win32 {
    use super::{DisplayAffinity, WDA_NONE};
    use std::ffi::c_void;

    type Hwnd = *mut c_void;

    #[link(name = "user32")]
    extern "system" {
        fn SetWindowDisplayAffinity(hwnd: Hwnd, affinity: u32) -> i32;
        fn GetWindowDisplayAffinity(hwnd: Hwnd, affinity: *mut u32) -> i32;
    }

    /// A window handle as the windowing layer gives it: a pointer-sized
    /// integer that is only ever handed back to Windows.
    #[derive(Debug, Default, Clone, Copy)]
    pub struct Win32Affinity;

    impl DisplayAffinity for Win32Affinity {
        fn set(&self, hwnd: isize, affinity: u32) -> bool {
            // SAFETY: the handle is the one Windows gave for the window, and
            // the flag is one of the three documented WDA_* values.
            unsafe { SetWindowDisplayAffinity(hwnd as Hwnd, affinity) != 0 }
        }

        fn get(&self, hwnd: isize) -> Option<u32> {
            let mut affinity: u32 = WDA_NONE;
            // SAFETY: `affinity` is a valid, writable u32 for the call.
            let ok = unsafe { GetWindowDisplayAffinity(hwnd as Hwnd, &mut affinity) };
            if ok != 0 {
                Some(affinity)
            } else {
                None
            }
        }
    }
}

#[cfg(windows)]
pub use win32::Win32Affinity;

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const EXCLUDE: u32 = WDA_EXCLUDEFROMCAPTURE;
    const MONITOR: u32 = WDA_MONITOR;

    /// Records the flags it was asked to apply and answers the way the test
    /// wants: `accepted` are the flags Windows takes (lifting the flag always
    /// works), and `report_override` is what the read-back says when it
    /// should disagree with that.
    struct Fake {
        calls: RefCell<Vec<u32>>,
        accepted: Vec<u32>,
        reported: RefCell<Option<u32>>,
        report_override: Option<u32>,
    }

    impl Fake {
        fn accepting(accepted: &[u32]) -> Self {
            Fake {
                calls: RefCell::new(Vec::new()),
                accepted: accepted.to_vec(),
                reported: RefCell::new(None),
                report_override: None,
            }
        }
    }

    impl DisplayAffinity for Fake {
        fn set(&self, _hwnd: isize, affinity: u32) -> bool {
            self.calls.borrow_mut().push(affinity);
            let taken = affinity == WDA_NONE || self.accepted.contains(&affinity);
            if taken {
                *self.reported.borrow_mut() = Some(affinity);
                return true;
            }
            false
        }

        fn get(&self, _hwnd: isize) -> Option<u32> {
            match self.report_override {
                Some(affinity) => Some(affinity),
                None => *self.reported.borrow(),
            }
        }
    }

    fn flags(stealth: &Stealth<Fake>) -> Vec<u32> {
        stealth.api.calls.borrow().clone()
    }

    #[test]
    fn the_strongest_flag_is_applied_once_per_window() {
        let mut stealth = Stealth::new(Fake::accepting(&[EXCLUDE, MONITOR]));
        assert_eq!(stealth.apply(1), Applied::Excluded);
        assert_eq!(stealth.apply(1), Applied::AlreadyApplied);
        assert_eq!(flags(&stealth), vec![EXCLUDE]);
    }

    #[test]
    fn older_windows_get_the_monitor_flag() {
        let mut stealth = Stealth::new(Fake::accepting(&[MONITOR]));
        assert_eq!(stealth.apply(1), Applied::Monitor);
        assert_eq!(flags(&stealth), vec![EXCLUDE, MONITOR]);
    }

    #[test]
    fn a_window_that_accepts_neither_is_reported_as_failed() {
        let mut stealth = Stealth::new(Fake::accepting(&[]));
        assert_eq!(stealth.apply(1), Applied::Failed);
        assert_eq!(flags(&stealth), vec![EXCLUDE, MONITOR]);
    }

    #[test]
    fn a_read_back_that_agrees_changes_nothing() {
        let mut stealth = Stealth::new(Fake::accepting(&[EXCLUDE]));
        stealth.apply(1);
        let status = stealth.verify(1, 10_000);
        assert_eq!(status.state, State::Verified);
        assert!(status.verified);
        assert_eq!(status.affinity, Some(EXCLUDE));
        assert_eq!(flags(&stealth), vec![EXCLUDE]);
    }

    #[test]
    fn a_read_back_that_disagrees_re_applies_once_and_never_again() {
        let mut fake = Fake::accepting(&[EXCLUDE]);
        fake.report_override = Some(WDA_NONE);
        let mut stealth = Stealth::new(fake);
        stealth.apply(1);
        let first = stealth.verify(1, 10_000);
        assert_eq!(first.state, State::Unverified);
        assert!(!first.verified);
        let once = vec![EXCLUDE, EXCLUDE];
        assert_eq!(flags(&stealth), once);
        let second = stealth.verify(1, 11_000);
        assert_eq!(second.state, State::Unverified);
        assert_eq!(flags(&stealth), once);
    }

    #[test]
    fn a_read_back_that_fails_is_not_a_disagreement() {
        let mut stealth = Stealth::new(Fake::accepting(&[]));
        let status = stealth.verify(1, 10_000);
        assert_eq!(status.state, State::Unreadable);
        assert_eq!(status.affinity, None);
        assert!(flags(&stealth).is_empty());
    }

    #[test]
    fn a_flag_lifted_on_purpose_is_not_re_applied_at_once() {
        let mut stealth = Stealth::new(Fake::accepting(&[EXCLUDE]));
        stealth.apply(1);
        stealth.remove(1, 10_000);
        let status = stealth.verify(1, 11_000);
        assert_eq!(status.state, State::Unverified);
        assert_eq!(flags(&stealth), vec![EXCLUDE, WDA_NONE]);
        // Once the grace is over, a read-back that still reports no flag is
        // treated like any other disagreement: the flag is applied again.
        let later = stealth.verify(1, 10_000 + REMOVED_GRACE_MS);
        assert_eq!(later.state, State::Verified);
        assert_eq!(flags(&stealth), vec![EXCLUDE, WDA_NONE, EXCLUDE]);
    }
}

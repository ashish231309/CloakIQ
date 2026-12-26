//! The window styles the overlay needs and the windowing layer does not set.
//!
//! Slint's window is an ordinary window: Windows gives it a taskbar button,
//! and showing it gives it the keyboard focus. The Electron app's window is a
//! tool window that is shown without taking the focus (`showInactive`), so
//! that whatever the user is typing in - often the assessment or the call
//! itself - never loses the focus because a shortcut was pressed. These are
//! the calls that make Slint's window behave the same way.

use std::ffi::c_void;
use std::ptr::null_mut;

type Handle = *mut c_void;

/// Where the extended window styles live in `GetWindowLong`.
const GWL_EXSTYLE: i32 = -20;
/// Forces a window onto the taskbar.
const WS_EX_APPWINDOW: isize = 0x0004_0000;
/// A tool window: never on the taskbar, never in Alt+Tab.
const WS_EX_TOOLWINDOW: isize = 0x0000_0080;
/// The window is not brought to the front and does not take the focus.
const WS_EX_NOACTIVATE: isize = 0x0800_0000;

// The `Ptr` functions are macros on 32-bit Windows; only the 64-bit
// libraries export them under these names.
#[cfg(target_pointer_width = "64")]
#[link(name = "user32")]
extern "system" {
    fn GetWindowLongPtrW(window: Handle, index: i32) -> isize;
    fn SetWindowLongPtrW(window: Handle, index: i32, value: isize) -> isize;
}

#[cfg(target_pointer_width = "32")]
#[link(name = "user32")]
extern "system" {
    fn GetWindowLongW(window: Handle, index: i32) -> i32;
    fn SetWindowLongW(window: Handle, index: i32, value: i32) -> i32;
}

/// The extended styles of a window.
fn ex_style(window: isize) -> isize {
    #[cfg(target_pointer_width = "64")]
    // SAFETY: a window handle and an index; nothing is borrowed.
    unsafe {
        GetWindowLongPtrW(window as Handle, GWL_EXSTYLE)
    }
    #[cfg(target_pointer_width = "32")]
    // SAFETY: as above.
    unsafe {
        GetWindowLongW(window as Handle, GWL_EXSTYLE) as isize
    }
}

#[link(name = "user32")]
extern "system" {
    fn SetWindowPos(
        window: Handle,
        after: Handle,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        flags: u32,
    ) -> i32;
}

/// `SetWindowPos` flags: the window does not move, resize, change order or
/// take the focus, but its frame is redone.
const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_FRAMECHANGED: u32 = 0x0020;

/// Replaces the extended styles of a window.
fn set_ex_style(window: isize, style: isize) {
    #[cfg(target_pointer_width = "64")]
    // SAFETY: as above.
    unsafe {
        SetWindowLongPtrW(window as Handle, GWL_EXSTYLE, style);
    }
    #[cfg(target_pointer_width = "32")]
    // SAFETY: as above.
    unsafe {
        SetWindowLongW(window as Handle, GWL_EXSTYLE, style as i32);
    }
}

/// Replaces the extended styles and tells Windows the frame has changed.
/// The taskbar button and the Alt+Tab entry come from the extended style
/// the shell read when the window was made; without the frame change it
/// never reads the new one, and the button stays. This is for that style
/// change only: done around every show it makes Windows redo the frame
/// while the window is coming up, and the compositor can be left holding
/// a blank frame — the black window. The focus style below changes
/// without it.
fn set_ex_style_framed(window: isize, style: isize) {
    set_ex_style(window, style);
    // SAFETY: a window handle, a null insert-after (unused with NOZORDER)
    // and zero sizes (unused with NOSIZE); nothing is borrowed.
    unsafe {
        SetWindowPos(
            window as Handle,
            null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOSIZE | SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

/// Makes the window a tool window: it is left off the taskbar and out of
/// Alt+Tab, as `type: "toolbar"` and `skipTaskbar` leave the Electron app's
/// window. Says whether the window now has the style, read back rather
/// than assumed.
pub fn hide_from_taskbar(window: isize) -> bool {
    if is_tool_window(window) {
        return true;
    }
    let style = ex_style(window);
    set_ex_style_framed(window, (style | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW);
    is_tool_window(window)
}

/// Whether the window is a tool window with no taskbar button of its own:
/// the style `hide_from_taskbar` puts on it, read back.
pub fn is_tool_window(window: isize) -> bool {
    let style = ex_style(window);
    style & WS_EX_TOOLWINDOW != 0 && style & WS_EX_APPWINDOW == 0
}

/// Gives the window the keyboard focus. Windows lets a process do this
/// while it is the one the user is working with, which is what starting the
/// app is; at any other time the call is refused and nothing happens.
pub fn focus(window: isize) {
    #[link(name = "user32")]
    extern "system" {
        fn SetForegroundWindow(window: Handle) -> i32;
    }
    // SAFETY: a window handle, and nothing borrowed.
    unsafe {
        SetForegroundWindow(window as Handle);
    }
}

/// Keeps a window from taking the keyboard focus for as long as it lives.
///
/// A window that is shown while this is held appears without becoming the
/// foreground window; the style is put back when it is dropped, so that a
/// click on the window still focuses it afterwards.
pub struct Inactive {
    window: isize,
    style: isize,
}

impl Inactive {
    pub fn begin(window: isize) -> Inactive {
        let style = ex_style(window);
        set_ex_style(window, style | WS_EX_NOACTIVATE);
        Inactive { window, style }
    }
}

impl Drop for Inactive {
    fn drop(&mut self) {
        set_ex_style(self.window, self.style);
    }
}

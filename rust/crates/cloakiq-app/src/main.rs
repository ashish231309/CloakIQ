//! The CloakIQ interface.

slint::include_modules!();

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::{ComponentHandle, Timer, TimerMode};

use cloakiq_core::VERSION;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let selftest = args.iter().any(|a| a == "--selftest");
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("cloakiq-app {VERSION}");
        return;
    }

    let window = match MainWindow::new() {
        Ok(window) => window,
        Err(err) => {
            eprintln!("The window could not be created: {err}");
            std::process::exit(1);
        }
    };
    let tray = match Tray::new() {
        Ok(tray) => tray,
        Err(err) => {
            eprintln!("The tray icon could not be created: {err}");
            std::process::exit(1);
        }
    };
    tray.set_tray_tooltip("CloakIQ".into());

    let weak = window.as_weak();
    window.on_ask(move || {
        if let Some(window) = weak.upgrade() {
            window.set_status("asked".into());
        }
    });

    let weak = window.as_weak();
    tray.on_show_window(move || {
        if let Some(window) = weak.upgrade() {
            let _ = window.show();
        }
    });

    if selftest {
        run_selftest(&window);
    }
    if let Err(err) = window.run() {
        eprintln!("The interface stopped: {err}");
        std::process::exit(1);
    }
}

/// The window handle Windows gave the window, once there is one.
fn hwnd(window: &MainWindow) -> Option<isize> {
    let outer = window.window().window_handle();
    let handle = outer.window_handle().ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(win32) => Some(win32.hwnd.get() as isize),
        _ => None,
    }
}

/// Starts the interface, checks that the window exists and that Windows
/// accepts the capture exclusion, then quits. Used by the CI job.
fn run_selftest(window: &MainWindow) {
    println!("selftest: version {VERSION}");
    println!(
        "selftest: backend {}",
        std::env::var("SLINT_BACKEND").unwrap_or_else(|_| "default".to_string())
    );
    let weak = window.as_weak();
    let timer = Timer::default();
    timer.start(
        TimerMode::SingleShot,
        std::time::Duration::from_millis(600),
        move || {
            let Some(window) = weak.upgrade() else { return };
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
                    let mut stealth = cloakiq_win::Stealth::new(cloakiq_win::Win32Affinity);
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
                Err(err) => println!("selftest: snapshot failed: {err}"),
            }
            let _ = slint::quit_event_loop();
        },
    );
    std::mem::forget(timer);
}

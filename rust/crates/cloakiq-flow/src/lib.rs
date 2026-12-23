//! The app without its window.
//!
//! Everything CloakIQ does when nothing is being drawn: what it knows
//! (`state`), what the interface and the shortcuts ask for (`app`), how an
//! answer is asked for and shown (`answers`), how a call is listened to
//! (`live`), how a meeting is noticed (`meetings`), how a resume file is
//! read into the profile (`resume_import`) and what is written to disk
//! (`persist`). The machine is reached through the [`Platform`] trait,
//! so all of it is tested with a stand-in; `cloakiq-app` is the window and
//! the one implementation of that trait.

pub mod answers;
pub mod app;
pub mod format;
pub mod live;
pub mod meetings;
pub mod persist;
pub mod platform;
pub mod resume_import;
pub mod state;

pub use app::App;
pub use platform::Platform;

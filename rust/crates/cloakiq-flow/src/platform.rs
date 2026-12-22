//! What the app needs of the machine it runs on.
//!
//! Everything the app does that is not drawing is done through this trait:
//! the network, the sound card, the screen, the store's seal, the clock. The
//! app itself is written against it, so it runs — and is tested — with a
//! stand-in; `main.rs` is the one place that calls Windows.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use std::sync::Arc;

use cloakiq_audio::socket::Connector;
use cloakiq_core::export::LocalTime;
use cloakiq_core::provider::Http;
use cloakiq_core::shortcuts::Shortcuts;
use cloakiq_core::store::Protector;

/// The machine.
pub trait Platform: Send + Sync + 'static {
    /// The client every provider request goes through. One is made for the
    /// app and shared by every request.
    fn http(&self) -> Arc<dyn Http + Send + Sync>;

    /// Opens the sockets the speech stream talks through.
    fn connector(&self) -> Box<dyn Connector + Send>;

    /// Seals and opens the store.
    fn protector(&self) -> Arc<dyn Protector + Send + Sync>;

    /// Where the app keeps its files: `%APPDATA%`.
    fn app_data(&self) -> PathBuf;

    /// Where exported transcripts are written.
    fn downloads(&self) -> PathBuf;

    /// The display nearest the cursor, as a `data:image/jpeg;base64,` URL.
    fn screenshot(&self) -> Result<String, String>;

    /// Starts capturing what the computer is playing and sending it as
    /// ten-millisecond frames of 16-bit mono audio at 16 kHz. The capture
    /// ends when `stop` is set. The error is what the user is shown when
    /// listening cannot start.
    fn capture(&self, audio: Sender<Vec<i16>>, stop: Arc<AtomicBool>) -> Result<(), String>;

    /// The local time of a moment in milliseconds since the Unix epoch.
    fn local_time(&self, ts: f64) -> LocalTime;

    /// Registers these shortcuts in place of the ones that are registered.
    /// The answer is the labels of the actions another program holds.
    fn apply_shortcuts(&self, bindings: &Shortcuts) -> Result<Vec<String>, String>;
}

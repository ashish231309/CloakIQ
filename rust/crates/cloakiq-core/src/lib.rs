//! The parts of CloakIQ that have no interface and no platform.
//!
//! Audio framing, the timing of a live turn, the question detector and the
//! small JSON reader everything else shares. None of it has an external
//! dependency.

pub mod detector;
pub mod detector_data;
pub mod json;
pub mod pcm;
pub mod turn;
pub mod version;

pub use version::VERSION;

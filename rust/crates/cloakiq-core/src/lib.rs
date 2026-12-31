//! The parts of CloakIQ that have no interface and no platform.
//!
//! The question detector, the prompts, the settings store, the timing of a
//! live turn, the resume reader and the small JSON reader everything else
//! shares. None of it has an external dependency.

pub mod ai;
pub mod attachments;
pub mod catalog;
pub mod chain;
pub mod crypto;
pub mod detector;
pub mod detector_data;
pub mod export;
pub mod hedge;
pub mod image;
pub mod json;
pub mod keys;
pub mod languages;
pub mod meetings;
pub mod notes;
pub mod pcm;
pub mod prompts;
pub mod prompts_data;
pub mod provider;
pub mod regex;
pub mod resume;
pub mod shortcuts;
pub mod store;
pub mod text;
pub mod tinyasr;
pub mod turn;
pub mod unicode;
pub mod unicode_data;
pub mod version;

pub use version::VERSION;

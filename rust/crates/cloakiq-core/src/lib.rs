//! The parts of CloakIQ that have no interface and no platform.
//!
//! Milestone 0 of the Rust workspace: audio framing, the timing of a live
//! turn, and the contract the question detector will be plugged in at. The
//! detector itself is still the TypeScript one
//! (`src/lib/questionDetector.ts`) until it is ported.

pub mod detector;
pub mod pcm;
pub mod turn;
pub mod version;

pub use version::VERSION;

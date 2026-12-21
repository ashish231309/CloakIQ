//! The version of the Rust workspace, which is the app's version.

/// Taken from `Cargo.toml`, where it is kept equal to `package.json` by
/// `scripts/check-rust-version.mjs`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

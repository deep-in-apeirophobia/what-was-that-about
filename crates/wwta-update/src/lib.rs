//! Self-update for What Was That About.
//!
//! Releases are split into two components that update independently: the web UI (small,
//! changes most often) and the native executable (large, shipped as binary deltas). See
//! `manifest` for the release format, `publish` for the CI side and `client` for the app.

pub mod files;
pub mod manifest;
pub mod overlay;
pub mod state;

#[cfg(feature = "client")]
pub mod client;
#[cfg(feature = "codec")]
pub mod codec;
#[cfg(feature = "publish")]
pub mod publish;
#[cfg(feature = "codec")]
pub mod sign;

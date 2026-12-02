//! What a release channel publishes.
//!
//! Every channel (`stable` from `main`, `nightly` from `dev`) has a pointer release
//! (`channel-<name>`) whose `channel.json` holds the signed manifest of its newest build. The
//! manifest describes two components per platform, each updatable on its own:
//!
//! * `frontend`: the web UI (a few hundred KB). Shipped as packs of the files that changed
//!   since recent builds, plus a full pack.
//! * `native`: the app executable (everything Rust). Only republished when the native sources
//!   change (`native_id`); shipped as zstd binary deltas from recent versions, plus the full
//!   compressed binary.
//!
//! Blobs live in the release of the build that first produced them, so a build that only
//! changed the UI points at the native binary of an older release.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::files::FileEntry;

pub const SCHEMA: u32 = 1;

/// `channel.json`: the manifest as a JSON string plus its Ed25519 signature over those bytes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Envelope {
    pub manifest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub schema: u32,
    pub channel: String,
    /// CI run number; increases with every published build, across channels.
    pub build: u64,
    /// `package.json` version.
    pub version: String,
    pub tag: String,
    pub notes_url: String,
    pub published_at: String,
    pub platforms: BTreeMap<String, Platform>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Platform {
    /// Installer for people who can't update in place (read-only install location).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installer_url: Option<String>,
    pub native: Native,
    pub frontend: Frontend,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Native {
    /// Build whose executable this is (older than the manifest when only the UI changed).
    pub build: u64,
    /// Fingerprint of the native sources; executables with the same id are interchangeable.
    pub native_id: String,
    /// SHA-256 and size of the uncompressed executable.
    pub sha256: String,
    pub size: u64,
    /// Id of the frontend compiled into this executable.
    pub frontend_id: String,
    pub full: Blob,
    /// zstd `--patch-from` deltas, keyed by the SHA-256 of the executable they apply to.
    #[serde(default)]
    pub deltas: Vec<Delta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Frontend {
    /// `files::table_id(files)`
    pub id: String,
    pub build: u64,
    pub files: Vec<FileEntry>,
    /// tar.zst of every file.
    pub full: Blob,
    /// tar.zst of the files missing from another frontend, keyed by that frontend's id.
    #[serde(default)]
    pub deltas: Vec<Delta>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blob {
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Delta {
    pub from: String,
    #[serde(flatten)]
    pub blob: Blob,
}

/// `history.json` next to `channel.json`: what the publisher needs to build deltas from
/// recent versions. Newest first. Not read by the app.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct History {
    #[serde(default)]
    pub platforms: BTreeMap<String, PlatformHistory>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlatformHistory {
    #[serde(default)]
    pub frontends: Vec<FrontendRecord>,
    #[serde(default)]
    pub natives: Vec<NativeRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrontendRecord {
    pub id: String,
    pub build: u64,
    pub files: Vec<FileEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NativeRecord {
    pub build: u64,
    pub native_id: String,
    pub sha256: String,
    pub full: Blob,
}

/// The platform key of the running binary, matching the CI matrix names.
pub fn current_platform() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("windows-x64"),
        ("linux", "x86_64") => Some("linux-x64"),
        ("macos", "aarch64") => Some("macos-arm64"),
        ("macos", "x86_64") => Some("macos-x64"),
        _ => None,
    }
}

/// Where a channel's pointer file lives.
pub fn channel_url(repo: &str, channel: &str) -> String {
    format!("https://github.com/{repo}/releases/download/channel-{channel}/channel.json")
}

/// A build's version as its release tag names it (without the leading `v`): CI tags stable
/// builds `v<version>-build.<n>` and other channels `v<version>-<channel>.<n>`. Builds
/// without a number (local ones) get `<version>-<channel>`.
pub fn release_version(version: &str, channel: &str, build: Option<u64>) -> String {
    match (channel, build) {
        ("stable", Some(b)) => format!("{version}-build.{b}"),
        (channel, Some(b)) => format!("{version}-{channel}.{b}"),
        (channel, None) => format!("{version}-{channel}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_version_matches_ci_tags() {
        assert_eq!(
            release_version("0.2.0", "stable", Some(42)),
            "0.2.0-build.42"
        );
        assert_eq!(
            release_version("0.2.0", "nightly", Some(42)),
            "0.2.0-nightly.42"
        );
        assert_eq!(release_version("0.2.0", "ci", Some(7)), "0.2.0-ci.7");
        assert_eq!(release_version("0.2.0", "dev", None), "0.2.0-dev");
    }
}

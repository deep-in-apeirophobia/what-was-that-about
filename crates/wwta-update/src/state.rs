//! What the updater has installed, kept in `<updates dir>/state.json`.
//!
//! Each installed component starts unverified. Every launch that uses it counts a boot; the
//! UI marks it verified once it has rendered. A component that fails to get there in
//! `MAX_BOOTS` launches is rolled back and its build is never offered again.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::files::FileEntry;

pub const MAX_BOOTS: u32 = 3;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// Downloaded UI, served instead of the one compiled into the executable.
    pub frontend: Option<FrontendOverlay>,
    /// Linux: downloaded executable the installed one hands over to at launch.
    pub native: Option<NativeOverlay>,
    /// Windows/macOS: the executable was replaced in place; `backup` is the previous one.
    pub swap: Option<NativeSwap>,
    /// Builds that failed to start and are never installed again.
    pub bad_builds: Vec<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrontendOverlay {
    pub id: String,
    pub build: u64,
    /// Only served by executables with this native id.
    pub native_id: String,
    /// Directory name under `<updates dir>/frontend/`.
    pub dir: String,
    #[serde(default)]
    pub verified: bool,
    #[serde(default)]
    pub boots: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NativeOverlay {
    pub build: u64,
    pub native_id: String,
    pub sha256: String,
    pub path: PathBuf,
    #[serde(default)]
    pub verified: bool,
    #[serde(default)]
    pub boots: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NativeSwap {
    pub build: u64,
    pub native_id: String,
    pub exe: PathBuf,
    pub backup: PathBuf,
    #[serde(default)]
    pub verified: bool,
    #[serde(default)]
    pub boots: u32,
}

/// `manifest.json` inside a frontend overlay directory.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OverlayManifest {
    pub id: String,
    pub build: u64,
    pub files: Vec<FileEntry>,
}

impl State {
    pub fn path(dir: &Path) -> PathBuf {
        dir.join("state.json")
    }

    pub fn load(dir: &Path) -> Self {
        std::fs::read(Self::path(dir))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let path = Self::path(dir);
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&tmp, &path)
    }

    pub fn mark_bad(&mut self, build: u64) {
        if !self.bad_builds.contains(&build) {
            self.bad_builds.push(build);
        }
    }

    /// The UI came up: everything in use works.
    pub fn mark_verified(&mut self) -> bool {
        let mut changed = false;
        if let Some(f) = self.frontend.as_mut().filter(|f| !f.verified) {
            f.verified = true;
            f.boots = 0;
            changed = true;
        }
        if let Some(n) = self.native.as_mut().filter(|n| !n.verified) {
            n.verified = true;
            n.boots = 0;
            changed = true;
        }
        if let Some(s) = self.swap.as_mut().filter(|s| !s.verified) {
            s.verified = true;
            s.boots = 0;
            changed = true;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_verify() {
        let dir = tempfile::tempdir().unwrap();
        assert!(State::load(dir.path()).frontend.is_none());
        let s = State {
            frontend: Some(FrontendOverlay {
                id: "a".into(),
                build: 5,
                native_id: "n".into(),
                dir: "a".into(),
                verified: false,
                boots: 2,
            }),
            ..Default::default()
        };
        s.save(dir.path()).unwrap();
        let mut s = State::load(dir.path());
        assert_eq!(s.frontend.as_ref().unwrap().boots, 2);
        assert!(s.mark_verified());
        assert!(!s.mark_verified());
        assert_eq!(s.frontend.as_ref().unwrap().boots, 0);
        s.mark_bad(5);
        s.mark_bad(5);
        assert_eq!(s.bad_builds, [5]);
    }
}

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
    /// Channel it came from; an older build of another channel is a deliberate switch.
    #[serde(default)]
    pub channel: String,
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

/// What the calling process runs, for `State::mark_verified`.
#[derive(Debug, Clone, Default)]
pub struct Running {
    /// Id of the frontend overlay being served (None: the compiled-in UI).
    pub frontend_id: Option<String>,
    /// Build compiled into the running executable.
    pub native_build: u64,
    /// The running executable is `State::native`'s.
    pub native_overlay: bool,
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
        // Per process: two running copies may save at once.
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        let mut f = std::fs::File::create(&tmp)?;
        std::io::Write::write_all(&mut f, &serde_json::to_vec_pretty(self)?)?;
        // The swap record must survive a power cut that the swapped executable does.
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, &path)
    }

    pub fn mark_bad(&mut self, build: u64) {
        if !self.bad_builds.contains(&build) {
            self.bad_builds.push(build);
        }
    }

    /// The UI came up: the components this process is actually running work. Staged ones
    /// (e.g. an executable swapped in while the old one still runs) stay unverified.
    pub fn mark_verified(&mut self, running: &Running) -> bool {
        let mut changed = false;
        if let Some(f) = self
            .frontend
            .as_mut()
            .filter(|f| !f.verified && running.frontend_id.as_deref() == Some(f.id.as_str()))
        {
            f.verified = true;
            f.boots = 0;
            changed = true;
        }
        if let Some(n) = self
            .native
            .as_mut()
            .filter(|n| !n.verified && running.native_overlay)
        {
            n.verified = true;
            n.boots = 0;
            changed = true;
        }
        if let Some(s) = self
            .swap
            .as_mut()
            .filter(|s| !s.verified && s.build == running.native_build)
        {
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
            swap: Some(NativeSwap {
                build: 6,
                native_id: "m".into(),
                exe: "x".into(),
                backup: "x.old".into(),
                verified: false,
                boots: 0,
            }),
            ..Default::default()
        };
        s.save(dir.path()).unwrap();
        let mut s = State::load(dir.path());
        assert_eq!(s.frontend.as_ref().unwrap().boots, 2);
        // The old executable with the compiled-in UI verifies neither the overlay nor the
        // executable swapped in for the next launch.
        let old = Running {
            frontend_id: None,
            native_build: 4,
            native_overlay: false,
        };
        assert!(!s.mark_verified(&old));
        let new = Running {
            frontend_id: Some("a".into()),
            native_build: 6,
            native_overlay: false,
        };
        assert!(s.mark_verified(&new));
        assert!(!s.mark_verified(&new));
        assert_eq!(s.frontend.as_ref().unwrap().boots, 0);
        assert!(s.swap.as_ref().unwrap().verified);
        s.mark_bad(5);
        s.mark_bad(5);
        assert_eq!(s.bad_builds, [5]);
    }
}

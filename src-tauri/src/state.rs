//! Shared application state.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, RwLock};

use anyhow::Result;
use wwta_core::db::Db;
use wwta_core::types::{ModelStatus, Settings};

use crate::worker::{CachedEngine, Worker};

pub struct Paths {
    pub data: PathBuf,
    pub models: PathBuf,
    pub library: PathBuf,
    /// Images and voice clips sent in Ask conversations.
    pub attachments: PathBuf,
    pub settings: PathBuf,
    pub vad_model: PathBuf,
}

impl Paths {
    pub fn new(data: PathBuf) -> Result<Self> {
        let models = data.join("models");
        let library = data.join("library");
        let attachments = data.join("attachments");
        std::fs::create_dir_all(&models)?;
        std::fs::create_dir_all(&library)?;
        std::fs::create_dir_all(&attachments)?;
        let vad_model = wwta_core::asr::ensure_vad_model(&data.join("vad"))?;
        Ok(Self {
            settings: data.join("settings.json"),
            data,
            models,
            library,
            attachments,
            vad_model,
        })
    }

    pub fn recording_dir(&self, id: &str) -> PathBuf {
        self.library.join(id)
    }
    /// Remove a recording's folder. Ids come from the UI, so anything that isn't the name of a
    /// folder directly in the library (empty, `..`, a path) is left alone.
    pub fn remove_recording_dir(&self, id: &str) {
        // `file_name` ignores a trailing `/` or `/.`, which the comparison catches
        let plain = Path::new(id).file_name().is_some_and(|name| name == id);
        let dir = self.recording_dir(id);
        if plain && dir.exists() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
    pub fn pcm_path(&self, id: &str) -> PathBuf {
        self.recording_dir(id).join("pcm16k.wav")
    }
    pub fn peaks_path(&self, id: &str) -> PathBuf {
        self.recording_dir(id).join("peaks.u8")
    }
}

/// Tiny counting semaphore for blocking threads (limits parallel decodes).
pub struct Slots {
    free: Mutex<usize>,
    cv: std::sync::Condvar,
}

pub struct SlotGuard<'a>(&'a Slots);

impl Slots {
    pub fn new(n: usize) -> Self {
        Self {
            free: Mutex::new(n),
            cv: std::sync::Condvar::new(),
        }
    }
    pub fn acquire(&self) -> SlotGuard<'_> {
        let mut free = self.free.lock().unwrap();
        while *free == 0 {
            free = self.cv.wait(free).unwrap();
        }
        *free -= 1;
        SlotGuard(self)
    }
}

impl Drop for SlotGuard<'_> {
    fn drop(&mut self) {
        *self.0.free.lock().unwrap() += 1;
        self.0.cv.notify_one();
    }
}

pub struct AppState {
    pub paths: Paths,
    pub decode_slots: Slots,
    pub db: Mutex<Db>,
    pub settings: RwLock<Settings>,
    pub worker: Worker,
    /// Loaded speech engine, shared by the transcription worker (which holds the lock for a
    /// whole job) and voice-message transcription.
    pub engine: Mutex<CachedEngine>,
    /// Running model installs: id -> cancel flag
    pub model_jobs: Mutex<HashMap<String, Arc<AtomicBool>>>,
    /// Transient model status (downloading/converting/error) overriding the on-disk state.
    pub model_status: Mutex<HashMap<String, (ModelStatus, Option<String>)>>,
    /// Running LLM requests: request id -> cancel flag
    pub llm_jobs: Mutex<HashMap<String, Arc<AtomicBool>>>,
    /// Running slide scans: recording id -> cancel flag
    pub slide_jobs: Mutex<HashMap<String, Arc<AtomicBool>>>,
    /// Imports waiting for the web view to decode them: recording id -> telemetry source tag
    /// (`"bbb_link"`, …), so `recording imported` names where they came from.
    pub decode_sources: Mutex<HashMap<String, &'static str>>,
    /// Anonymous usage analytics (no-op when disabled or not configured)
    pub analytics: Arc<crate::telemetry::Analytics>,
    /// Cached OpenRouter model list
    pub llm_models: tokio::sync::Mutex<Option<Vec<wwta_core::types::LlmModelInfo>>>,
}

/// Load settings; `earlier_install` marks an install from a build before languages (see
/// `Settings::from_stored`).
pub fn load_settings(path: &Path, earlier_install: bool) -> Settings {
    let json = std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
    // A file that exists but can't be read is corrupt: don't guess a Persian-only past from
    // the library, start from the defaults (only a missing file means an old install).
    Settings::from_stored(json, earlier_install && !path.exists())
}

pub fn store_settings(path: &Path, s: &Settings) -> Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("json.tmp");
    // it holds the OpenRouter key and the MCP token: only this user may read it, from the
    // first byte (a leftover from an interrupted save is replaced)
    let _ = std::fs::remove_file(&tmp);
    let mut open = std::fs::OpenOptions::new();
    open.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open.mode(0o600);
    }
    let mut f = open.open(&tmp)?;
    f.write_all(&serde_json::to_vec_pretty(s)?)?;
    drop(f);
    std::fs::rename(&tmp, path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

impl AppState {
    /// Change the saved settings: `change` gets the current ones, and the result is stored and
    /// used, all under one lock, so two changes at once can't undo each other (a token made
    /// new meanwhile stays). Returns the settings before and after. Don't read
    /// `self.settings()` in `change`.
    pub fn update_settings(
        &self,
        change: impl FnOnce(&mut Settings),
    ) -> Result<(Settings, Settings)> {
        let mut current = self.settings.write().unwrap();
        let mut new = current.clone();
        change(&mut new);
        store_settings(&self.paths.settings, &new)?;
        let old = std::mem::replace(&mut *current, new.clone());
        Ok((old, new))
    }

    pub fn settings(&self) -> Settings {
        self.settings.read().unwrap().clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_folders_in_the_library_are_removed() {
        let data = std::env::temp_dir().join(format!("wwta-state-{}", uuid::Uuid::new_v4()));
        let dir = |name: &str| data.join(name);
        let paths = Paths {
            models: dir("models"),
            library: dir("library"),
            attachments: dir("attachments"),
            settings: dir("settings.json"),
            vad_model: dir("vad"),
            data: data.clone(),
        };
        for d in ["models", "library/a/slides", "library/b"] {
            std::fs::create_dir_all(dir(d)).unwrap();
        }
        let absolute = dir("models").to_string_lossy().into_owned();
        for id in [
            "",
            ".",
            "..",
            "../models",
            "a/slides",
            "a/",
            "a/.",
            "missing",
            &absolute,
        ] {
            paths.remove_recording_dir(id);
        }
        assert!(dir("models").exists() && dir("library/a/slides").exists());
        paths.remove_recording_dir("a");
        assert!(!dir("library/a").exists() && dir("library/b").exists());
        std::fs::remove_dir_all(&data).unwrap();
    }
}

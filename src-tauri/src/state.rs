//! Shared application state.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, RwLock};

use anyhow::Result;
use wwta_core::acp::{AcpError, AgentClient, AgentConfig};
use wwta_core::db::Db;
use wwta_core::types::{AgentSettings, ModelStatus, Settings};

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
    /// The local coding agent (AI provider "agent"), for the config it was made with. Its
    /// process starts with the first request; see [`AppState::agent_client`].
    pub agent: Mutex<AgentSlot>,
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

    /// The agent for the saved settings. Clones share one agent process; a config that
    /// changed (agent, model, effort) gets a new client and the old one is shut down.
    pub fn agent_client(&self) -> Result<AgentClient, AcpError> {
        loop {
            // Building the config can take a moment (it may search PATH): if the settings
            // changed meanwhile (`drop_agent` ran), start over with the new ones, so a client
            // for the replaced agent is never put back.
            let generation = self.agent.lock().unwrap().generation;
            let s = self.settings();
            // switched away from the agent meanwhile (or never on it): start nothing
            if s.ai_provider != "agent" {
                return Err(AcpError::Cancelled);
            }
            let cfg = self.agent_config(&s.agent, &s.llm_effort)?;
            let mut slot = self.agent.lock().unwrap();
            if slot.generation != generation {
                continue;
            }
            let (client, old) = slot.get(cfg);
            drop(slot);
            if let Some(old) = old {
                retire(old);
            }
            return Ok(client);
        }
    }

    /// Shut the agent down after the AI provider or the agent settings changed; the next
    /// request starts the new one. Call it after the new settings are in place.
    pub fn drop_agent(&self) {
        let mut slot = self.agent.lock().unwrap();
        slot.generation += 1;
        if let Some(old) = slot.take() {
            drop(slot);
            retire(old);
        }
    }

    /// Stop the agent process now (app exit).
    pub async fn shutdown_agent(&self) {
        let current = self.agent.lock().unwrap().take();
        if let Some(c) = current {
            c.shutdown().await;
        }
    }

    /// How to start the agent `agent` describes (not necessarily the saved one): in an empty
    /// working folder of our own, with the app itself as the tool relay. In debug builds
    /// `WWTA_ACP_AGENT` replaces the command (see [`agent_override`]).
    pub fn agent_config(
        &self,
        agent: &AgentSettings,
        effort: &str,
    ) -> Result<AgentConfig, AcpError> {
        let agent = match debug_agent_override() {
            Some(cmd) => agent_override(agent, &cmd).unwrap_or_else(|| agent.clone()),
            None => agent.clone(),
        };
        let cwd = self.paths.data.join("agent-workdir");
        std::fs::create_dir_all(&cwd).map_err(|e| {
            AcpError::Protocol(format!(
                "couldn't create the agent's working folder ({})",
                e.kind()
            ))
        })?;
        AgentConfig::from_settings(&agent, effort, cwd, relay_command()?)
    }
}

/// Holds the current agent client and the config it was made with (the client knows it).
#[derive(Default)]
pub struct AgentSlot {
    client: Option<AgentClient>,
    /// Counts settings changes that dropped the agent (see [`AppState::agent_client`]).
    generation: u64,
}

impl AgentSlot {
    /// The client for `cfg`: the current one when its config is equal, else a new one; the
    /// replaced client is returned to be shut down.
    pub fn get(&mut self, cfg: AgentConfig) -> (AgentClient, Option<AgentClient>) {
        match &self.client {
            Some(c) if *c.config() == cfg => (c.clone(), None),
            _ => {
                let client = AgentClient::new(cfg);
                let old = self.client.replace(client.clone());
                (client, old)
            }
        }
    }

    pub fn take(&mut self) -> Option<AgentClient> {
        self.client.take()
    }
}

/// Stop a replaced agent in the background, for good. A request still running on it fails,
/// and so do its later steps (they never start the old agent again).
fn retire(old: AgentClient) {
    tauri::async_runtime::spawn(async move { old.close().await });
}

/// The program and leading arguments an agent runs to start our tool relay: this
/// executable (the AppImage itself when running from one, since its mount is private).
fn relay_command() -> Result<(PathBuf, Vec<String>), AcpError> {
    let exe = std::env::var_os("APPIMAGE")
        .filter(|_| cfg!(target_os = "linux"))
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(Ok)
        .unwrap_or_else(std::env::current_exe)
        .map_err(|e| {
            AcpError::Protocol(format!("can't find the app's own program ({})", e.kind()))
        })?;
    Ok((exe, vec![wwta_core::acp::relay::RELAY_FLAG.to_string()]))
}

/// `WWTA_ACP_AGENT` ("program arg arg…"), read in debug builds only: the counterpart of
/// `WWTA_OPENROUTER_BASE` for end-to-end runs against a scripted agent.
fn debug_agent_override() -> Option<String> {
    if cfg!(debug_assertions) {
        std::env::var("WWTA_ACP_AGENT").ok()
    } else {
        None
    }
}

/// `agent` with its command replaced by `cmd` (split on whitespace) as a custom agent; the
/// model and environment stay. None when `cmd` is blank.
pub fn agent_override(agent: &AgentSettings, cmd: &str) -> Option<AgentSettings> {
    let mut words = cmd.split_whitespace().map(String::from);
    let command = words.next()?;
    Some(AgentSettings {
        preset: "custom".into(),
        command,
        args: words.collect(),
        allow_npx: false,
        ..agent.clone()
    })
}

/// Whether a settings change has to replace the running agent.
pub fn agent_changed(old: &Settings, new: &Settings) -> bool {
    old.ai_provider != new.ai_provider
        || old.agent != new.agent
        || (new.ai_provider == "agent" && old.llm_effort != new.llm_effort)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(model: &str) -> AgentConfig {
        let s = AgentSettings {
            preset: "custom".into(),
            command: "fake".into(),
            model: model.into(),
            ..Default::default()
        };
        AgentConfig::from_settings(&s, "", "/w".into(), ("/app".into(), vec![])).unwrap()
    }

    #[test]
    fn slot_keeps_the_client_while_the_config_is_the_same() {
        let mut slot = AgentSlot::default();
        let (a, old) = slot.get(cfg(""));
        assert!(old.is_none());
        let (b, old) = slot.get(cfg(""));
        assert!(old.is_none());
        assert_eq!(a.config(), b.config());
        // another model is another config: a new client, the old one handed back
        let (c, old) = slot.get(cfg("m"));
        assert_eq!(old.unwrap().config(), a.config());
        assert_eq!(c.config().model.as_deref(), Some("m"));
        assert_eq!(slot.take().unwrap().config(), c.config());
        assert!(slot.take().is_none());
    }

    #[test]
    fn override_replaces_the_command_only() {
        let agent = AgentSettings {
            preset: "claude".into(),
            env: vec![("A".into(), "1".into())],
            allow_npx: true,
            model: "m".into(),
            ..Default::default()
        };
        let o = agent_override(&agent, " wwta  fake-acp-agent --script s.json ").unwrap();
        assert_eq!(o.preset, "custom");
        assert_eq!(o.command, "wwta");
        assert_eq!(o.args, ["fake-acp-agent", "--script", "s.json"]);
        assert_eq!(
            (o.env, o.model, o.allow_npx),
            (agent.env.clone(), "m".into(), false)
        );
        assert!(agent_override(&agent, "  ").is_none());
    }

    #[test]
    fn agent_changes_that_need_a_new_process() {
        let old = Settings::default();
        let mut new = old.clone();
        assert!(!agent_changed(&old, &new));
        new.llm_effort = "high".into();
        assert!(!agent_changed(&old, &new), "effort only matters for agents");
        new.ai_provider = "agent".into();
        assert!(agent_changed(&old, &new));
        let old = new.clone();
        new.llm_effort = "low".into();
        assert!(agent_changed(&old, &new));
        let mut new = old.clone();
        new.agent.model = "m".into();
        assert!(agent_changed(&old, &new));
        let mut new = old.clone();
        new.openrouter_api_key = "k".into();
        assert!(!agent_changed(&old, &new));
    }

    #[test]
    fn relay_is_this_program() {
        let (exe, args) = relay_command().unwrap();
        assert!(exe.is_absolute());
        assert_eq!(args, ["--wwta-tool-relay"]);
    }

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

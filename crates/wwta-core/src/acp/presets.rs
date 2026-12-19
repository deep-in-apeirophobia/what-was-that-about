//! Compiled-in agent presets, their install and sign-in hints, and detection of what is
//! installed (design section 3, "Launching agents"). Chunk A1 fills this in.

use std::path::PathBuf;

use serde::Serialize;

use super::AcpError;
use crate::types::AgentSettings;

/// One preset as Settings shows it (`detect_agents`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetStatus {
    pub id: &'static str,
    pub name: &'static str,
    /// The resolved program, when installed.
    pub found: Option<PathBuf>,
    /// Not installed, but it has an npm adapter and `npx` was found.
    pub npx_available: bool,
    pub install_hint: &'static str,
    pub login_hint: &'static str,
}

/// Every preset except "custom", with what is installed. Searches PATH and well-known
/// folders, so call it off the async runtime.
pub fn detect() -> Vec<PresetStatus> {
    // A1: the preset table and the resolver.
    Vec::new()
}

/// Program, arguments and environment that start the agent `s` names (program not yet
/// resolved; see `process::resolve`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Launch {
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// The [`Launch`] for these settings: the user's command for "custom", otherwise the
/// preset's (its npx form when `allow_npx` and the adapter isn't installed), with the
/// preset's environment and then the user's `env`.
pub fn launch(s: &AgentSettings) -> Result<Launch, AcpError> {
    match s.preset.as_str() {
        "" => Err(AcpError::Missing {
            hint: "choose an agent in Settings".into(),
        }),
        "custom" if s.command.trim().is_empty() => Err(AcpError::Missing {
            hint: "enter the agent's command in Settings".into(),
        }),
        "custom" => Ok(Launch {
            program: s.command.trim().to_string(),
            args: s.args.clone(),
            env: s.env.clone(),
        }),
        // A1: claude, codex, gemini, antigravity.
        _ => Err(AcpError::not_implemented()),
    }
}

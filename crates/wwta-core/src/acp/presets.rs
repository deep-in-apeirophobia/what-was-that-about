//! Compiled-in agent presets, their install and sign-in hints, and detection of what is
//! installed (design section 3, "Launching agents").

use std::path::PathBuf;

use serde::Serialize;

use super::{process, AcpError};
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

/// A compiled-in agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    /// The ACP program to look for on PATH.
    pub program: &'static str,
    pub args: &'static [&'static str],
    /// npm package that `npx -y` can run when the program isn't installed.
    pub npm: Option<&'static str>,
    /// Environment we always set for this agent.
    pub env: &'static [(&'static str, &'static str)],
    pub install_hint: &'static str,
    pub login_hint: &'static str,
}

/// What an agent run through npx needs.
pub const NODE_HINT: &str = "This agent needs Node.js 22 or newer.";

pub const PRESETS: &[Preset] = &[
    Preset {
        id: "claude",
        name: "Claude Code",
        program: "claude-agent-acp",
        args: &[],
        npm: Some("@agentclientprotocol/claude-agent-acp"),
        env: &[],
        install_hint: "Claude Code's ACP adapter isn't installed. Install it with `npm i -g @agentclientprotocol/claude-agent-acp`, or allow running it with npx.",
        login_hint: "Sign in to Claude Code first: run `claude` in a terminal and log in, then press Test again.",
    },
    Preset {
        id: "codex",
        name: "Codex",
        program: "codex-acp",
        args: &[],
        npm: Some("@agentclientprotocol/codex-acp"),
        // starts sessions in read-only mode: no edits or commands without asking (and we refuse)
        env: &[("INITIAL_AGENT_MODE", "read-only")],
        install_hint: "Codex's ACP adapter isn't installed. Install it with `npm i -g @agentclientprotocol/codex-acp`, or allow running it with npx.",
        login_hint: "Sign in to Codex first: run `codex` in a terminal and log in, or press Sign in, then press Test again.",
    },
    Preset {
        id: "gemini",
        name: "Gemini CLI",
        program: "gemini",
        // older versions only know --experimental-acp; the client retries with it once
        args: &["--acp"],
        npm: None,
        env: &[],
        install_hint: "Gemini CLI isn't installed. Install it with `npm i -g @google/gemini-cli`.",
        login_hint: "Sign in to Gemini CLI first: run `gemini` in a terminal and log in, then press Test again.",
    },
    Preset {
        id: "antigravity",
        name: "Antigravity (experimental)",
        program: "antigravity",
        args: &["acp", "--process-per-session"],
        npm: None,
        env: &[],
        install_hint: "Antigravity isn't installed, or its `antigravity` command isn't on PATH.",
        login_hint: "Sign in to Antigravity first: open it and log in, then press Test again.",
    },
];

/// Hints for a custom command (no program name: errors may be reported).
pub const CUSTOM_INSTALL_HINT: &str =
    "The agent's program wasn't found. Check the command in Settings.";
pub const CUSTOM_LOGIN_HINT: &str =
    "Sign in to the agent first (see its documentation), then press Test again.";

pub fn get(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.id == id)
}

/// The hint for [`AcpError::Missing`] when preset `id` can't be started with `program`.
pub fn install_hint(id: &str, program: &str) -> &'static str {
    if program == "npx" {
        return NODE_HINT;
    }
    get(id).map_or(CUSTOM_INSTALL_HINT, |p| p.install_hint)
}

/// The hint for [`AcpError::Auth`].
pub fn login_hint(id: &str) -> &'static str {
    get(id).map_or(CUSTOM_LOGIN_HINT, |p| p.login_hint)
}

/// Every preset except "custom", with what is installed. Searches PATH and well-known
/// folders, so call it off the async runtime.
pub fn detect() -> Vec<PresetStatus> {
    let npx = std::cell::OnceCell::new();
    PRESETS
        .iter()
        .map(|p| {
            let found = process::find(p.program);
            let npx_available = found.is_none()
                && p.npm.is_some()
                && *npx.get_or_init(|| process::find("npx").is_some());
            PresetStatus {
                id: p.id,
                name: p.name,
                found,
                npx_available,
                install_hint: p.install_hint,
                login_hint: p.login_hint,
            }
        })
        .collect()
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
/// preset's environment and then the user's `env`. May search PATH (see [`detect`]).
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
        id => {
            let p = get(id).ok_or_else(|| AcpError::Protocol("unknown agent preset".into()))?;
            let env = p
                .env
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .chain(s.env.iter().cloned())
                .collect();
            let npx = p
                .npm
                .filter(|_| s.allow_npx && process::find(p.program).is_none());
            Ok(match npx {
                Some(pkg) => Launch {
                    program: "npx".into(),
                    args: vec!["-y".into(), pkg.into()],
                    env,
                },
                None => Launch {
                    program: p.program.into(),
                    args: p.args.iter().map(|a| a.to_string()).collect(),
                    env,
                },
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(preset: &str) -> AgentSettings {
        AgentSettings {
            preset: preset.into(),
            env: vec![("X".into(), "1".into())],
            ..Default::default()
        }
    }

    #[test]
    fn presets_launch_their_programs() {
        let l = launch(&settings("gemini")).unwrap();
        assert_eq!(
            (l.program.as_str(), l.args.as_slice()),
            ("gemini", &["--acp".to_string()][..])
        );
        assert_eq!(l.env, [("X".to_string(), "1".to_string())]);
        let l = launch(&settings("antigravity")).unwrap();
        assert_eq!(l.args, ["acp", "--process-per-session"]);
        // Codex always starts read-only; the user's variables come after ours
        let l = launch(&settings("codex")).unwrap();
        assert_eq!(l.env[0], ("INITIAL_AGENT_MODE".into(), "read-only".into()));
        assert_eq!(l.env[1], ("X".into(), "1".into()));
        assert!(matches!(
            launch(&settings("nope")),
            Err(AcpError::Protocol(_))
        ));
        assert!(matches!(
            launch(&settings("")),
            Err(AcpError::Missing { .. })
        ));
    }

    #[test]
    fn npx_only_when_allowed_and_missing() {
        // claude-agent-acp is not installed on the machines running the tests
        if process::find("claude-agent-acp").is_some() {
            return;
        }
        let l = launch(&settings("claude")).unwrap();
        assert_eq!(l.program, "claude-agent-acp");
        let mut s = settings("claude");
        s.allow_npx = true;
        let l = launch(&s).unwrap();
        assert_eq!(l.program, "npx");
        assert_eq!(l.args, ["-y", "@agentclientprotocol/claude-agent-acp"]);
        // Gemini has no npm adapter
        let mut s = settings("gemini");
        s.allow_npx = true;
        assert_eq!(launch(&s).unwrap().program, "gemini");
    }

    #[test]
    fn hints() {
        assert_eq!(install_hint("claude", "npx"), NODE_HINT);
        assert!(install_hint("claude", "claude-agent-acp").contains("npm i -g"));
        assert_eq!(
            install_hint("custom", "/home/me/agent"),
            CUSTOM_INSTALL_HINT
        );
        assert!(login_hint("codex").contains("Sign in"));
        let d = detect();
        assert_eq!(d.len(), PRESETS.len());
        assert!(d.iter().all(|p| !p.npx_available || p.found.is_none()));
    }
}

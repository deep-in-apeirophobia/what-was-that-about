//! Local coding agents (Claude Code, Codex, Gemini CLI, Antigravity, or any other Agent
//! Client Protocol agent) as the AI backend instead of OpenRouter.
//!
//! WWTA is an ACP v1 client: it starts the agent as a child process and talks JSON-RPC over
//! its stdin/stdout. Two paths use it:
//! - one-shot completions ([`AgentClient::complete`], same shape as
//!   [`crate::llm::Client::complete`]): a session with no tools, one prompt, the text back;
//! - tool-using turns ([`turn::run_turn`], the counterpart of [`crate::agent::Agent::run`]):
//!   the agent runs its own loop and reaches the run's tools through a private MCP server
//!   ([`bridge`]) that the agent starts as `<app> --wwta-tool-relay <port>` ([`relay`]).
//!
//! This module holds the shared types; the submodules hold the parts:
//! [`presets`] (compiled-in agents and detection), [`process`] (finding and spawning the
//! program), [`client`] ([`AgentClient`]), [`session`] ([`Session`]), [`render`] (messages to
//! prompt blocks), [`fake`] (a scripted agent for tests and the CLI), [`bridge`], [`relay`]
//! and [`turn`].

use std::path::PathBuf;

use agent_client_protocol::v1::schema as wire;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::types::AgentSettings;

pub mod bridge;
pub mod client;
#[cfg(any(test, feature = "acp-fake"))]
pub mod fake;
pub mod presets;
pub mod process;
pub mod relay;
pub mod render;
pub mod session;
pub mod turn;

pub use client::AgentClient;
pub use session::Session;

/// Sessions one agent process runs at once; more requests queue.
pub const DEFAULT_MAX_SESSIONS: usize = 2;

/// How to start and use one agent. Two equal configs share one agent process.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AgentConfig {
    /// Preset id from [`presets`] ("claude", "codex", …, or "custom").
    pub preset: String,
    /// Program as configured (a name to look up on PATH, or a path); not yet resolved.
    pub program: String,
    pub args: Vec<String>,
    /// Extra environment on top of the app's: the preset's, then the user's.
    pub env: Vec<(String, String)>,
    /// Working directory of the agent: an empty folder of our own.
    pub cwd: PathBuf,
    /// Model id to select in each session; None: the agent's default.
    pub model: Option<String>,
    /// "low" | "medium" | "high"; None: the agent's default.
    pub effort: Option<String>,
    pub max_sessions: usize,
    /// Program + leading args that start the stdio tool relay, e.g.
    /// `(current_exe, ["--wwta-tool-relay"])`; the bridge appends the port.
    pub relay: (PathBuf, Vec<String>),
}

impl AgentConfig {
    /// The config for the agent chosen in Settings. `effort` is `Settings::llm_effort`.
    /// `WWTA_ACP_MAX_SESSIONS` overrides [`DEFAULT_MAX_SESSIONS`] (for testing).
    pub fn from_settings(
        s: &AgentSettings,
        effort: &str,
        cwd: PathBuf,
        relay: (PathBuf, Vec<String>),
    ) -> Result<Self, AcpError> {
        let launch = presets::launch(s)?;
        let effort = effort.trim();
        let max_sessions = std::env::var("WWTA_ACP_MAX_SESSIONS")
            .ok()
            .and_then(|v| v.trim().parse::<usize>().ok())
            .filter(|n| *n > 0)
            .unwrap_or(DEFAULT_MAX_SESSIONS);
        Ok(Self {
            preset: s.preset.clone(),
            program: launch.program,
            args: launch.args,
            env: launch.env,
            cwd,
            model: Some(s.model.trim().to_string()).filter(|m| !m.is_empty()),
            effort: (!effort.is_empty() && effort != "default").then(|| effort.to_string()),
            max_sessions,
            relay,
        })
    }
}

/// What the agent said about itself in `initialize` (and its first session).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentInfo {
    pub name: String,
    pub version: String,
    /// The agent accepts image content blocks.
    pub image: bool,
    /// The agent accepts audio content blocks.
    pub audio: bool,
    pub system_prompt: SystemPromptSupport,
    /// Choices of the agent's `model` config option; empty if it offers none.
    pub models: Vec<AgentModel>,
    pub current_model: Option<String>,
    pub auth_methods: Vec<AuthMethod>,
    /// Context window in tokens, from the last `usage_update`.
    pub context_size: Option<u64>,
}

/// Whether a session can take our system prompt (`sessionCapabilities.systemPrompt`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SystemPromptSupport {
    /// Not at all: it goes in front of the prompt.
    #[default]
    None,
    /// Appended to the agent's own.
    Append,
    /// Replaces the agent's own.
    Override,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentModel {
    pub id: String,
    pub name: String,
}

/// A way to sign in that the agent offers (`authMethods`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthMethod {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    /// The user signs in by running the agent in a terminal; otherwise the agent does it
    /// itself when we call `authenticate` (for example by opening a browser).
    pub terminal: bool,
}

impl From<&wire::AuthMethod> for AuthMethod {
    fn from(m: &wire::AuthMethod) -> Self {
        Self {
            id: m.id().0.to_string(),
            name: m.name().to_string(),
            description: m.description().map(String::from),
            terminal: matches!(m, wire::AuthMethod::Terminal(_)),
        }
    }
}

/// Errors of the agent backend. The display texts are stable: the UI and telemetry
/// recognise them by prefix. None of them ever includes agent output or stderr.
#[derive(Debug, Clone, thiserror::Error)]
pub enum AcpError {
    #[error("agent not installed: {hint}")]
    Missing { hint: String },
    #[error("agent needs sign-in: {hint}")]
    Auth {
        hint: String,
        methods: Vec<AuthMethod>,
    },
    #[error("agent stopped unexpectedly")]
    Crashed,
    #[error("agent timed out: {0}")]
    Timeout(&'static str),
    #[error("the agent declined to answer")]
    Refused,
    #[error("cancelled")]
    Cancelled,
    /// Never agent output.
    #[error("agent error: {0}")]
    Protocol(String),
}

impl AcpError {
    /// `AgentProbe::error_kind`: "missing" | "auth" | "crashed" | "timeout" | "other".
    pub fn kind(&self) -> &'static str {
        match self {
            AcpError::Missing { .. } => "missing",
            AcpError::Auth { .. } => "auth",
            AcpError::Crashed => "crashed",
            AcpError::Timeout(_) => "timeout",
            AcpError::Refused | AcpError::Cancelled | AcpError::Protocol(_) => "other",
        }
    }
}

/// What a new session gets.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SessionRequest {
    /// System prompt; sent as the agent allows ([`SystemPromptSupport`]).
    pub system: Option<String>,
    /// MCP servers the agent starts for this session (our tool relay, or none).
    pub mcp_servers: Vec<McpServerSpec>,
}

/// A stdio MCP server in `session/new`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerSpec {
    pub name: String,
    /// Absolute path of the program.
    pub command: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// A prompt content block.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Text(String),
    Image { mime: String, data: Vec<u8> },
    Audio { mime: String, data: Vec<u8> },
}

/// Identifies a pending `session/request_permission` within its session.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PermissionId(pub String);

/// What happens during a prompt turn, from `session/update` notifications and requests.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionEvent {
    /// Answer text (`agent_message_chunk`).
    Text(String),
    /// The agent is thinking (`agent_thought_chunk`); the text is not kept.
    Thought,
    /// The agent started a tool call (`tool_call`).
    ToolCall {
        id: String,
        /// The tool's name when the agent reports one (e.g. `mcp__wwta_session__search`).
        name: Option<String>,
        title: String,
        /// The tool's input when the agent reports it (`rawInput`).
        raw_input: Option<Value>,
        /// The ACP tool kind (`execute`, `read`, `other`, …).
        kind: Option<String>,
        /// MCP server and tool, when the agent says so in `_meta` (Gemini CLI does).
        mcp: Option<(String, String)>,
    },
    ToolCallUpdate {
        id: String,
        status: Option<String>,
    },
    /// The agent asks to run something; answer with [`Session::permit`].
    Permission {
        request: PermissionId,
        /// The `toolCallId` the request is about: agents such as Codex send only that (and
        /// a kind and status) for a call they reported earlier with a `tool_call`.
        tool_call_id: Option<String>,
        tool_name: Option<String>,
        title: String,
        raw_input: Option<Value>,
        kind: Option<String>,
        mcp: Option<(String, String)>,
    },
    /// Context use (`usage_update`): tokens used and the window size.
    Usage {
        used: u64,
        size: u64,
        cost_usd: Option<f64>,
    },
    /// The turn ended (the `session/prompt` response).
    Done {
        stop: StopReason,
    },
}

/// Why a prompt turn ended. Serialized like ACP's `stopReason` ("end_turn", …).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    #[default]
    EndTurn,
    MaxTokens,
    MaxTurnRequests,
    Refusal,
    Cancelled,
}

impl From<wire::StopReason> for StopReason {
    fn from(s: wire::StopReason) -> Self {
        match s {
            wire::StopReason::MaxTokens => StopReason::MaxTokens,
            wire::StopReason::MaxTurnRequests => StopReason::MaxTurnRequests,
            wire::StopReason::Refusal => StopReason::Refusal,
            wire::StopReason::Cancelled => StopReason::Cancelled,
            // EndTurn, and reasons added after this schema version
            _ => StopReason::EndTurn,
        }
    }
}

pub use presets::PresetStatus;

/// A model id as it may appear in a stored result's label and in telemetry: model ids come
/// from the agent, so anything that looks like a full path or free text (an absolute, drive or
/// home path, a backslash, more than two `/`, spaces, or over 64 characters) becomes "other".
/// Ids like `sonnet`, `gpt-5.5-codex/high` or `openai/gpt-6:free` pass, and so does a short
/// relative path, which looks the same.
pub fn safe_model_id(model: &str) -> &str {
    let b = model.as_bytes();
    let drive = b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':';
    let ok = !model.is_empty()
        && model.len() <= 64
        && !drive
        && !model.starts_with(['/', '.', '~'])
        && !model.contains("//")
        && model.matches('/').count() <= 2
        && model
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._:@/+-".contains(c));
    if ok {
        model
    } else {
        "other"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_from_custom_settings() {
        let s = AgentSettings {
            preset: "custom".into(),
            command: "opencode".into(),
            args: vec!["acp".into()],
            env: vec![("A".into(), "1".into())],
            allow_npx: false,
            model: " ".into(),
        };
        let relay = (PathBuf::from("/app"), vec!["--wwta-tool-relay".into()]);
        let c = AgentConfig::from_settings(&s, "default", "/w".into(), relay.clone()).unwrap();
        assert_eq!(
            (c.program.as_str(), c.args.as_slice()),
            ("opencode", &["acp".to_string()][..])
        );
        assert_eq!(c.env, s.env);
        assert_eq!((c.model, c.effort), (None, None));
        assert_eq!(c.relay, relay);
        let c = AgentConfig::from_settings(&s, "high", "/w".into(), relay).unwrap();
        assert_eq!(c.effort.as_deref(), Some("high"));
    }

    #[test]
    fn error_texts_keep_their_prefixes() {
        let e = AcpError::Missing { hint: "x".into() };
        assert!(e.to_string().starts_with("agent not installed"));
        assert_eq!(e.kind(), "missing");
        let e = AcpError::Auth {
            hint: "x".into(),
            methods: vec![],
        };
        assert!(e.to_string().starts_with("agent needs sign-in"));
        assert_eq!(AcpError::Timeout("initialize").kind(), "timeout");
        assert_eq!(AcpError::Cancelled.to_string(), "cancelled");
    }

    #[test]
    fn model_ids_that_could_be_paths_are_not_passed_on() {
        for ok in [
            "sonnet",
            "gpt-5.5-codex/high",
            "openai/gpt-6:free",
            "claude-opus-5@2026",
        ] {
            assert_eq!(safe_model_id(ok), ok);
        }
        for bad in [
            r"C:\Users\Alice\models\private.gguf",
            "/home/alice/model.gguf",
            "C:/Users/Alice/models/private.gguf",
            "c:model.gguf",
            "home/alice/models/x.gguf",
            "~/models/x",
            "./x",
            "my model",
            "a//b",
            "",
            &"x".repeat(65),
        ] {
            assert_eq!(safe_model_id(bad), "other", "{bad}");
        }
    }

    #[test]
    fn stop_reasons_use_the_wire_names() {
        let v = serde_json::to_value(StopReason::MaxTurnRequests).unwrap();
        assert_eq!(v, "max_turn_requests");
        let s: StopReason = serde_json::from_value("refusal".into()).unwrap();
        assert_eq!(s, StopReason::Refusal);
        assert_eq!(
            StopReason::from(wire::StopReason::MaxTurnRequests),
            StopReason::MaxTurnRequests
        );
    }

    #[test]
    fn auth_methods_from_the_wire() {
        let methods: Vec<wire::AuthMethod> = serde_json::from_value(serde_json::json!([
            { "id": "chat-gpt", "name": "ChatGPT", "description": "Sign in with ChatGPT" },
            { "type": "terminal", "id": "login", "name": "Log in" },
        ]))
        .unwrap();
        let ours: Vec<AuthMethod> = methods.iter().map(AuthMethod::from).collect();
        assert_eq!(ours[0].id, "chat-gpt");
        assert_eq!(ours[0].description.as_deref(), Some("Sign in with ChatGPT"));
        assert!(!ours[0].terminal);
        assert!(ours[1].terminal);
        assert_eq!(ours[1].description, None);
    }
}

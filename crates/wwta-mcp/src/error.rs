//! Errors a [`crate::Backend`] returns. Each becomes an MCP tool error (`isError: true`) whose
//! text the agent reads; none is a protocol error.

use rmcp::handler::server::tool::IntoCallToolResult;
use rmcp::model::{CallToolResponse, CallToolResult, ContentBlock};

pub type BResult<T> = Result<T, McpFail>;

#[derive(Debug, thiserror::Error)]
pub enum McpFail {
    /// Bad argument, unknown id.
    #[error("{0}")]
    Invalid(String),
    /// Needs the running app (jobs, writes, AI); the text completes "Open it to …".
    #[error("What Was That About isn't running. Open it to {0}.")]
    NeedsApp(&'static str),
    /// Write or AI tools turned off, or MCP turned off ([`MCP_OFF`], [`WRITE_OFF`], [`AI_OFF`]).
    #[error("{0}")]
    Disabled(&'static str),
    /// Anything else, with the message as the UI would show it.
    #[error("{0}")]
    Failed(String),
}

/// Every call while MCP is turned off in settings (stdio still lists tools).
pub const MCP_OFF: &str = "MCP access is turned off in What Was That About → Settings.";
pub const WRITE_OFF: &str =
    "Changes are turned off for agents in What Was That About → Settings → Connect your agents.";
pub const AI_OFF: &str =
    "AI features are turned off for agents in What Was That About → Settings → Connect your agents.";

impl McpFail {
    pub fn invalid(msg: impl Into<String>) -> Self {
        Self::Invalid(msg.into())
    }

    pub fn failed(e: impl std::fmt::Display) -> Self {
        Self::Failed(e.to_string())
    }

    /// `anyhow` errors with their context chain, as the app's commands show them.
    pub fn anyhow(e: anyhow::Error) -> Self {
        Self::Failed(format!("{e:#}"))
    }

    pub fn into_tool_result(self) -> CallToolResult {
        let text = match &self {
            // the app's own error texts can name files of the library
            Self::Failed(m) => crate::scrub::paths(m),
            _ => self.to_string(),
        };
        CallToolResult::error(vec![ContentBlock::text(text)])
    }
}

impl From<anyhow::Error> for McpFail {
    fn from(e: anyhow::Error) -> Self {
        Self::anyhow(e)
    }
}

/// Lets tools return `Result<Json<T>, McpFail>`.
impl IntoCallToolResult for McpFail {
    fn into_call_tool_result(self) -> Result<CallToolResponse, rmcp::ErrorData> {
        Ok(self.into_tool_result().into())
    }
}

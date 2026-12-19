//! A scripted ACP agent for tests (over `tokio::io::duplex`) and for the CLI's
//! `fake-acp-agent` subcommand (over stdio), the counterpart of the fake OpenRouter in the
//! agent tests. Built for tests and with the `acp-fake` feature. Chunk A1 owns the agent
//! side; the MCP client half that calls the tool bridge (`mod bridge_client`) is chunk A2's.
//!
//! A script is JSON, for example:
//! ```json
//! { "image": true, "authRequired": false, "models": ["sonnet"],
//!   "script": [ { "steps": [ { "thought": "…" }, { "text": "Hello" },
//!                            { "tool": { "name": "search", "args": {"query": "x"}, "askPermission": true } },
//!                            { "foreignPermission": { "title": "Run whoami" } },
//!                            { "sleep": 100 }, "crash" ],
//!                 "stop": "end_turn" } ] }
//! ```
//! Each `session/prompt` plays the next turn.

use serde::Deserialize;
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};

use super::StopReason;

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FakeAgent {
    /// Played in order, one turn per `session/prompt`.
    pub script: Vec<FakeTurn>,
    /// Advertise `promptCapabilities.image`.
    pub image: bool,
    /// Answer `session/new` with the auth-required error.
    pub auth_required: bool,
    /// Offer these as the `model` config option.
    pub models: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FakeTurn {
    pub steps: Vec<FakeStep>,
    pub stop: StopReason,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum FakeStep {
    Text(String),
    Thought(String),
    /// Calls a tool on the first MCP server from session/new and waits for its result.
    Tool {
        name: String,
        #[serde(default)]
        args: Value,
        #[serde(default)]
        ask_permission: bool,
    },
    /// Asks permission for something that is not ours; expects a rejection.
    ForeignPermission {
        title: String,
    },
    /// Milliseconds, for cancel and timeout tests.
    Sleep(u64),
    /// Exit without answering.
    Crash,
}

impl FakeAgent {
    pub fn from_json(v: &Value) -> anyhow::Result<Self> {
        Ok(serde_json::from_value(v.clone())?)
    }

    /// Serve ACP on these streams until EOF; returns the requests seen. `direct_bridge`:
    /// connect to the bridge's TCP port straight from the mcpServers args/env (in-process
    /// tests) instead of spawning the relay.
    pub async fn serve<R, W>(self, r: R, w: W, direct_bridge: bool) -> anyhow::Result<Vec<Value>>
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let _ = (r, w, direct_bridge);
        anyhow::bail!("not implemented")
    }
}

/// The fake's MCP client to the tool bridge (rmcp `client` feature). Chunk A2.
mod bridge_client {}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn reads_a_script() {
        let agent = FakeAgent::from_json(&json!({
            "image": true,
            "script": [{ "steps": [
                { "text": "hi" },
                { "tool": { "name": "search", "args": { "query": "x" }, "askPermission": true } },
                { "foreignPermission": { "title": "Run whoami" } },
                { "sleep": 5 },
                "crash",
            ], "stop": "max_turn_requests" }, {}],
        }))
        .unwrap();
        assert!(agent.image && !agent.auth_required);
        let turn = &agent.script[0];
        assert_eq!(turn.stop, StopReason::MaxTurnRequests);
        assert_eq!(turn.steps[0], FakeStep::Text("hi".into()));
        assert_eq!(
            turn.steps[1],
            FakeStep::Tool {
                name: "search".into(),
                args: json!({ "query": "x" }),
                ask_permission: true,
            }
        );
        assert_eq!(turn.steps[4], FakeStep::Crash);
        assert_eq!(agent.script[1].stop, StopReason::EndTurn);
    }
}

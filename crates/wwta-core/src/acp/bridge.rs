//! The per-run MCP server that gives a local agent the run's tools (design sections 3 and
//! 4.3). It listens on 127.0.0.1 on an ephemeral port, accepts one connection (from the
//! relay the agent starts) whose first line is a random token, serves MCP on it with rmcp,
//! and forwards each `tools/call` over a channel to the turn loop, which runs it on the
//! `Host` and replies. Chunk A2 fills this in.

use std::path::PathBuf;

use serde_json::Value;
use tokio::sync::{mpsc, oneshot};

use super::relay::TOKEN_ENV;
use super::McpServerSpec;
use crate::llm::ToolCall;

/// Name of the bridge's MCP server; Claude shows its tools as `mcp__wwta__<tool>`.
pub const SERVER_NAME: &str = "wwta";

pub struct ToolBridge {
    port: u16,
    token: String,
    relay: (PathBuf, Vec<String>),
}

/// One `tools/call` from the agent; send the result text on `reply`.
pub struct BridgeCall {
    pub call: ToolCall,
    pub reply: oneshot::Sender<String>,
}

impl ToolBridge {
    /// Listen for the relay. `tools` are OpenAI-format function definitions
    /// ([`crate::agent::Host::tools`]); `relay` is [`super::AgentConfig::relay`].
    pub async fn start(
        tools: Vec<Value>,
        relay: &(PathBuf, Vec<String>),
    ) -> anyhow::Result<(Self, mpsc::Receiver<BridgeCall>)> {
        let _ = (tools, relay);
        anyhow::bail!("not implemented")
    }

    /// The `mcpServers` entry for `session/new`: the relay with this bridge's port and token.
    pub fn server_spec(&self) -> McpServerSpec {
        let (command, args) = &self.relay;
        let mut args = args.clone();
        args.push(self.port.to_string());
        McpServerSpec {
            name: SERVER_NAME.into(),
            command: command.clone(),
            args,
            env: vec![(TOKEN_ENV.into(), self.token.clone())],
        }
    }
}

/// An OpenAI-format function definition (`{"type": "function", "function": {name,
/// description, parameters}}`) as an MCP tool. None if it has no name.
pub fn mcp_tool(def: &Value) -> Option<rmcp::model::Tool> {
    let f = &def["function"];
    let name = f["name"].as_str().filter(|n| !n.is_empty())?.to_string();
    let schema = match &f["parameters"] {
        Value::Object(o) => o.clone(),
        _ => serde_json::Map::from_iter([("type".to_string(), Value::from("object"))]),
    };
    let description = f["description"].as_str().map(|d| d.to_string().into());
    Some(rmcp::model::Tool::new_with_raw(name, description, schema))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::agent::tools::{Scope, ToolBox};

    #[test]
    fn our_tools_convert_to_mcp_tools() {
        for lib in [false, true] {
            let scope = if lib {
                Scope::Library
            } else {
                Scope::Recording("r".into())
            };
            let defs = ToolBox::new(scope, true).definitions();
            let tools: Vec<_> = defs.iter().filter_map(mcp_tool).collect();
            assert_eq!(tools.len(), defs.len());
            assert!(tools.iter().all(|t| t.description.is_some()));
            assert!(tools.iter().all(|t| t.input_schema["type"] == "object"));
        }
        let bare = mcp_tool(&json!({ "type": "function", "function": { "name": "x" } })).unwrap();
        assert_eq!(bare.name, "x");
        assert_eq!(bare.input_schema["type"], "object");
        assert!(mcp_tool(&json!({ "function": {} })).is_none());
    }
}

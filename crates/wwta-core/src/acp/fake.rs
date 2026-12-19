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

// ---------------------------------------------------------------- A2: bridge_client
/// The fake's MCP client to the tool bridge (rmcp `client` feature). Chunk A2 owns this
/// module. The agent side uses it for [`FakeStep::Tool`]: connect once per session to the
/// first entry of `session/new`'s `mcpServers` ([`BridgeClient::spec_from_acp`] +
/// [`BridgeClient::connect`]), then [`BridgeClient::call`] per step.
pub mod bridge_client {
    use std::path::PathBuf;
    use std::process::Stdio;

    use anyhow::{bail, Context as _};
    use rmcp::model::CallToolRequestParams;
    use rmcp::service::{RoleClient, RunningService};
    use rmcp::ServiceExt;
    use serde_json::{json, Value};
    use tokio::io::AsyncWriteExt;

    use super::FakeStep;
    use crate::acp::relay::TOKEN_ENV;
    use crate::acp::turn::PROBE_TOOL;
    use crate::acp::McpServerSpec;

    /// The step a scriptless fake should play when its session has an MCP server (what
    /// `agent probe --tool-roundtrip` needs, [`crate::acp::turn::probe_tools`]): one call of
    /// [`PROBE_TOOL`], asking permission first like Claude does.
    pub fn roundtrip_step() -> FakeStep {
        FakeStep::Tool {
            name: PROBE_TOOL.into(),
            args: json!({ "text": "roundtrip" }),
            ask_permission: true,
        }
    }

    /// A connected MCP client.
    pub struct BridgeClient {
        service: RunningService<RoleClient, ()>,
        /// The relay process when it was started rather than bypassed.
        child: Option<tokio::process::Child>,
    }

    impl BridgeClient {
        /// An `mcpServers` entry of an ACP `session/new` (stdio form: `{name, command,
        /// args, env: [{name, value}]}`) as a spec. None for other transports.
        pub fn spec_from_acp(v: &Value) -> Option<McpServerSpec> {
            let command = v["command"].as_str()?;
            let strings = |v: &Value| -> Vec<String> {
                v.as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|a| a.as_str().map(String::from))
                    .collect()
            };
            let env = v["env"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|e| Some((e["name"].as_str()?.into(), e["value"].as_str()?.into())))
                .collect();
            Some(McpServerSpec {
                name: v["name"].as_str().unwrap_or_default().into(),
                command: PathBuf::from(command),
                args: strings(&v["args"]),
                env,
            })
        }

        /// `direct`: connect to the bridge's port (the spec's last argument) with the
        /// spec's token, as the relay would; otherwise start the spec's command (the real
        /// relay) and talk to it over its stdin/stdout.
        pub async fn connect(spec: &McpServerSpec, direct: bool) -> anyhow::Result<Self> {
            if direct {
                let port: u16 = spec
                    .args
                    .last()
                    .and_then(|p| p.parse().ok())
                    .context("the MCP server's last argument is not a port")?;
                let token = spec
                    .env
                    .iter()
                    .find(|(k, _)| k == TOKEN_ENV)
                    .map(|(_, v)| v.clone())
                    .unwrap_or_default();
                let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await?;
                stream.write_all(format!("{token}\n").as_bytes()).await?;
                let service = ().serve(stream).await?;
                return Ok(Self {
                    service,
                    child: None,
                });
            }
            let mut child = tokio::process::Command::new(&spec.command)
                .args(&spec.args)
                .envs(spec.env.iter().map(|(k, v)| (k, v)))
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .kill_on_drop(true)
                .spawn()
                .with_context(|| format!("starting {}", spec.command.display()))?;
            let (Some(stdout), Some(stdin)) = (child.stdout.take(), child.stdin.take()) else {
                bail!("the MCP server has no pipes");
            };
            let service = ().serve((stdout, stdin)).await?;
            Ok(Self {
                service,
                child: Some(child),
            })
        }

        pub async fn list_tools(&self) -> anyhow::Result<Vec<String>> {
            let tools = self.service.list_all_tools().await?;
            Ok(tools.into_iter().map(|t| t.name.to_string()).collect())
        }

        /// Call a tool; returns its text and whether it is an error result.
        pub async fn call(&self, name: &str, args: &Value) -> anyhow::Result<(String, bool)> {
            let mut params = CallToolRequestParams::new(name.to_string());
            if let Value::Object(o) = args {
                params = params.with_arguments(o.clone());
            }
            let r = self.service.call_tool(params).await?;
            let text = r
                .content
                .iter()
                .filter_map(|c| c.as_text().map(|t| t.text.as_str()))
                .collect::<Vec<_>>()
                .join("\n");
            Ok((text, r.is_error.unwrap_or(false)))
        }

        pub async fn close(self) {
            let _ = self.service.cancel().await;
            if let Some(mut child) = self.child {
                // the relay exits when its stdin closes; don't leave it behind otherwise
                let wait = tokio::time::timeout(std::time::Duration::from_secs(2), child.wait());
                if wait.await.is_err() {
                    let _ = child.kill().await;
                }
            }
        }
    }
    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn reads_a_stdio_server_from_session_new() {
            let spec = BridgeClient::spec_from_acp(&json!({
                "name": "wwta", "command": "/app/wwta", "args": ["--wwta-tool-relay", "4242"],
                "env": [{ "name": "WWTA_RELAY_TOKEN", "value": "t" }],
            }))
            .unwrap();
            assert_eq!(spec.name, "wwta");
            assert_eq!(spec.command, PathBuf::from("/app/wwta"));
            assert_eq!(spec.args, ["--wwta-tool-relay", "4242"]);
            assert_eq!(
                spec.env,
                [("WWTA_RELAY_TOKEN".to_string(), "t".to_string())]
            );
            let http = json!({ "type": "http", "name": "x", "url": "http://h", "headers": [] });
            assert!(BridgeClient::spec_from_acp(&http).is_none());
            assert!(matches!(
                roundtrip_step(),
                FakeStep::Tool {
                    ask_permission: true,
                    ..
                }
            ));
        }
    }
}
// ---------------------------------------------------------------- end A2: bridge_client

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

//! The per-run MCP server that gives a local agent the run's tools (design sections 3 and
//! 4.3). It listens on 127.0.0.1 on an ephemeral port and serves MCP (rmcp) to a connection
//! whose first line is this bridge's random token: the relay the agent starts
//! (`<app> --wwta-tool-relay <port>`, [`super::relay`]). Each `tools/call` goes over a channel
//! to the turn loop ([`super::turn`]), which runs it on the `Host` and replies.
//!
//! Connections are served one at a time; one without the right token is closed before any
//! MCP is spoken. After an authenticated connection ends, the next one may authenticate
//! (an agent that restarts its MCP server gets the tools back). Dropping the bridge stops
//! it.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ErrorData,
    Implementation, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
    Tool,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ServerHandler, ServiceExt};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::{CancellationToken, DropGuard};

use super::relay::TOKEN_ENV;
use super::McpServerSpec;
use crate::llm::ToolCall;

/// Name of the bridge's MCP server; Claude shows its tools as `mcp__wwta_session__<tool>`.
/// Not plain `wwta`: a user may have the app's own public MCP server configured under that
/// name in their agent, and an agent such as Codex skips a client-supplied server whose name
/// it already has (its tools would then be taken for ours).
pub const SERVER_NAME: &str = "wwta_session";

/// How long a new connection has to send its token line.
const TOKEN_WAIT: Duration = Duration::from_secs(5);
/// Longest token line accepted (the token is 64 hex characters).
const MAX_TOKEN_LINE: u64 = 256;
/// What the agent reads when a call arrives after the run has ended.
const GONE: &str = "This tool isn't available any more.";

pub struct ToolBridge {
    port: u16,
    token: String,
    relay: (PathBuf, Vec<String>),
    /// Stops the listener and any connection being served.
    _stop: DropGuard,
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
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = listener.local_addr()?.port();
        let token = new_token();
        let (calls, rx) = mpsc::channel(16);
        let server = BridgeServer {
            tools: Arc::new(tools.iter().filter_map(mcp_tool).collect()),
            calls,
            next_id: Arc::new(AtomicU64::new(1)),
        };
        let stop = CancellationToken::new();
        tokio::spawn(accept_loop(listener, token.clone(), server, stop.clone()));
        let bridge = Self {
            port,
            token,
            relay: relay.clone(),
            _stop: stop.drop_guard(),
        };
        Ok((bridge, rx))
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

/// 32 random bytes as hex. `Uuid::new_v4` draws from the OS's secure generator; two of them
/// carry 244 random bits.
fn new_token() -> String {
    let a = uuid::Uuid::new_v4();
    let b = uuid::Uuid::new_v4();
    format!("{}{}", a.simple(), b.simple())
}

/// Compare without stopping at the first difference.
fn token_matches(given: &[u8], token: &[u8]) -> bool {
    given.len() == token.len()
        && given
            .iter()
            .zip(token)
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0
}

/// Read the first line (without the line ending), at most [`MAX_TOKEN_LINE`] bytes.
async fn read_token_line<R: AsyncRead + Unpin>(r: &mut BufReader<R>) -> std::io::Result<Vec<u8>> {
    let mut line = Vec::new();
    (&mut *r)
        .take(MAX_TOKEN_LINE)
        .read_until(b'\n', &mut line)
        .await?;
    if line.last() != Some(&b'\n') {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "no token line",
        ));
    }
    line.pop();
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    Ok(line)
}

async fn accept_loop(
    listener: TcpListener,
    token: String,
    server: BridgeServer,
    stop: CancellationToken,
) {
    loop {
        let accepted = tokio::select! {
            r = listener.accept() => r,
            _ = stop.cancelled() => return,
        };
        let (stream, peer) = match accepted {
            Ok(a) => a,
            Err(e) => {
                log::warn!("tool bridge: accept failed: {e}");
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        if !peer.ip().is_loopback() {
            continue;
        }
        let (r, w) = stream.into_split();
        let mut r = BufReader::new(r);
        let authed = matches!(
            tokio::time::timeout(TOKEN_WAIT, read_token_line(&mut r)).await,
            Ok(Ok(line)) if token_matches(&line, token.as_bytes())
        );
        if !authed {
            log::warn!("tool bridge: refused a connection without the right token");
            continue;
        }
        match server
            .clone()
            .serve_with_ct((r, w), stop.child_token())
            .await
        {
            Ok(running) => {
                let _ = running.waiting().await;
                log::debug!("tool bridge: the agent's MCP connection closed");
            }
            Err(e) => log::warn!("tool bridge: MCP initialization failed: {e}"),
        }
    }
}

/// The MCP side: lists the run's tools and forwards calls.
#[derive(Clone)]
struct BridgeServer {
    tools: Arc<Vec<Tool>>,
    calls: mpsc::Sender<BridgeCall>,
    next_id: Arc<AtomicU64>,
}

fn text_result(text: impl Into<String>, error: bool) -> CallToolResponse {
    let content = vec![ContentBlock::text(text)];
    if error {
        CallToolResult::error(content).into()
    } else {
        CallToolResult::success(content).into()
    }
}

impl ServerHandler for BridgeServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(SERVER_NAME, env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "Tools of What Was That About for this conversation: look things up in the \
                 user's recordings and, for docs, write the document.",
            )
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(self.tools.to_vec()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let name = request.name.to_string();
        if !self.tools.iter().any(|t| t.name == name) {
            return Ok(text_result(
                format!("There is no tool called {name}."),
                true,
            ));
        }
        let arguments = Value::Object(request.arguments.unwrap_or_default()).to_string();
        let id = format!("wwta-{}", self.next_id.fetch_add(1, Ordering::Relaxed));
        let (reply, answer) = oneshot::channel();
        let call = BridgeCall {
            call: ToolCall {
                id,
                name,
                arguments,
            },
            reply,
        };
        if self.calls.send(call).await.is_err() {
            return Ok(text_result(GONE, true));
        }
        tokio::select! {
            r = answer => Ok(match r {
                Ok(text) => text_result(text, false),
                Err(_) => text_result(GONE, true),
            }),
            _ = context.ct.cancelled() => Err(ErrorData::internal_error("cancelled", None)),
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
    use tokio::io::AsyncWriteExt;

    use super::*;
    use crate::acp::fake::bridge_client::BridgeClient;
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

    #[test]
    fn tokens_are_random_hex_and_compared_whole() {
        let (a, b) = (new_token(), new_token());
        assert_eq!(a.len(), 64);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
        assert!(token_matches(a.as_bytes(), a.as_bytes()));
        assert!(!token_matches(b.as_bytes(), a.as_bytes()));
        assert!(!token_matches(&a.as_bytes()[..63], a.as_bytes()));
        assert!(!token_matches(b"", a.as_bytes()));
    }

    fn relay() -> (PathBuf, Vec<String>) {
        (
            PathBuf::from("/app/wwta"),
            vec![super::super::relay::RELAY_FLAG.into()],
        )
    }

    fn echo_tool() -> Value {
        json!({ "type": "function", "function": {
            "name": "echo", "description": "Echo the text.",
            "parameters": { "type": "object", "properties": { "text": { "type": "string" } } },
        } })
    }

    fn port_of(spec: &McpServerSpec) -> u16 {
        spec.args.last().unwrap().parse().unwrap()
    }

    #[tokio::test]
    async fn spec_names_the_relay_with_port_and_token() {
        let (bridge, _rx) = ToolBridge::start(vec![echo_tool()], &relay())
            .await
            .unwrap();
        let spec = bridge.server_spec();
        assert_eq!(spec.name, SERVER_NAME);
        assert_eq!(spec.command, PathBuf::from("/app/wwta"));
        assert_eq!(spec.args[0], "--wwta-tool-relay");
        assert!(port_of(&spec) > 0);
        assert_eq!(spec.env[0].0, TOKEN_ENV);
        assert_eq!(spec.env[0].1, bridge.token);
    }

    #[tokio::test]
    async fn lists_tools_and_forwards_calls() {
        let (bridge, mut rx) = ToolBridge::start(vec![echo_tool()], &relay())
            .await
            .unwrap();
        let host = tokio::spawn(async move {
            let mut seen = vec![];
            while let Some(c) = rx.recv().await {
                let args: Value = serde_json::from_str(&c.call.arguments).unwrap();
                let _ = c
                    .reply
                    .send(format!("echo: {}", args["text"].as_str().unwrap()));
                seen.push(c.call);
            }
            seen
        });
        let client = BridgeClient::connect(&bridge.server_spec(), true)
            .await
            .unwrap();
        let tools = client.list_tools().await.unwrap();
        assert_eq!(tools, vec!["echo".to_string()]);
        let (text, error) = client.call("echo", &json!({ "text": "hi" })).await.unwrap();
        assert_eq!((text.as_str(), error), ("echo: hi", false));
        let (text, error) = client.call("rm", &json!({})).await.unwrap();
        assert!(error);
        assert!(text.contains("no tool called rm"));
        client.close().await;
        drop(bridge);
        let seen = host.await.unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].name, "echo");
        assert_eq!(seen[0].id, "wwta-1");
    }

    #[tokio::test]
    async fn refuses_a_wrong_token() {
        let (bridge, mut rx) = ToolBridge::start(vec![echo_tool()], &relay())
            .await
            .unwrap();
        let mut spec = bridge.server_spec();
        let port = port_of(&spec);
        // a raw connection with a wrong token is closed without a reply
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        s.write_all(b"not-the-token\n").await.unwrap();
        s.write_all(br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#)
            .await
            .unwrap();
        s.write_all(b"\n").await.unwrap();
        let mut buf = vec![];
        let n = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut buf))
            .await
            .unwrap()
            .unwrap_or(0);
        assert_eq!(n, 0, "got {:?}", String::from_utf8_lossy(&buf));
        // so is an MCP client with a wrong token
        spec.env[0].1 = new_token();
        assert!(BridgeClient::connect(&spec, true).await.is_err());
        // the right token still works afterwards
        let client = BridgeClient::connect(&bridge.server_spec(), true)
            .await
            .unwrap();
        assert_eq!(client.list_tools().await.unwrap(), vec!["echo".to_string()]);
        client.close().await;
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn a_call_after_the_run_ended_gets_an_error_result() {
        let (bridge, rx) = ToolBridge::start(vec![echo_tool()], &relay())
            .await
            .unwrap();
        let client = BridgeClient::connect(&bridge.server_spec(), true)
            .await
            .unwrap();
        drop(rx);
        let (text, error) = client.call("echo", &json!({ "text": "x" })).await.unwrap();
        assert!(error);
        assert_eq!(text, GONE);
        client.close().await;
    }

    #[tokio::test]
    async fn dropping_the_bridge_stops_listening() {
        let (bridge, _rx) = ToolBridge::start(vec![echo_tool()], &relay())
            .await
            .unwrap();
        let spec = bridge.server_spec();
        drop(bridge);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(BridgeClient::connect(&spec, true).await.is_err());
    }
}

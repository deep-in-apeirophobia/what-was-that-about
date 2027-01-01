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
//! Each `session/prompt` plays the next turn; after the last one, the last repeats. Without a
//! script every turn answers "ready" (after one tool round trip through the bridge when the
//! session has an MCP server, once chunk A2 wires it in). Optional
//! keys: `protocolVersion` (what `initialize` answers, default 1) and `systemPrompt`
//! (`"none"`, `"append"` or `"override"`: what sessions accept, default none).
//!
//! What the fake does per step: `text`/`thought` send a message or thought chunk; `tool`
//! reports a tool call named `mcp__wwta_session__<name>` (the bridge's
//! [`super::bridge::SERVER_NAME`]), asks permission first when `askPermission`,
//! and calls the tool on the session's first MCP server; `foreignPermission` reports an
//! `execute` tool call and asks permission for it; `sleep` waits (a cancel ends it early);
//! `crash` closes the connection without answering. Every turn ends with a `usage_update`
//! (used 1000, size 200000, cost 0.001 USD) and the `session/prompt` response, with
//! `stopReason: cancelled` when a `session/cancel` came in.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot, watch};

use super::{AgentClient, AgentConfig, StopReason, SystemPromptSupport};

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
    /// What `initialize` answers as `protocolVersion` (None: 1).
    pub protocol_version: Option<u16>,
    /// What sessions accept as a system prompt.
    pub system_prompt: SystemPromptSupport,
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

/// Every message the fake received, in order (requests, notifications, responses).
pub type FakeLog = Arc<Mutex<Vec<Value>>>;

/// A config for a client of the fake (custom preset, two sessions, temp work dir).
pub fn fake_config() -> AgentConfig {
    AgentConfig {
        preset: "custom".into(),
        program: "fake-acp-agent".into(),
        args: vec![],
        env: vec![],
        cwd: std::env::temp_dir(),
        model: None,
        effort: None,
        max_sessions: super::DEFAULT_MAX_SESSIONS,
        relay: (PathBuf::from("wwta"), vec!["tool-relay".into()]),
    }
}

impl FakeAgent {
    pub fn from_json(v: &Value) -> anyhow::Result<Self> {
        Ok(serde_json::from_value(v.clone())?)
    }

    /// What `wwta fake-acp-agent` plays without `--script`: no script, so every prompt
    /// answers "ready" (see the module docs).
    pub fn probe_default() -> Self {
        Self {
            image: true,
            models: vec!["fake-small".into(), "fake-large".into()],
            ..Default::default()
        }
    }

    /// Serve ACP on these streams until EOF; returns the requests seen. `direct_bridge`:
    /// connect to the bridge's TCP port straight from the mcpServers args/env (in-process
    /// tests) instead of spawning the relay.
    pub async fn serve<R, W>(self, r: R, w: W, direct_bridge: bool) -> anyhow::Result<Vec<Value>>
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let log = FakeLog::default();
        self.serve_logged(
            r,
            w,
            direct_bridge,
            Arc::new(AtomicUsize::new(0)),
            log.clone(),
        )
        .await;
        let seen = log.lock().unwrap_or_else(|e| e.into_inner()).clone();
        Ok(seen)
    }

    /// An [`AgentClient`] whose agent is this fake over in-memory pipes. Every (re)start
    /// gets a fresh fake that continues the script where the last one stopped, so a test can
    /// crash the agent in one turn and see the next request succeed. The log collects what
    /// all of them received.
    pub fn client(self, cfg: AgentConfig, direct_bridge: bool) -> (AgentClient, FakeLog) {
        let log = FakeLog::default();
        let turns = Arc::new(AtomicUsize::new(0));
        let client_log = log.clone();
        let client = AgentClient::with_streams(cfg, move || {
            let (client_w, agent_r) = tokio::io::duplex(1 << 20);
            let (agent_w, client_r) = tokio::io::duplex(1 << 20);
            let fake = self.clone();
            let (log, turns) = (client_log.clone(), turns.clone());
            tokio::spawn(fake.serve_logged(agent_r, agent_w, direct_bridge, turns, log));
            (client_r, client_w)
        });
        (client, log)
    }

    async fn serve_logged<R, W>(
        self,
        r: R,
        w: W,
        direct_bridge: bool,
        turns: Arc<AtomicUsize>,
        log: FakeLog,
    ) where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let (out, mut out_rx) = mpsc::unbounded_channel::<Value>();
        let writer = tokio::spawn(async move {
            let mut w = w;
            while let Some(v) = out_rx.recv().await {
                let mut line = v.to_string();
                line.push('\n');
                if w.write_all(line.as_bytes()).await.is_err() || w.flush().await.is_err() {
                    break;
                }
            }
            let _ = w.shutdown().await;
        });
        let (crash, mut crashed) = mpsc::unbounded_channel();
        let fake = Arc::new(Fake {
            config: Mutex::new(HashMap::from([
                (
                    "model".to_string(),
                    self.models.first().cloned().unwrap_or_default(),
                ),
                ("effort".to_string(), "medium".to_string()),
            ])),
            agent: self,
            direct_bridge,
            turns,
            log,
            out,
            crash,
            pending: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            sessions: Mutex::new(HashMap::new()),
            authed: AtomicBool::new(false),
        });
        let mut tasks = tokio::task::JoinSet::new();
        let mut r = BufReader::new(r);
        let mut line = Vec::new();
        loop {
            line.clear();
            let n = tokio::select! {
                n = r.read_until(b'\n', &mut line) => n,
                _ = crashed.recv() => break,
            };
            if !matches!(n, Ok(n) if n > 0) {
                break;
            }
            let Ok(v) = serde_json::from_slice::<Value>(&line) else {
                continue;
            };
            fake.lock_log().push(v.clone());
            fake.handle(v, &mut tasks);
        }
        tasks.shutdown().await;
        drop(fake);
        // send what is queued, then close
        let abort = writer.abort_handle();
        if tokio::time::timeout(Duration::from_secs(1), writer)
            .await
            .is_err()
        {
            abort.abort();
        }
    }
}

struct Fake {
    agent: FakeAgent,
    direct_bridge: bool,
    turns: Arc<AtomicUsize>,
    log: FakeLog,
    out: mpsc::UnboundedSender<Value>,
    crash: mpsc::UnboundedSender<()>,
    pending: Mutex<HashMap<u64, oneshot::Sender<Value>>>,
    next_id: AtomicU64,
    sessions: Mutex<HashMap<String, Arc<FakeSession>>>,
    authed: AtomicBool,
    /// Current config option values: "model", "effort".
    config: Mutex<HashMap<String, String>>,
}

struct FakeSession {
    cancel: watch::Sender<bool>,
    /// `mcpServers` from `session/new`.
    servers: Vec<Value>,
    /// The connection to the first of `servers`, made on the first tool call.
    bridge: tokio::sync::Mutex<Option<bridge_client::BridgeClient>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Fake {
    fn lock_log(&self) -> std::sync::MutexGuard<'_, Vec<Value>> {
        lock(&self.log)
    }

    fn reply(&self, id: Value, result: Value) {
        let _ = self
            .out
            .send(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    }

    fn error(&self, id: Value, code: i64, message: &str) {
        let _ = self.out.send(
            json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }),
        );
    }

    fn update(&self, session_id: &str, update: Value) {
        let _ = self.out.send(json!({
            "jsonrpc": "2.0", "method": "session/update",
            "params": { "sessionId": session_id, "update": update },
        }));
    }

    fn handle(self: &Arc<Self>, v: Value, tasks: &mut tokio::task::JoinSet<()>) {
        let id = v.get("id").filter(|i| !i.is_null()).cloned();
        let Some(method) = v["method"].as_str() else {
            if let Some(tx) = id
                .and_then(|i| i.as_u64())
                .and_then(|n| lock(&self.pending).remove(&n))
            {
                let _ = tx.send(v);
            }
            return;
        };
        let params = &v["params"];
        let session = || {
            let sid = params["sessionId"].as_str()?.to_string();
            let s = lock(&self.sessions).get(&sid).cloned()?;
            Some((sid, s))
        };
        match (method, id) {
            ("initialize", Some(id)) => self.reply(id, self.initialize()),
            ("authenticate", Some(id)) => {
                self.authed.store(true, Ordering::SeqCst);
                self.reply(id, json!({}));
            }
            ("session/new", Some(id)) => {
                if self.agent.auth_required && !self.authed.load(Ordering::SeqCst) {
                    return self.error(id, -32000, "Authentication required");
                }
                let sid = format!(
                    "fake-session-{}",
                    self.next_id.fetch_add(1, Ordering::SeqCst)
                );
                let servers = params["mcpServers"].as_array().cloned().unwrap_or_default();
                let s = FakeSession {
                    cancel: watch::channel(false).0,
                    servers,
                    bridge: tokio::sync::Mutex::new(None),
                };
                lock(&self.sessions).insert(sid.clone(), Arc::new(s));
                let mut result = json!({ "sessionId": sid });
                if let Some(o) = self.config_options() {
                    result["configOptions"] = o;
                }
                self.reply(id, result);
            }
            ("session/set_config_option", Some(id)) => {
                let (Some(config_id), Some(value)) =
                    (params["configId"].as_str(), params["value"].as_str())
                else {
                    return self.error(id, -32602, "invalid params");
                };
                lock(&self.config).insert(config_id.into(), value.into());
                self.reply(id, json!({ "configOptions": self.config_options() }));
            }
            ("session/prompt", Some(id)) => match session() {
                Some((sid, s)) => {
                    // before the turn task runs: a cancel may follow right away
                    s.cancel.send_replace(false);
                    let me = self.clone();
                    tasks.spawn(async move { me.play(s, sid, id).await });
                }
                None => self.error(id, -32602, "unknown session"),
            },
            ("session/cancel", None) => {
                if let Some((_, s)) = session() {
                    s.cancel.send_replace(true);
                }
            }
            ("session/close", Some(id)) => {
                if let Some((sid, _)) = session() {
                    lock(&self.sessions).remove(&sid);
                }
                self.reply(id, json!({}));
            }
            (_, Some(id)) => self.error(id, -32601, "method not found"),
            _ => {}
        }
    }

    fn initialize(&self) -> Value {
        let mut sessions = json!({ "close": {} });
        match self.agent.system_prompt {
            SystemPromptSupport::None => {}
            SystemPromptSupport::Append => sessions["systemPrompt"] = json!({}),
            SystemPromptSupport::Override => {
                sessions["systemPrompt"] = json!({ "mode": { "override": {} } })
            }
        }
        json!({
            "protocolVersion": self.agent.protocol_version.unwrap_or(1),
            "agentCapabilities": {
                "loadSession": false,
                "promptCapabilities": { "image": self.agent.image, "audio": false, "embeddedContext": false },
                "mcpCapabilities": { "http": false, "sse": false },
                "sessionCapabilities": sessions,
            },
            "authMethods": [{ "id": "fake-login", "name": "Fake login", "description": "Signs the fake agent in" }],
            "agentInfo": { "name": "fake-acp-agent", "title": "Fake agent", "version": env!("CARGO_PKG_VERSION") },
        })
    }

    fn config_options(&self) -> Option<Value> {
        if self.agent.models.is_empty() {
            return None;
        }
        let config = lock(&self.config);
        let choices = |values: &[String]| -> Vec<Value> {
            values
                .iter()
                .map(|v| json!({ "value": v, "name": v }))
                .collect()
        };
        Some(json!([
            { "id": "model", "name": "Model", "category": "model", "type": "select",
              "currentValue": config.get("model"), "options": choices(&self.agent.models) },
            { "id": "effort", "name": "Effort", "category": "thought_level", "type": "select",
              "currentValue": config.get("effort"),
              "options": choices(&["low".into(), "medium".into(), "high".into()]) },
        ]))
    }

    /// Ask the client's permission; true when it picked an allow option.
    async fn ask(&self, session_id: &str, tool_call: Value) -> bool {
        let n = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        lock(&self.pending).insert(n, tx);
        let option = |id: &str, name: &str, kind: &str| json!({ "optionId": id, "name": name, "kind": kind });
        let _ = self.out.send(json!({
            "jsonrpc": "2.0", "id": n, "method": "session/request_permission",
            "params": {
                "sessionId": session_id,
                "toolCall": tool_call,
                "options": [
                    option("allow-once", "Allow", "allow_once"),
                    option("allow-always", "Always allow", "allow_always"),
                    option("reject-once", "Reject", "reject_once"),
                    option("reject-always", "Always reject", "reject_always"),
                ],
            },
        }));
        let Ok(reply) = rx.await else { return false };
        let outcome = &reply["result"]["outcome"];
        outcome["outcome"] == "selected"
            && outcome["optionId"]
                .as_str()
                .is_some_and(|o| o.starts_with("allow"))
    }

    /// Run tool `name` on the session's first MCP server (our tool bridge) and return its
    /// text result; an `Err` becomes a failed tool call.
    async fn call_tool(&self, s: &FakeSession, name: &str, args: &Value) -> anyhow::Result<String> {
        let server = s
            .servers
            .first()
            .ok_or_else(|| anyhow::anyhow!("the session has no MCP server"))?;
        // one connection per session: the bridge serves one connection per run
        let mut bridge = s.bridge.lock().await;
        if bridge.is_none() {
            let spec = bridge_client::BridgeClient::spec_from_acp(server)
                .ok_or_else(|| anyhow::anyhow!("the session's MCP server is not stdio"))?;
            *bridge = Some(bridge_client::BridgeClient::connect(&spec, self.direct_bridge).await?);
        }
        let client = bridge.as_ref().expect("connected above");
        let (text, is_error) = client.call(name, args).await?;
        if is_error {
            anyhow::bail!(text);
        }
        Ok(text)
    }

    /// The turn for prompt number `n`: the script's, or without a script "ready".
    fn turn(&self, s: &FakeSession, n: usize) -> FakeTurn {
        let script = &self.agent.script;
        if let Some(turn) = script.get(n).or(script.last()) {
            return turn.clone();
        }
        // with our tool bridge attached, prove a tool call works before answering
        let mut steps = Vec::new();
        if !s.servers.is_empty() {
            steps.push(bridge_client::roundtrip_step());
        }
        steps.push(FakeStep::Text("ready".into()));
        FakeTurn {
            steps,
            stop: StopReason::EndTurn,
        }
    }

    async fn play(self: Arc<Self>, s: Arc<FakeSession>, sid: String, id: Value) {
        let mut cancel = s.cancel.subscribe();
        let n = self.turns.fetch_add(1, Ordering::SeqCst);
        let turn = self.turn(&s, n);
        for (i, step) in turn.steps.iter().enumerate() {
            if *cancel.borrow() {
                break;
            }
            match step {
                FakeStep::Text(t) => self.update(
                    &sid,
                    json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": t } }),
                ),
                FakeStep::Thought(t) => self.update(
                    &sid,
                    json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": t } }),
                ),
                FakeStep::Sleep(ms) => {
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_millis(*ms)) => {}
                        _ = cancel.wait_for(|c| *c) => {}
                    }
                }
                FakeStep::Crash => {
                    let _ = self.crash.send(());
                    std::future::pending::<()>().await;
                }
                FakeStep::ForeignPermission { title } => {
                    let call_id = format!("foreign-{n}-{i}");
                    let call = json!({ "toolCallId": call_id, "title": title, "kind": "execute" });
                    self.update(
                        &sid,
                        json!({ "sessionUpdate": "tool_call", "toolCallId": call_id, "title": title,
                                "kind": "execute", "status": "pending" }),
                    );
                    let allowed = self.ask(&sid, call).await;
                    let status = if allowed { "completed" } else { "failed" };
                    self.update(
                        &sid,
                        json!({ "sessionUpdate": "tool_call_update", "toolCallId": call_id, "status": status }),
                    );
                }
                FakeStep::Tool {
                    name,
                    args,
                    ask_permission,
                } => {
                    let call_id = format!("tool-{n}-{i}");
                    let full = format!("mcp__{}__{name}", super::bridge::SERVER_NAME);
                    self.update(
                        &sid,
                        json!({ "sessionUpdate": "tool_call", "toolCallId": call_id, "title": name,
                                "name": full, "kind": "other", "status": "pending", "rawInput": args }),
                    );
                    let failed = |text: String| {
                        json!({ "sessionUpdate": "tool_call_update", "toolCallId": call_id, "status": "failed",
                                "content": [{ "type": "content", "content": { "type": "text", "text": text } }] })
                    };
                    if *ask_permission {
                        let call = json!({ "toolCallId": call_id, "title": name, "name": full,
                                           "kind": "other", "rawInput": args });
                        if !self.ask(&sid, call).await {
                            self.update(&sid, failed("permission refused".into()));
                            continue;
                        }
                    }
                    match self.call_tool(&s, name, args).await {
                        Ok(text) => self.update(
                            &sid,
                            json!({ "sessionUpdate": "tool_call_update", "toolCallId": call_id,
                                    "status": "completed",
                                    "content": [{ "type": "content", "content": { "type": "text", "text": text } }] }),
                        ),
                        Err(e) => self.update(&sid, failed(e.to_string())),
                    }
                }
            }
        }
        let cancelled = *cancel.borrow();
        self.update(
            &sid,
            json!({ "sessionUpdate": "usage_update", "used": 1000, "size": 200000,
                    "cost": { "amount": 0.001, "currency": "USD" } }),
        );
        let stop = if cancelled {
            StopReason::Cancelled
        } else {
            turn.stop
        };
        self.reply(id, json!({ "stopReason": stop }));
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
        let agent =
            FakeAgent::from_json(&json!({ "protocolVersion": 2, "systemPrompt": "override" }))
                .unwrap();
        assert_eq!(agent.protocol_version, Some(2));
        assert_eq!(agent.system_prompt, SystemPromptSupport::Override);
    }
}
